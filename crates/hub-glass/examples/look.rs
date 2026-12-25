//! Puts a few panes of glass on a picture, to see what a change of the shader does.
//!
//! ```sh
//! cargo run -p hub-glass --example look -- crates/hub-scenes/photos/autumn.jpg out.png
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
    let photo = image::open(photo)?.resize_to_fill(1600, 1000, image::imageops::FilterType::Triangle).to_rgba8();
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
    use hub_glass::{Behind, Edge, Glass, Light, Painter, Pane, Range, Shadow, Target, Through};
    use image::RgbaImage;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    fn dark(unit: f32, radius: f32) -> Glass {
        Glass {
            behind: Behind::Drawn,
            unit,
            corners: [radius * unit; 4],
            blur: 7. * unit,
            tint: [0.10, 0.11, 0.14, 0.30],
            ground: [0.12, 0.13, 0.16, 1.],
            range: Range::AtMost(0.115),
            through: Through::vivid(1.35),
            edge: Edge { width: 16., height: 18., base: 10., apart: 0.06, shine: 0.75, sky: 0.7 }.times(unit),
            outline: 0.18,
            shadow: Shadow { down: 10. * unit, blur: 16. * unit, dark: 0.42 },
            light: Light::default(),
        }
    }

    fn light(unit: f32, radius: f32) -> Glass {
        Glass {
            tint: [1., 1., 1., 0.12],
            ground: [0.97, 0.97, 0.98, 1.],
            range: Range::AtLeast(0.52),
            edge: Edge { shine: 0.9, sky: 1., ..dark(unit, radius).edge },
            outline: 0.10,
            shadow: Shadow { down: 8. * unit, blur: 14. * unit, dark: 0.22 },
            ..dark(unit, radius)
        }
    }

    /// The window is 800 by 500, with `unit` pixels for each of them.
    pub fn panes(unit: f32) -> Vec<Vec<Pane>> {
        let pane = |glass: Glass, [left, top, width, height]: [f32; 4]| {
            let place = [left, top, left + width, top + height].map(|length| length * unit);
            Pane::new(&glass, place, [0., 0., 800. * unit, 500. * unit], 1.)
        };
        let lens = Glass { blur: 0., range: Range::Whole, tint: [0.; 4], ..dark(unit, 60.) };
        let edge = Edge { width: 44., height: 46., base: 20., apart: 0.06, shine: 0.9, sky: 0.8 }.times(unit);
        let lens = Glass { edge, through: Through::vivid(1.05), ..lens };
        let lit = Light { at: [30. * unit, 24. * unit], reach: 90. * unit, bright: 0.7, color: [1.; 3] };
        let button = Glass { light: lit, tint: [0.1, 0.45, 0.95, 0.55], ..dark(unit, 18.) };
        let first = vec![
            pane(dark(unit, 24.), [180., 420., 440., 62.]),
            pane(dark(unit, 18.), [250., 16., 300., 36.]),
            pane(dark(unit, 20.), [30., 80., 230., 150.]),
            pane(light(unit, 20.), [285., 80., 230., 150.]),
            pane(dark(unit, 8.), [30., 250., 230., 150.]),
            pane(light(unit, 8.), [285., 250., 230., 150.]),
            pane(lens, [560., 80., 120., 120.]),
            pane(button, [560., 230., 180., 36.]),
        ];
        let over =
            vec![pane(light(unit, 14.), [600., 290., 170., 110.]), pane(dark(unit, 14.), [196., 432., 60., 38.])];
        vec![first, over]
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
