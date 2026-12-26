//! Draws the icon with wgpu, which gpui draws with on Linux.

use std::ops::Range;

use super::Drawn;
use crate::Target;

/// So many icons can be drawn in one frame. Each needs a place of its own in a buffer, because the graphics card only
/// begins when all of the frame is known.
const MOST: usize = 512;

/// Draws the icons of one window. Costs nothing until there is one.
///
/// [`Self::add`] says which ones, [`Self::paint`] draws them within a render pass, and [`Self::finish`] is for when all of
/// the frame is recorded, before it goes to the graphics card.
#[derive(Default)]
pub struct Painter {
    tools: Option<Tools>,
    sparks: Vec<Drawn>,
}

impl Painter {
    /// Prepares these icons for a target of this size. The result is for [`Self::paint`].
    pub fn add(
        &mut self,
        device: &wgpu::Device,
        target: Target,
        size: (u32, u32),
        sparks: impl IntoIterator<Item = Drawn>,
    ) -> Range<u32> {
        let size = (size.0 as f32, size.1 as f32);
        let first = self.sparks.len();
        let seen = sparks.into_iter().filter(Drawn::is_seen).map(|spark| spark.within(size));
        self.sparks.extend(seen.take(MOST - first));
        if self.sparks.len() > first && !self.tools.as_ref().is_some_and(|tools| tools.is_for(device, target)) {
            self.tools = Some(Tools::new(device, target));
        }
        first as u32..self.sparks.len() as u32
    }

    /// Draws what [`Self::add`] has prepared. Changes the pipeline and the bind group 0 of the pass.
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>, sparks: Range<u32>) {
        let Some(tools) = self.tools.as_ref().filter(|_| !sparks.is_empty()) else { return };
        pass.set_pipeline(&tools.pipeline);
        for spark in sparks {
            pass.set_bind_group(0, &tools.group, &[spark * tools.stride]);
            pass.draw(0..4, 0..1);
        }
    }

    /// Hands the icons of this frame to the graphics card, and begins with the next frame.
    pub fn finish(&mut self, queue: &wgpu::Queue) {
        if let Some(tools) = self.tools.as_ref().filter(|_| !self.sparks.is_empty()) {
            let mut bytes = vec![0; self.sparks.len() * tools.stride as usize];
            for (place, spark) in bytes.chunks_exact_mut(tools.stride as usize).zip(&self.sparks) {
                place[..size_of::<Drawn>()].copy_from_slice(bytemuck::bytes_of(spark));
            }
            queue.write_buffer(&tools.sparks, 0, &bytes);
        }
        self.sparks.clear();
    }
}

struct Tools {
    device: wgpu::Device,
    target: Target,
    pipeline: wgpu::RenderPipeline,
    sparks: wgpu::Buffer,
    group: wgpu::BindGroup,
    /// How far it is from one icon to the next in `sparks`.
    stride: u32,
}

impl Tools {
    fn is_for(&self, device: &wgpu::Device, target: Target) -> bool {
        self.device == *device && self.target == target
    }

    fn new(device: &wgpu::Device, target: Target) -> Self {
        let label = Some("the assistant's icon");
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let stride = (size_of::<Drawn>() as u32).next_multiple_of(device.limits().min_uniform_buffer_offset_alignment);
        let sparks = device.create_buffer(&wgpu::BufferDescriptor {
            label,
            size: u64::from(stride) * MOST as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let size = wgpu::BufferSize::new(size_of::<Drawn>() as u64);
        let one = wgpu::BufferBinding { buffer: &sparks, offset: 0, size };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label,
            layout: &layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(one) }],
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("spark.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label,
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("spark_corner"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("spark_light"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target.format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: target.depth.map(|format| wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { device: device.clone(), target, pipeline, sparks, group, stride }
    }
}
