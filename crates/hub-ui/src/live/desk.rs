//! Where a scene is drawn, in the background: with the graphics card straight into the window if it can, and otherwise
//! as a picture that the app brings there.

use std::time::{Duration, Instant};

use anyhow::Result;
use gpui_kit::Window;
use hub_gpu::{Gpu, Paper, Picture, Scene};

/// The name of the graphics card that draws the windows, so that the same one draws the scene.
#[cfg(windows)]
pub(super) fn card(_: &Window) -> Option<String> {
    gpui_renderer_d3d11::fast::shared_textures::card_name()
        .inspect_err(|error| tracing::warn!("The graphics card has no name: {error:#}"))
        .ok()
}

#[cfg(not(windows))]
pub(super) fn card(window: &Window) -> Option<String> {
    window.gpu_specs().map(|card| card.device_name)
}

/// What is needed for one picture.
pub(super) struct Order<Shot> {
    pub shot: Shot,
    /// New sheets to draw on, from the window.
    pub easel: Option<Easel>,
    /// Whether to bring a small copy, for whatever shows the scene out of focus.
    pub still: bool,
}

pub(super) struct Drawn {
    pub picture: Done,
    pub still: Option<Picture>,
    pub took: Duration,
}

pub(super) enum Done {
    /// It is on this sheet of the window.
    Sheet(usize),
    Picture(Picture),
    /// The graphics card cannot draw into the window, so it has to do without.
    NotThere(anyhow::Error),
}

/// Whatever shows the scene out of focus needs no more than this.
const SMALL: u32 = 320;

pub(super) struct Desk<S> {
    scene: S,
    papers: Option<Papers>,
}

impl<S: Scene> Desk<S> {
    pub fn new(scene: S) -> Self {
        Self { scene, papers: None }
    }

    pub fn gpu(&self) -> &Gpu {
        self.scene.gpu()
    }

    pub fn draw(&mut self, order: Order<S::Shot>) -> Result<Drawn> {
        let size = S::size(&order.shot);
        if let Some(easel) = order.easel {
            match easel.open(self.scene.gpu()) {
                Ok(papers) => self.papers = Some(papers),
                Err(error) => {
                    self.papers = None;
                    return Ok(Drawn { picture: Done::NotThere(error), still: None, took: Duration::ZERO });
                }
            }
        }
        let papers = match self.papers.take().filter(|papers| papers.size() == size) {
            Some(papers) => papers,
            None => Papers::own(self.scene.gpu(), size),
        };
        let papers = self.papers.insert(papers);
        let (sheet, paper) = papers.turn()?;
        let began = Instant::now();
        self.scene.draw(&order.shot, paper);
        let gpu = self.scene.gpu();
        let picture = match sheet {
            Some(sheet) => {
                gpu.finish()?;
                Done::Sheet(sheet)
            }
            None => Done::Picture(gpu.read(paper)?),
        };
        let took = began.elapsed();
        let still = order.still.then(|| gpu.read_small(paper, SMALL)).transpose()?;
        Ok(Drawn { picture, still, took })
    }
}

/// The sheets that take turns.
struct Papers {
    papers: Vec<Paper>,
    #[cfg(windows)]
    sheets: Option<gpui_renderer_d3d11::fast::shared_textures::Sheets>,
    #[cfg(windows)]
    last: usize,
}

impl Papers {
    /// One that nobody else sees.
    fn own(gpu: &Gpu, size: (u32, u32)) -> Self {
        Self {
            papers: vec![gpu.paper(size)],
            #[cfg(windows)]
            sheets: None,
            #[cfg(windows)]
            last: 0,
        }
    }

    fn size(&self) -> (u32, u32) {
        self.papers[0].size()
    }

    /// The next one, as soon as no frame shows it any more, and its number if it belongs to a window.
    fn turn(&mut self) -> Result<(Option<usize>, &Paper)> {
        #[cfg(windows)]
        if let Some(sheets) = &self.sheets {
            self.last = (self.last + 1) % self.papers.len();
            sheets.wait(self.last)?;
            return Ok((Some(self.last), &self.papers[self.last]));
        }
        Ok((None, &self.papers[0]))
    }
}

/// The sheets of a window, on their way to whoever draws on them.
pub(super) struct Easel {
    #[cfg(windows)]
    size: (u32, u32),
    #[cfg(windows)]
    handles: Vec<std::os::windows::io::OwnedHandle>,
    #[cfg(windows)]
    sheets: gpui_renderer_d3d11::fast::shared_textures::Sheets,
}

#[cfg(windows)]
impl Easel {
    /// One is shown, one may still be in a frame that the graphics card works on, and one is drawn.
    const SHEETS: usize = 3;

    pub fn new(size: (u32, u32)) -> Result<(crate::MovingPicture, Self)> {
        let pixels = crate::moving::in_pixels(size);
        let texture = gpui_renderer_d3d11::fast::shared_textures::SharedTexture::new(pixels, Self::SHEETS)?;
        let easel = Self { size, handles: texture.handles()?, sheets: texture.sheets() };
        Ok((crate::MovingPicture::shared(texture, size), easel))
    }

    fn open(self, gpu: &Gpu) -> Result<Papers> {
        let papers = self.handles.iter().map(|handle| gpu.shared(self.size, handle)).collect::<Result<_>>()?;
        gpu.finish()?;
        Ok(Papers { papers, sheets: Some(self.sheets), last: 0 })
    }
}

#[cfg(not(windows))]
impl Easel {
    /// Gpui draws with wgpu on the other systems, but does not let anybody else have its graphics card.
    pub fn new(_: (u32, u32)) -> Result<(crate::MovingPicture, Self)> {
        anyhow::bail!("only on Windows")
    }

    fn open(self, _: &Gpu) -> Result<Papers> {
        anyhow::bail!("only on Windows")
    }
}
