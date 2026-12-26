//! Where a scene is drawn, in the background: with the graphics card straight into the window if it can, and otherwise
//! as a picture that the app brings there.

use std::time::Duration;

use anyhow::Result;
use gpui_kit::Window;
use hub_gpu::{Gpu, Paper, Picture, Scene};
use web_time::Instant;

use crate::moving::NewSheets;
#[cfg(windows)]
use gpui_renderer_d3d11::fast::shared_textures::Sheets;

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
    /// Whether to draw straight into the window.
    pub is_direct: bool,
    /// Whether to bring a small copy, for whatever shows the scene out of focus.
    pub still: bool,
}

pub(super) struct Drawn {
    pub picture: Done,
    /// If the sheet is one of these, which the window does not have yet.
    pub sheets: Option<NewSheets>,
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
        let mut sheets = None;
        let papers = match self.papers.take().filter(|papers| papers.size() == size) {
            Some(papers) => papers,
            None if order.is_direct => match Papers::in_window(self.scene.gpu(), size) {
                Ok((papers, new)) => {
                    sheets = Some(new);
                    papers
                }
                Err(error) => {
                    let picture = Done::NotThere(error);
                    return Ok(Drawn { picture, sheets, still: None, took: Duration::ZERO });
                }
            },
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
        Ok(Drawn { picture, sheets, still, took })
    }
}

/// The sheets that take turns.
struct Papers {
    papers: Vec<Paper>,
    #[cfg(windows)]
    sheets: Option<Sheets>,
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

    /// Sheets that a window shows, once it has them as well.
    #[cfg(windows)]
    fn in_window(gpu: &Gpu, size: (u32, u32)) -> Result<(Self, NewSheets)> {
        /// One is shown, one may still be in a frame that the graphics card works on, and one is drawn.
        const SHEETS: usize = 3;
        let new = NewSheets::new(crate::moving::in_pixels(size), SHEETS)?;
        let papers = new.handles()?.iter().map(|handle| gpu.shared(size, handle)).collect::<Result<_>>()?;
        gpu.finish()?;
        Ok((Self { papers, sheets: Some(new.sheets()), last: 0 }, new))
    }

    /// Gpui draws with wgpu on the other systems, but does not let anybody else have its graphics card.
    #[cfg(not(windows))]
    fn in_window(_: &Gpu, _: (u32, u32)) -> Result<(Self, NewSheets)> {
        anyhow::bail!("only on Windows")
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
