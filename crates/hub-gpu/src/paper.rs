//! What a picture ends up on: a sheet of our own, or one that a window shows as it is.

use std::sync::OnceLock;

use anyhow::Result;

use crate::{COLOUR, Gpu, Picture, paint};

/// A sheet for a whole picture.
pub struct Paper {
    texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    is_shared: bool,
    /// The way back into the memory of the computer, for whoever reads it again and again.
    back: OnceLock<wgpu::Buffer>,
}

impl Paper {
    fn new(texture: wgpu::Texture, is_shared: bool) -> Self {
        Self { view: texture.create_view(&Default::default()), texture, is_shared, back: OnceLock::new() }
    }

    /// One that a window shows, and that nobody reads.
    #[cfg(windows)]
    pub(crate) fn of_screen(texture: wgpu::Texture) -> Self {
        Self::new(texture, false)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }

    /// Whoever else looks at it has to find it the way that every program expects.
    pub(crate) fn hand_over(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.is_shared {
            let texture = &self.texture;
            let done = wgpu::TextureTransition { texture, selector: None, state: wgpu::TextureUses::PRESENT };
            encoder.transition_resources(std::iter::empty(), std::iter::once(done));
        }
    }
}

const USAGE: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC);

impl Gpu {
    /// One that only this graphics card and [`Self::read`] get to see.
    pub fn paper(&self, size: (u32, u32)) -> Paper {
        Paper::new(self.flat(size, COLOUR, USAGE), false)
    }

    /// One that belongs to a window, so that a picture is there as soon as it is painted. Say its size, and what Windows
    /// calls it. It has to be a texture with the format [`COLOUR`] on the same graphics card.
    #[cfg(windows)]
    pub fn shared(&self, size: (u32, u32), handle: &std::os::windows::io::OwnedHandle) -> Result<Paper> {
        use std::os::windows::io::AsRawHandle;

        use anyhow::{Context, ensure};
        use wgpu::hal::{api::Dx12, dx12};
        use windows::Win32::{Foundation::HANDLE, Graphics::Direct3D12::ID3D12Resource};

        let (width, height) = size;
        let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        #[expect(
            unsafe_code,
            reason = "another part of the app made it with Direct3D, and wgpu knows nothing about that"
        )]
        let texture = unsafe {
            let device = self.device.as_hal::<Dx12>().context("Direct3D 12 does not draw here")?;
            let mut opened: Option<ID3D12Resource> = None;
            device.raw_device().OpenSharedHandle(HANDLE(handle.as_raw_handle()), &mut opened)?;
            let opened = opened.context("nothing is behind the handle")?;
            let is = opened.GetDesc();
            ensure!((is.Width, is.Height) == (u64::from(width), height), "the sheet has another size");
            let texture =
                dx12::Device::texture_from_raw(opened, COLOUR, wgpu::TextureDimension::D2, extent, 1, 1, None);
            drop(device);
            let desc = wgpu::TextureDescriptor {
                label: None,
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: COLOUR,
                usage: USAGE,
                view_formats: &[],
                texture_binding_view_dimension: None,
            };
            self.device.create_texture_from_hal::<Dx12>(texture, &desc, wgpu::TextureUses::PRESENT, true)
        };
        Ok(Paper::new(texture, true))
    }

    /// Fills the sheet with a finished picture of the same size, with blue first.
    #[cfg(windows)]
    pub fn put(&self, picture: &[u8], onto: &Paper) {
        let (width, height) = onto.size();
        let lines = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None };
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        self.queue.write_texture(onto.texture.as_image_copy(), picture, lines, size);
        self.queue.submit([]);
    }

    /// Brings a picture into the memory of the computer.
    pub fn read(&self, paper: &Paper) -> Result<Picture> {
        let back = paper.back.get_or_init(|| self.way_back(&paper.texture));
        self.copy(&paper.texture, back, self.device.create_command_encoder(&Default::default()), paper)
    }

    /// A small copy of a picture, at least this wide if the picture is.
    pub fn read_small(&self, paper: &Paper, width: u32) -> Result<Picture> {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut smaller: Option<(wgpu::Texture, wgpu::TextureView)> = None;
        loop {
            let (texture, view) = smaller.as_ref().map_or((&paper.texture, &paper.view), |(sheet, view)| (sheet, view));
            if texture.width() / 2 < width || texture.height() < 2 {
                break;
            }
            let half = self.flat((texture.width() / 2, texture.height() / 2), COLOUR, USAGE);
            let onto = half.create_view(&Default::default());
            let sources = [wgpu::BindingResource::TextureView(view)];
            paint(self, &mut encoder, &onto, &[(self.halve(COLOUR), &sources)]);
            smaller = Some((half, onto));
        }
        let texture = smaller.as_ref().map_or(&paper.texture, |(sheet, _)| sheet);
        self.copy(texture, &self.way_back(texture), encoder, paper)
    }

    fn way_back(&self, texture: &wgpu::Texture) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(stride(texture.width())) * u64::from(texture.height()),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    }

    fn copy(
        &self,
        texture: &wgpu::Texture,
        back: &wgpu::Buffer,
        mut encoder: wgpu::CommandEncoder,
        paper: &Paper,
    ) -> Result<Picture> {
        let size = (texture.width(), texture.height());
        let stride = stride(size.0);
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: back,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None },
            },
            texture.size(),
        );
        paper.hand_over(&mut encoder);
        self.queue.submit([encoder.finish()]);
        let (tell, told) = std::sync::mpsc::channel();
        back.slice(..).map_async(wgpu::MapMode::Read, move |result| drop(tell.send(result)));
        self.finish()?;
        told.recv()??;
        let bytes = back.slice(..).get_mapped_range()?.to_vec();
        back.unmap();
        Ok(Picture { size, bytes, stride })
    }
}

/// The bytes of a line, with what the graphics card wants at its end.
fn stride(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}
