//! Lets the graphics card draw a picture that nobody sees until the app shows it. It has nothing to do with how the app
//! draws its windows, so whatever is slow here never holds up a click.

use std::sync::OnceLock;

use anyhow::{Context, Result};
use image::{DynamicImage, GenericImageView};

pub use wgpu;

/// A picture as blue, green, red and alpha, with the length of a line in bytes.
pub struct Picture {
    pub size: (u32, u32),
    pub bytes: Vec<u8>,
    pub stride: u32,
}

/// For how much light there is, which goes from the lamps of a village to the sun.
pub const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// For what the eye gets to see.
pub const COLOUR: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// The graphics card, or the processor when there is none.
pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub name: String,
    /// Whether it is one, and not the processor that pretends to be.
    pub is_real: bool,
    /// Make a picture half as large, one for each kind of picture.
    halves: [OnceLock<Painter>; 2],
}

impl Gpu {
    /// The one with this name, if there is one. Without a name, it is the one that most likely draws the windows.
    pub fn find(name: Option<&str>) -> Result<Self> {
        let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle();
        // Windows has it, and it is all that is needed there. Looking for Vulkan and OpenGL as well would bring large
        // drivers into the app, and whatever overlays for games and recorders have added to them.
        if cfg!(windows) {
            wanted.backends = wgpu::Backends::DX12;
        }
        let instance = wgpu::Instance::new(wanted);
        // On Windows that is the first one of the list, and elsewhere the one that saves power.
        let wanted = (name.is_some() || cfg!(windows)).then(|| {
            let all = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::PRIMARY));
            all.into_iter().find(|adapter| name.is_none_or(|name| adapter.get_info().name == name))
        });
        let adapter = match wanted.flatten() {
            Some(adapter) => adapter,
            None => {
                let power_preference = wgpu::PowerPreference::LowPower;
                let options = wgpu::RequestAdapterOptions { power_preference, ..Default::default() };
                pollster::block_on(instance.request_adapter(&options)).context("no graphics card")?
            }
        };
        let wgpu::AdapterInfo { name, device_type, .. } = adapter.get_info();
        let limits = wgpu::Limits { max_texture_dimension_2d: 8192, ..wgpu::Limits::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits.using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))?;
        let is_real = device_type != wgpu::DeviceType::Cpu;
        Ok(Self { device, queue, name, is_real, halves: Default::default() })
    }

    /// Hands a picture to the graphics card, with smaller copies for where it is far away.
    pub fn texture(&self, picture: &DynamicImage) -> wgpu::TextureView {
        let (width, height) = picture.dimensions();
        let (format, bytes, depth) = match picture {
            DynamicImage::ImageLuma8(grey) => (wgpu::TextureFormat::R8Unorm, grey.as_raw().clone(), 1),
            other => (wgpu::TextureFormat::Rgba8Unorm, other.to_rgba8().into_raw(), 4),
        };
        let mip_level_count = width.max(height).ilog2() + 1;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * depth), rows_per_image: None },
            texture.size(),
        );
        let halve = self.halves[usize::from(depth == 1)].get_or_init(|| {
            self.painter(&self.shader(include_str!("halve.wgsl")), ["corner", "picture"], format, None)
        });
        let level = |level| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        for smaller in 1..mip_level_count {
            let sources = [wgpu::BindingResource::TextureView(&level(smaller - 1))];
            paint(self, &mut encoder, &level(smaller), &[(halve, &sources)]);
        }
        self.queue.submit([encoder.finish()]);
        texture.create_view(&Default::default())
    }

    /// Lets a shader work out what is in a room of this many steps in each direction. `entry` runs once for every
    /// 4 by 4 by 4 of them, and writes to the only thing it is given.
    pub fn volume(&self, module: &wgpu::ShaderModule, entry: &str, size: u32) -> wgpu::TextureView {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: size },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        });
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        let groups = size.div_ceil(4);
        pass.dispatch_workgroups(groups, groups, groups);
        drop(pass);
        self.queue.submit([encoder.finish()]);
        view
    }

    /// Something to paint on that a later step looks at.
    pub fn sheet(&self, (width, height): (u32, u32), format: wgpu::TextureFormat) -> wgpu::TextureView {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        self.flat((width, height), format, usage).create_view(&Default::default())
    }

    fn flat(
        &self,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    /// For something that goes on where it began: only around the sides, or in every direction.
    pub fn sampler(&self, in_every_direction: bool) -> wgpu::Sampler {
        let upwards = if in_every_direction { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
        self.device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: upwards,
            address_mode_w: upwards,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        })
    }

    /// For something that ends at its sides.
    pub fn edge(&self) -> wgpu::Sampler {
        self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        })
    }

    pub fn uniform(&self, bytes: &[u8]) -> wgpu::Buffer {
        self.buffer(bytes, wgpu::BufferUsages::UNIFORM)
    }

    fn buffer(&self, bytes: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes.len() as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }

    pub fn shader(&self, source: &str) -> wgpu::ShaderModule {
        let source = wgpu::ShaderSource::Wgsl(source.into());
        self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source })
    }

    /// Fills the whole picture. With specks, which have 8 bytes each, it adds the light of a small square for each one.
    pub fn painter(
        &self,
        module: &wgpu::ShaderModule,
        [corner, pixel]: [&str; 2],
        format: wgpu::TextureFormat,
        specks: Option<&[u8]>,
    ) -> Painter {
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let blend = specks.is_some().then_some(wgpu::BlendState { color: add, alpha: add });
        self.blending(module, [corner, pixel], format, specks, blend)
    }

    /// Fills the whole picture too, but what was painted before shows where the alpha of a pixel is below 1. Colours come
    /// multiplied by it already.
    pub fn over(&self, module: &wgpu::ShaderModule, entries: [&str; 2], format: wgpu::TextureFormat) -> Painter {
        self.blending(module, entries, format, None, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING))
    }

    fn blending(
        &self,
        module: &wgpu::ShaderModule,
        [corner, pixel]: [&str; 2],
        format: wgpu::TextureFormat,
        specks: Option<&[u8]>,
        blend: Option<wgpu::BlendState>,
    ) -> Painter {
        let layout = [Some(wgpu::VertexBufferLayout {
            array_stride: SPECK,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Snorm16x2, offset: 0, shader_location: 0 },
                wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm16x2, offset: 4, shader_location: 1 },
            ],
        })];
        let is_specks = specks.is_some();
        let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(corner),
                compilation_options: Default::default(),
                buffers: if is_specks { &layout } else { &[] },
            },
            primitive: wgpu::PrimitiveState {
                topology: if is_specks {
                    wgpu::PrimitiveTopology::TriangleStrip
                } else {
                    wgpu::PrimitiveTopology::TriangleList
                },
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(pixel),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let specks = specks.map(|bytes| {
            let buffer = self.buffer(bytes, wgpu::BufferUsages::VERTEX);
            (buffer, (bytes.len() as u64 / SPECK) as u32)
        });
        Painter { pipeline, specks }
    }
}

/// One step of a picture.
pub struct Painter {
    pipeline: wgpu::RenderPipeline,
    specks: Option<(wgpu::Buffer, u32)>,
}

const SPECK: u64 = 8;

/// A painter with everything that it needs, in the order in which its shader wants it.
pub type Step<'a> = (&'a Painter, &'a [wgpu::BindingResource<'a>]);

fn paint(gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, onto: &wgpu::TextureView, steps: &[Step<'_>]) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: onto,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    });
    for (painter, sources) in steps {
        let entries: Vec<_> = (0..)
            .zip(*sources)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource: resource.clone() })
            .collect();
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &painter.pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        pass.set_pipeline(&painter.pipeline);
        pass.set_bind_group(0, &group, &[]);
        match &painter.specks {
            Some((buffer, count)) => {
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..4, 0..*count);
            }
            None => pass.draw(0..3, 0..1),
        }
    }
}

/// Where the last step is painted, and the way back from the graphics card.
pub struct Print {
    pub size: (u32, u32),
    texture: wgpu::Texture,
    back: wgpu::Buffer,
}

impl Print {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let back = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(Self::stride(size.0)) * u64::from(size.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self { size, texture: gpu.flat(size, COLOUR, usage), back }
    }

    /// The bytes of a line, with what the graphics card wants at its end.
    fn stride(width: u32) -> u32 {
        (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
    }

    /// Paints on every sheet of `before` in this order, and then the picture.
    pub fn paint(&self, gpu: &Gpu, before: &[(&wgpu::TextureView, &[Step<'_>])], last: &[Step<'_>]) -> Result<Picture> {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for (sheet, steps) in before {
            paint(gpu, &mut encoder, sheet, steps);
        }
        paint(gpu, &mut encoder, &self.texture.create_view(&Default::default()), last);
        let stride = Self::stride(self.size.0);
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.back,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None },
            },
            self.texture.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        let (tell, told) = std::sync::mpsc::channel();
        self.back.slice(..).map_async(wgpu::MapMode::Read, move |result| drop(tell.send(result)));
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        told.recv()??;
        let bytes = self.back.slice(..).get_mapped_range()?.to_vec();
        self.back.unmap();
        Ok(Picture { size: self.size, bytes, stride })
    }
}
