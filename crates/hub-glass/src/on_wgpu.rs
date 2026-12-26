//! Paints glass with wgpu, which gpui draws with on Linux.

use std::ops::Range;

use wgpu::util::DeviceExt;

use crate::{
    blur::{HALVES, Part, Room},
    pane::{Pane, Step},
};

/// So many panes can be painted in one frame. Each needs a place of its own in a buffer, because the graphics card only
/// begins when all of the frame is known.
const PANES: u64 = 256;
/// Light has more steps than the screen, so that a dark sky has no bands when it is blurred.
const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// What glass is painted on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub format: wgpu::TextureFormat,
    /// Of the picture that says what is in front of what. Glass stays behind whatever has a greater depth.
    pub depth: Option<wgpu::TextureFormat>,
}

/// Paints the glass of one window. Costs nothing until there is some.
///
/// First [`Self::look`] at what the window has drawn, outside of a render pass, and then [`Self::paint`] the panes over
/// it. Panes that don't overlap can be painted after the same look. When all of the frame is recorded, [`Self::finish`]
/// it before it goes to the graphics card.
#[derive(Default)]
pub struct Painter {
    tools: Option<Tools>,
    pictures: Option<Pictures>,
    panes: Vec<Pane>,
    /// So many frames ago somebody last looked at the pictures.
    unused: u32,
}

/// The pictures of a large window take some memory, so they go when nothing looked at them for so many frames.
const KEEPS: u32 = 300;

impl Painter {
    /// Looks at what is behind these panes. The result is for [`Self::paint`], or `None` if there is nothing to paint.
    pub fn look(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        window: &wgpu::Texture,
        target: Target,
        panes: &[Pane],
    ) -> Option<Range<u32>> {
        let first = self.panes.len();
        let room = Room::new((window.width(), window.height()));
        let can_look = window.usage().contains(wgpu::TextureUsages::COPY_SRC);
        let more = panes.iter().take(PANES as usize - first);
        self.panes.extend(more.map(|pane| room.place(if can_look { *pane } else { pane.solid() })));
        let panes = first as u32..self.panes.len() as u32;
        if panes.start == panes.end {
            return None;
        }
        let parts = room.parts(&self.panes[first..]);

        let tools = match &mut self.tools {
            Some(tools) if tools.is_for(device, target) => tools,
            tools => {
                self.pictures = None;
                tools.insert(Tools::new(device, target))
            }
        };
        let Some((of_window, halves)) = parts.split_first() else { return Some(panes) };
        self.unused = 0;
        let pictures = match &mut self.pictures {
            Some(pictures) if pictures.room == room => pictures,
            pictures => pictures.insert(Pictures::new(device, tools, room)),
        };
        for part in of_window {
            let origin = wgpu::Origin3d { x: part.left, y: part.top, z: 0 };
            let place = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            };
            let size = wgpu::Extent3d { width: part.width, height: part.height, depth_or_array_layers: 1 };
            encoder.copy_texture_to_texture(place(window), place(&pictures.sharp), size);
        }
        for (at, parts) in halves.iter().enumerate() {
            pictures.halve(at, parts, tools, encoder);
        }
        Some(panes)
    }

    /// Paints panes that [`Self::look`] has looked behind. Changes the pipeline and the bind group 0 of the pass.
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>, panes: Range<u32>) {
        let Some(tools) = &self.tools else { return };
        let looks = self.pictures.as_ref().map_or(&tools.nothing, |pictures| &pictures.glass);
        pass.set_pipeline(&tools.glass);
        for pane in panes {
            pass.set_bind_group(0, looks, &[pane * tools.stride]);
            pass.draw(0..4, 0..1);
        }
    }

    /// Hands the panes of this frame to the graphics card, and begins with the next frame.
    pub fn finish(&mut self, queue: &wgpu::Queue) {
        let Some(tools) = &self.tools else { return };
        if !self.panes.is_empty() {
            let mut bytes = vec![0; self.panes.len() * tools.stride as usize];
            for (place, pane) in bytes.chunks_exact_mut(tools.stride as usize).zip(&self.panes) {
                place[..size_of::<Pane>()].copy_from_slice(bytemuck::bytes_of(pane));
            }
            queue.write_buffer(&tools.panes, 0, &bytes);
        }
        self.panes.clear();
        self.unused = self.unused.saturating_add(1);
        if self.unused > KEEPS {
            self.pictures = None;
        }
    }
}

/// What stays the same for windows of any size.
struct Tools {
    device: wgpu::Device,
    target: Target,
    halving: wgpu::BindGroupLayout,
    looking: wgpu::BindGroupLayout,
    first_half: wgpu::RenderPipeline,
    next_half: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    smoothly: wgpu::Sampler,
    panes: wgpu::Buffer,
    /// For panes that nobody sees through.
    nothing: wgpu::BindGroup,
    /// How far it is from one pane to the next in `panes`.
    stride: u32,
}

impl Tools {
    fn is_for(&self, device: &wgpu::Device, target: Target) -> bool {
        self.device == *device && self.target == target
    }

    fn new(device: &wgpu::Device, target: Target) -> Self {
        let uniform = |binding, moves| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: moves,
                min_binding_size: None,
            },
            count: None,
        };
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("glass"), entries })
        };
        let looking = layout(&[uniform(0, true), texture(1), texture(2), sampler(3)]);
        let halving = layout(&[uniform(0, false), texture(1), sampler(2)]);
        let shader = device.create_shader_module(wgpu::include_wgsl!("glass.wgsl"));
        let pipeline = |vertex, fragment, groups: &[Option<&wgpu::BindGroupLayout>], onto, blend, depth, topology| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(fragment),
                    bind_group_layouts: groups,
                    immediate_size: 0,
                })),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: onto,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: depth,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let half = |fragment| {
            let all = wgpu::PrimitiveTopology::TriangleList;
            pipeline("whole", fragment, &[None, Some(&halving)], LIGHT, None, None, all)
        };
        let depth = target.depth.map(|format| wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: Default::default(),
            bias: Default::default(),
        });
        let stride = (size_of::<Pane>() as u32).next_multiple_of(device.limits().min_uniform_buffer_offset_alignment);
        let smoothly = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glass"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let panes = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("panes of glass"),
            size: u64::from(stride) * PANES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let blank = picture(device, (1, 1), 1, LIGHT, wgpu::TextureUsages::empty()).create_view(&Default::default());
        let nothing = looks_at(device, &looking, &panes, [&blank, &blank], &smoothly);
        Self {
            first_half: half("first_half"),
            next_half: half("next_half"),
            glass: pipeline(
                "glass_corner",
                "glass",
                &[Some(&looking)],
                target.format,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                depth,
                wgpu::PrimitiveTopology::TriangleStrip,
            ),
            smoothly,
            panes,
            nothing,
            device: device.clone(),
            target,
            halving,
            looking,
            stride,
        }
    }
}

fn picture(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    mip_level_count: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("behind glass"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

/// What a pane needs: the panes, the pictures of what is behind them, sharp and soft, and how to look at those.
fn looks_at(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    panes: &wgpu::Buffer,
    [sharp, soft]: [&wgpu::TextureView; 2],
    smoothly: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let size = wgpu::BufferSize::new(size_of::<Pane>() as u64);
    let pane = wgpu::BufferBinding { buffer: panes, offset: 0, size };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("behind glass"),
        layout,
        entries: &[
            entry(0, wgpu::BindingResource::Buffer(pane)),
            entry(1, wgpu::BindingResource::TextureView(sharp)),
            entry(2, wgpu::BindingResource::TextureView(soft)),
            entry(3, wgpu::BindingResource::Sampler(smoothly)),
        ],
    })
}

/// What is behind the glass, for a window of one size.
struct Pictures {
    room: Room,
    sharp: wgpu::Texture,
    /// Each half, and what it is made from.
    halves: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
    glass: wgpu::BindGroup,
}

impl Pictures {
    fn new(device: &wgpu::Device, tools: &Tools, room: Room) -> Self {
        let half = (room.whole.0 / 2, room.whole.1 / 2);
        let sharp = picture(device, room.window, 1, tools.target.format, wgpu::TextureUsages::COPY_DST);
        let soft = picture(device, half, HALVES as u32, LIGHT, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let (sharp_view, soft_view) = (sharp.create_view(&Default::default()), soft.create_view(&Default::default()));
        let views: Vec<_> = (0..HALVES as u32)
            .map(|level| {
                soft.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let glass = looks_at(device, &tools.looking, &tools.panes, [&sharp_view, &soft_view], &tools.smoothly);
        let groups: Vec<_> = (0..HALVES)
            .map(|at| {
                let step: Step = room.step(at + 1);
                let step = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("half as large"),
                    contents: bytemuck::bytes_of(&step),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let before = if at == 0 { &sharp_view } else { &views[at - 1] };
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("half as large"),
                    layout: &tools.halving,
                    entries: &[
                        entry(0, step.as_entire_binding()),
                        entry(1, wgpu::BindingResource::TextureView(before)),
                        entry(2, wgpu::BindingResource::Sampler(&tools.smoothly)),
                    ],
                })
            })
            .collect();
        Self { room, sharp, halves: views.into_iter().zip(groups).collect(), glass }
    }

    fn halve(&self, at: usize, parts: &[Part], tools: &Tools, encoder: &mut wgpu::CommandEncoder) {
        let (onto, from) = &self.halves[at];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("behind glass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: onto,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(if at == 0 { &tools.first_half } else { &tools.next_half });
        pass.set_bind_group(1, from, &[]);
        for part in parts {
            pass.set_scissor_rect(part.left, part.top, part.width, part.height);
            pass.draw(0..3, 0..1);
        }
    }
}
