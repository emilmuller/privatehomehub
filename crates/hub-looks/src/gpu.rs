//! The graphics card, and the few things that all steps of a picture ask it for.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::{Context, Result};
use wgpu::util::DeviceExt;

/// For light and for numbers that a picture of ordinary colours could not hold.
pub(crate) const FINE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub name: String,
    /// It is a card of its own, not a part of the processor, so it can do several times the work.
    pub is_strong: bool,
    /// Something went wrong with it that only a new beginning helps against, such as a driver that was updated.
    lost: Arc<AtomicBool>,
}

impl Gpu {
    /// The one that saves power, because a call is long and a laptop gets warm.
    pub fn find() -> Result<Self> {
        let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle();
        if cfg!(windows) {
            wanted.backends = wgpu::Backends::DX12;
        }
        let instance = wgpu::Instance::new(wanted);
        let power_preference = wgpu::PowerPreference::LowPower;
        let options = wgpu::RequestAdapterOptions { power_preference, ..Default::default() };
        Self::of(&pollster::block_on(instance.request_adapter(&options)).context("no graphics card")?)
    }

    pub(crate) fn of(adapter: &wgpu::Adapter) -> Result<Self> {
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))?;
        let lost = Arc::<AtomicBool>::default();
        let (gone, wrong) = (lost.clone(), lost.clone());
        device.set_device_lost_callback(move |why, message| {
            if why != wgpu::DeviceLostReason::Destroyed {
                tracing::warn!("The graphics card is gone: {message}");
            }
            gone.store(true, Ordering::Relaxed);
        });
        device.on_uncaptured_error(Arc::new(move |error| {
            tracing::error!("The graphics card refuses: {error}");
            wrong.store(true, Ordering::Relaxed);
        }));
        let wgpu::AdapterInfo { name, device_type, .. } = adapter.get_info();
        Ok(Self { device, queue, name, is_strong: device_type == wgpu::DeviceType::DiscreteGpu, lost })
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    pub(crate) fn shader(&self, source: &str) -> wgpu::ShaderModule {
        let source = wgpu::ShaderSource::Wgsl(source.into());
        self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source })
    }

    pub(crate) fn uniform<T: bytemuck::Pod>(&self, value: &T) -> wgpu::Buffer {
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(value),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        })
    }

    pub(crate) fn numbers(&self, values: &[f32]) -> wgpu::Buffer {
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(values),
            usage: wgpu::BufferUsages::STORAGE,
        })
    }

    pub(crate) fn room_for(&self, size: u64) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    /// A picture that is painted by one step and used by another one.
    pub fn canvas(&self, (width, height): (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    /// Brings a picture with red, green, blue and opacity to the graphics card.
    pub fn take(&self, picture: &image::RgbaImage, format: wgpu::TextureFormat) -> wgpu::Texture {
        let texture = self.canvas(picture.dimensions(), format);
        self.queue.write_texture(
            texture.as_image_copy(),
            picture.as_raw(),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(picture.width() * 4), rows_per_image: None },
            texture.size(),
        );
        texture
    }

    /// Brings a picture back to memory. Slow, so only for trying things out.
    pub fn bring_back(&self, texture: &wgpu::Texture) -> Result<image::RgbaImage> {
        let (width, height) = (texture.width(), texture.height());
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |_| ());
        self.device.poll(wgpu::PollType::wait_indefinitely())?;
        let bytes = buffer.get_mapped_range(..)?;
        let rows = bytes.chunks(row as usize).flat_map(|line| &line[..width as usize * 4]).copied().collect();
        image::RgbaImage::from_raw(width, height, rows).context("a picture of another size")
    }

    pub(crate) fn sampler(&self) -> wgpu::Sampler {
        self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        })
    }

    /// One step that counts with numbers.
    pub(crate) fn counter(&self, shader: &str) -> wgpu::ComputePipeline {
        self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &self.shader(shader),
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        })
    }

    /// One step that paints whole pictures, all at once if there are several.
    pub(crate) fn painter(&self, shader: &str, formats: &[wgpu::TextureFormat]) -> Painter {
        let module = self.shader(&format!("{}\n{shader}", include_str!("shaders/whole.wgsl")));
        let targets: Vec<_> = formats.iter().map(|&format| Some(format.into())).collect();
        let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
                entry_point: Some("paint"),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        });
        Painter(pipeline)
    }

    pub(crate) fn bind(&self, layout: &wgpu::BindGroupLayout, things: &[wgpu::BindingResource<'_>]) -> wgpu::BindGroup {
        let entries: Vec<_> = things
            .iter()
            .enumerate()
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding: binding as u32, resource: resource.clone() })
            .collect();
        self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
    }
}

pub(crate) struct Painter(wgpu::RenderPipeline);

impl Painter {
    pub fn paint(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        onto: &[&wgpu::TextureView],
        with: &[wgpu::BindingResource<'_>],
    ) {
        let attachments: Vec<_> = onto
            .iter()
            .map(|view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let bound = gpu.bind(&self.0.get_bind_group_layout(0), with);
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &attachments, ..Default::default() });
        pass.set_pipeline(&self.0);
        pass.set_bind_group(0, &bound, &[]);
        pass.draw(0..3, 0..1);
    }
}
