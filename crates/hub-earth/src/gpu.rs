//! Lets the graphics card draw a picture that nobody sees until the app shows it.

use std::num::NonZeroU32;

use anyhow::{Context, Result};
use image::{DynamicImage, GenericImageView};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Gpu {
    pub fn find() -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        // The one that uses little power is more than fast enough.
        let options =
            wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::LowPower, ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&options)).context("no graphics card")?;
        let limits = wgpu::Limits { max_texture_dimension_2d: 8192, ..wgpu::Limits::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits.using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))?;
        Ok(Self { device, queue })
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
        let halve = Painter::new(self, include_str!("halve.wgsl"), format);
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
            halve.paint(self, &mut encoder, &level(smaller), &sources);
        }
        self.queue.submit([encoder.finish()]);
        texture.create_view(&Default::default())
    }

    pub fn sampler(&self) -> wgpu::Sampler {
        self.device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        })
    }

    pub fn uniform(&self, bytes: &[u8]) -> wgpu::Buffer {
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }

    pub fn painter(&self, shader: &str) -> Painter {
        Painter::new(self, shader, FORMAT)
    }
}

/// A shader that fills whatever it is given.
pub struct Painter {
    pipeline: wgpu::RenderPipeline,
}

impl Painter {
    fn new(gpu: &Gpu, shader: &str, format: wgpu::TextureFormat) -> Self {
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(shader.into()),
        });
        let pipeline = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("corner"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("picture"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None::<NonZeroU32>,
            cache: None,
        });
        Self { pipeline }
    }

    fn paint(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        onto: &wgpu::TextureView,
        sources: &[wgpu::BindingResource<'_>],
    ) {
        let entries: Vec<_> = (0..)
            .zip(sources)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource: resource.clone() })
            .collect();
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: onto,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// What is drawn on, and the way back from the graphics card.
pub struct Canvas {
    pub size: (u32, u32),
    texture: wgpu::Texture,
    back: wgpu::Buffer,
}

impl Canvas {
    pub fn new(gpu: &Gpu, (width, height): (u32, u32)) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let back = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(Self::stride(width) * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self { size: (width, height), texture, back }
    }

    /// The bytes of a line, with what the graphics card wants at its end.
    fn stride(width: u32) -> u32 {
        (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
    }

    /// Paints it, and hands over the pixels as blue, green, red and alpha with the length of a line.
    pub fn paint(&self, gpu: &Gpu, painter: &Painter, sources: &[wgpu::BindingResource<'_>]) -> Result<(Vec<u8>, u32)> {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        painter.paint(gpu, &mut encoder, &self.texture.create_view(&Default::default()), sources);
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
        let pixels = self.back.slice(..).get_mapped_range()?.to_vec();
        self.back.unmap();
        Ok((pixels, stride))
    }
}
