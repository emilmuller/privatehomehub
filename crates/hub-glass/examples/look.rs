//! Puts a few panes of glass on a picture, to see what a change of the shader does.
//!
//! ```sh
//! cargo run -p hub-glass --example look -- photo.jpg out.png
//! ```

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn main() {
    eprintln!("This works on Linux only, because glass is painted with Direct3D here.");
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn main() -> anyhow::Result<()> {
    use anyhow::Context as _;
    let mut words = std::env::args().skip(1);
    let photo = words.next().context("which picture?")?;
    let out = words.next().context("where to?")?;
    let photo = image::open(photo)?.resize_to_fill(2880, 1800, image::imageops::FilterType::Triangle).to_rgba8();
    let began = std::time::Instant::now();
    let looks = looks::Card::find()?.paint(&photo, &looks::panes(2.))?;
    println!("painted in {:?}", began.elapsed());
    looks.save(out)?;
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod looks {
    use std::sync::Arc;

    use anyhow::{Context as _, Result};
    use hub_glass::{Arrow, Behind, Edge, Glass, Light, Painter, Pane, Range, Shadow, Side, Target, Through};
    use image::RgbaImage;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    /// Goes with `Glass::material` in `hub-ui`. The numbers are from macOS 27: 0 is the Dock, 0.3 a button in a toolbar
    /// and 0.7 a menu.
    fn glass(unit: f32, dark: bool, radius: f32, thick: f32) -> Glass {
        let between = |thin: f32, thick_one: f32| thin + (thick_one - thin) * thick;
        let share = 0.15 + 0.6 * thick;
        Glass {
            behind: Behind::Drawn,
            unit,
            corners: [radius * unit; 4],
            blur: (1. + 40. * thick * thick) * unit,
            tint: if dark { [0.17, 0.17, 0.18, share] } else { [0.99, 0.99, 0.99, share] },
            ground: [0.12, 0.13, 0.16, 1.],
            range: if dark { Range::AtMost(between(0.1, 0.045)) } else { Range::AtLeast(between(0.4, 0.8)) },
            through: Through {
                light: between(0.85, 0.35),
                color: [between(1.5, 1.); 3],
                toward: if dark { between(0.45, 0.) } else { between(0.6, 1.) },
            },
            edge: Edge { width: 16., bends: 20., apart: 0.06, shine: 1., ..Edge::default() }.times(unit),
            outline: 0.07,
            sides: between(0.6, 0.),
            shadow: Shadow { down: 6. * unit, blur: 10. * unit, dark: between(0.06, 0.3) },
            light: Light::default(),
            arrow: None,
        }
    }

    /// The same with an arrow out of this side, this far along it.
    fn pointing(glass: Glass, side: Side, at: f32) -> Glass {
        let unit = glass.unit;
        Glass { arrow: Some(Arrow { side, at: at * unit, high: 10.5 * unit }), ..glass }
    }

    /// The window is 1440 by 900, with `unit` pixels for each of them.
    pub fn panes(unit: f32) -> Vec<Vec<Pane>> {
        let pane = |glass: Glass, [left, top, width, height]: [f32; 4]| {
            let place = [left, top, left + width, top + height].map(|length| length * unit);
            Pane::new(&glass, place, [0., 0., 1440. * unit, 900. * unit], 1.)
        };
        let mut all = Vec::new();
        for (dark, left) in [(true, 40.), (false, 740.)] {
            all.extend([
                pane(glass(unit, dark, 22., 0.), [left, 60., 170., 170.]),
                pane(glass(unit, dark, 22., 0.), [left + 182., 60., 352., 170.]),
                pane(glass(unit, dark, 18., 0.3), [left, 260., 90., 36.]),
                pane(glass(unit, dark, 18., 0.3), [left + 100., 260., 36., 36.]),
                pane(glass(unit, dark, 18., 0.3), [left + 146., 260., 260., 36.]),
                pane(glass(unit, dark, 13., 0.7), [left, 330., 240., 330.]),
                pane(glass(unit, dark, 26., 1.), [left + 270., 330., 330., 220.]),
                pane(pointing(glass(unit, dark, 20., 0.6), Side::Top, 128.), [left + 270., 590., 256., 130.]),
                pane(pointing(glass(unit, dark, 20., 0.3), Side::Left, 40.), [left + 560., 590., 110., 130.]),
                pane(glass(unit, dark, 24., 0.), [left, 760., 640., 74.]),
            ]);
        }
        vec![all]
    }

    pub struct Card {
        device: wgpu::Device,
        queue: wgpu::Queue,
    }

    impl Card {
        pub fn find() -> Result<Self> {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
            let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
            device.on_uncaptured_error(Arc::new(|error| panic!("{error}")));
            Ok(Self { device, queue })
        }

        /// Each of `panes` lies on all those before.
        pub fn paint(&self, picture: &RgbaImage, panes: &[Vec<Pane>]) -> Result<RgbaImage> {
            let (width, height) = picture.dimensions();
            let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
            let window = self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let row =
                |bytes| wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes), rows_per_image: None };
            self.queue.write_texture(window.as_image_copy(), picture.as_raw(), row(width * 4), size);
            let view = window.create_view(&Default::default());
            let mut painter = Painter::default();
            let mut encoder = self.device.create_command_encoder(&Default::default());
            for panes in panes {
                let target = Target { format: FORMAT, depth: None };
                let panes = painter.look(&self.device, &mut encoder, &window, target, panes).context("no glass")?;
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                });
                painter.paint(&mut pass, panes);
            }
            let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(stride) * u64::from(height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let onto = wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: row(stride) };
            encoder.copy_texture_to_buffer(window.as_image_copy(), onto, size);
            painter.finish(&self.queue);
            self.queue.submit([encoder.finish()]);
            buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("the picture can be read"));
            self.device.poll(wgpu::PollType::wait_indefinitely())?;
            let bytes = buffer.get_mapped_range(..)?;
            let rows = bytes.chunks(stride as usize).flat_map(|row| &row[..width as usize * 4]);
            RgbaImage::from_raw(width, height, rows.copied().collect()).context("not all of the picture came back")
        }
    }
}
