use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use crate::{gpu::Gpu, seen::Seen};

/// How many cells the processor gets to see, instead of two million points.
const CELLS: (u32, u32) = (96, 56);
const BYTES: u64 = CELLS.0 as u64 * CELLS.1 as u64 * 32;

const FREE: u8 = 0;
const COMING: u8 = 1;
const THERE: u8 = 2;

/// Brings a tiny summary of each picture to the processor, without ever waiting for the graphics card.
pub(crate) struct Glance {
    counter: wgpu::ComputePipeline,
    cells: wgpu::Buffer,
    copies: Vec<Copy>,
}

struct Copy {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

impl Glance {
    pub fn new(gpu: &Gpu) -> Self {
        let copy = |_| Copy {
            buffer: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: BYTES,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            state: Arc::new(AtomicU8::new(FREE)),
        };
        Self {
            counter: gpu.counter(include_str!("shaders/glance.wgsl")),
            cells: gpu.room_for(BYTES),
            copies: (0..3).map(copy).collect(),
        }
    }

    /// Looks at what was found in a picture. Leaves the picture out if the graphics card is busy with earlier ones.
    pub fn look(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, found: &wgpu::Texture) {
        let Some(copy) = self.copies.iter().find(|copy| copy.state.load(Ordering::Acquire) == FREE) else { return };
        let sizes = gpu.uniform(&[found.width(), found.height(), CELLS.0, CELLS.1]);
        let view = found.create_view(&Default::default());
        let things =
            [sizes.as_entire_binding(), wgpu::BindingResource::TextureView(&view), self.cells.as_entire_binding()];
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&self.counter);
        pass.set_bind_group(0, &gpu.bind(&self.counter.get_bind_group_layout(0), &things), &[]);
        pass.dispatch_workgroups(CELLS.0.div_ceil(8), CELLS.1.div_ceil(8), 1);
        drop(pass);
        encoder.copy_buffer_to_buffer(&self.cells, 0, &copy.buffer, 0, BYTES);
        copy.state.store(COMING, Ordering::Release);
        let state = copy.state.clone();
        encoder.map_buffer_on_submit(&copy.buffer, wgpu::MapMode::Read, .., move |result| {
            state.store(if result.is_ok() { THERE } else { COMING }, Ordering::Release);
        });
    }

    /// What has come since the last time.
    pub fn last(&self, gpu: &Gpu) -> Option<Seen> {
        gpu.device.poll(wgpu::PollType::Poll).ok()?;
        let mut last = None;
        for copy in self.copies.iter().filter(|copy| copy.state.load(Ordering::Acquire) == THERE) {
            if let Ok(bytes) = copy.buffer.get_mapped_range(..) {
                last = Some(Seen::read(CELLS.0 as usize, CELLS.1 as usize, bytemuck::cast_slice(&bytes)));
            }
            copy.buffer.unmap();
            copy.state.store(FREE, Ordering::Release);
        }
        last
    }
}
