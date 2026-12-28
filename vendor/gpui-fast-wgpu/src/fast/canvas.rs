// Added by Private Home Hub, see ../../CHANGES.md.
//! What a window is drawn on when nobody may look at the window itself.
//!
//! Glass shows what the window has drawn below it, so it has to look at that. OpenGL only lets a window be drawn on, and
//! with that also browsers without WebGPU. There, everything goes on a picture of our own first, and then that goes on the
//! window as a whole.

use gpui::{DevicePixels, Size};

const SHOW: &str = "
@group(0) @binding(0) var canvas: texture_2d<f32>;

@vertex
fn whole(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let at = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0);
}

@fragment
fn show(@builtin(position) place: vec4f) -> @location(0) vec4f {
    return textureLoad(canvas, vec2i(place.xy), 0);
}
";

/// Whether glass on this window can look at the window itself.
///
/// wgpu says no for every browser. But a page may do with its canvas what it wants if it draws with WebGPU, see
/// <https://gpuweb.github.io/gpuweb/#dom-gpucanvasconfiguration-usage>.
pub(crate) fn can_look_at(surface: wgpu::TextureUsages, backend: wgpu::Backend) -> bool {
    surface.contains(wgpu::TextureUsages::COPY_SRC) || backend == wgpu::Backend::BrowserWebGpu
}

/// Costs nothing until somebody asks for it.
#[derive(Default)]
pub(crate) struct Canvas {
    tools: Option<Tools>,
    picture: Option<Picture>,
}

struct Tools {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
}

struct Picture {
    size: Size<DevicePixels>,
    view: wgpu::TextureView,
    shows: wgpu::BindGroup,
}

impl Canvas {
    /// The canvas for a window of this size and format.
    pub(crate) fn of(
        &mut self,
        device: &wgpu::Device,
        size: Size<DevicePixels>,
        format: wgpu::TextureFormat,
    ) -> wgpu::TextureView {
        if self.tools.as_ref().is_none_or(|tools| tools.format != format) {
            self.tools = Some(Tools::new(device, format));
            self.picture = None;
        }
        if self.picture.as_ref().is_none_or(|picture| picture.size != size) {
            let pipeline = self.tools.as_ref().map(|tools| &tools.pipeline);
            self.picture = pipeline.map(|pipeline| Picture::new(device, size, format, pipeline));
        }
        self.picture.as_ref().expect("a canvas that was just made").view.clone()
    }

    /// Shows what is on it on the window.
    pub(crate) fn show(&self, device: &wgpu::Device, queue: &wgpu::Queue, window: &wgpu::TextureView) {
        let (Some(tools), Some(picture)) = (&self.tools, &self.picture) else { return };
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("canvas"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: window,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&tools.pipeline);
        pass.set_bind_group(0, &picture.shows, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        queue.submit([encoder.finish()]);
    }
}

impl Tools {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("canvas"),
            source: wgpu::ShaderSource::Wgsl(SHOW.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("canvas"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("whole"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("show"),
                targets: &[Some(format.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { format, pipeline }
    }
}

impl Picture {
    fn new(
        device: &wgpu::Device,
        size: Size<DevicePixels>,
        format: wgpu::TextureFormat,
        pipeline: &wgpu::RenderPipeline,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("canvas"),
            size: wgpu::Extent3d {
                width: size.width.0 as u32,
                height: size.height.0 as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let shows = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("canvas"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self { size, view, shows }
    }
}
