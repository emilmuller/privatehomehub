//! The pictures that the map in a window is put together from. They are drawn while people look at something else for a
//! moment: a coarser one is there until the sharp one is ready.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gpui_kit::{Context, RenderImage};
use hub_map::{Frame, Lettering, Map, Palette, Picture, Room, Sight, Tile, World, draw, labels};
use hub_tasks::Instant;
use hub_ui::{ActiveStyle, for_screen};

use crate::camera::Look;

/// A window shows about ten at once. The others are for the way to another place, and make going back and forth quick.
const KEPT: usize = 72;
/// How long new names take to appear.
const APPEAR: Duration = Duration::from_millis(170);
/// How far something on the map may move until the names around it are written again.
const SHIFT: f32 = 12.;

/// One square of the map, as many pixels wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cell {
    pub tile: Tile,
    pub pixels: u32,
}

impl Cell {
    /// The zoom at which each of its pixels is one on the screen.
    fn level(self, scale: f32) -> f64 {
        f64::from(self.tile.z) + (f64::from(self.pixels) / 512. / f64::from(scale)).log2()
    }
}

/// How much there is of a picture while the map goes from one zoom to another, from 0 to 1. `level` is where the picture
/// is sharp, `zoom` is where the map is, and `goal` is where it goes.
///
/// A finer picture lies over the coarser ones and stays sharp when it shrinks. It fades once it's too small for that, or
/// right before the map is there, where the pictures that were drawn for it take over.
fn there(level: f64, zoom: f64, goal: f64) -> f32 {
    // Seen from far above, the streets of a single town would be a patch on the map.
    let small = 1. - (level - zoom - 0.9) / 0.7;
    let near = if level > goal + 0.01 { (zoom - goal) / 0.3 } else { 1. };
    small.min(near).clamp(0., 1.) as f32
}

pub struct Cells {
    is_dark: bool,
    kept: HashMap<Cell, Kept>,
    drawing: HashSet<Cell>,
    clock: u64,
    names: Option<Names>,
    /// Those that were there before, until the new ones have appeared.
    before: Option<Names>,
    is_naming: bool,
}

struct Kept {
    image: Arc<RenderImage>,
    used: u64,
    /// How detailed the map was that it was drawn from. With a better one, it is drawn again.
    source: u8,
}

/// All the names and icons in and around the window, as one picture.
#[derive(Clone)]
pub struct Names {
    pub image: Arc<RenderImage>,
    pub frame: Frame,
    pub sights: Arc<Vec<Sight>>,
    /// How much of the map there was. With more of it, they are written again.
    arrived: usize,
    /// What lay on the map, in this frame. No name is there.
    taken: Vec<Room>,
    since: Instant,
}

/// What names have to fit.
pub struct Naming<'a> {
    pub look: Look,
    pub size: (f32, f32),
    pub scale: f32,
    pub map: &'a Map,
    pub arrived: usize,
    pub letters: &'a Lettering,
    /// Where something lies on the map, in the window.
    pub taken: Vec<Room>,
}

pub fn palette(is_dark: bool) -> &'static Palette {
    if is_dark { &Palette::DARK } else { &Palette::LIGHT }
}

impl Cells {
    /// `changed` says that a picture is ready.
    pub fn new(is_dark: bool) -> Self {
        Self {
            is_dark,
            kept: HashMap::new(),
            drawing: HashSet::new(),
            clock: 0,
            names: None,
            before: None,
            is_naming: false,
        }
    }

    /// Starts afresh if the app went from light to dark or back.
    pub fn follow_light(&mut self, cx: &mut gpui_kit::App) {
        let is_dark = cx.style().dark;
        if self.is_dark != is_dark {
            self.let_go(cx);
            *self = Self::new(is_dark);
        }
    }

    pub fn let_go(&mut self, cx: &mut gpui_kit::App) {
        for (_, kept) in self.kept.drain() {
            cx.drop_image(kept.image, None);
        }
        for names in self.names.take().into_iter().chain(self.before.take()) {
            cx.drop_image(names.image, None);
        }
    }

    pub fn get(&mut self, cell: Cell) -> Option<Arc<RenderImage>> {
        self.clock += 1;
        let kept = self.kept.get_mut(&cell)?;
        kept.used = self.clock;
        Some(kept.image.clone())
    }

    /// Everything there is, from the coarsest to the finest.
    pub fn all(&self, scale: f32) -> Vec<(Cell, Arc<RenderImage>)> {
        let mut all: Vec<_> = self.kept.iter().map(|(cell, kept)| (*cell, kept.image.clone())).collect();
        all.sort_by(|(a, _), (b, _)| a.level(scale).total_cmp(&b.level(scale)));
        all
    }

    /// The same for a map on its way from one zoom to another, with how much there is of each, from 0 to 1.
    pub fn on_the_way(&self, zoom: f64, goal: f64, scale: f32) -> Vec<(f32, Vec<(Tile, Arc<RenderImage>)>)> {
        let mut groups: Vec<(f32, Vec<_>)> = Vec::new();
        for (cell, image) in self.all(scale) {
            let there = there(cell.level(scale), zoom, goal);
            match groups.last_mut() {
                _ if there == 0. => {}
                Some((same, tiles)) if *same == there => tiles.push((cell.tile, image)),
                _ => groups.push((there, vec![(cell.tile, image)])),
            }
        }
        groups
    }

    /// Draws it from the best map there is for it, unless that was done already.
    pub fn want<V: HasCells>(&mut self, cell: Cell, scale: f32, map: &Map, cx: &mut Context<V>) {
        let Some(source) = map.best(cell.tile) else { return };
        if self.kept.get(&cell).is_some_and(|kept| kept.source >= source.z) || !self.drawing.insert(cell) {
            return;
        }
        let (map, is_dark) = (map.clone(), self.is_dark);
        let drawn = cx.background_executor().spawn(async move {
            let shapes = map.shapes(source)?;
            Some(shown(draw(&shapes, source, cell.tile, cell.pixels, scale, palette(is_dark))))
        });
        cx.spawn(async move |this, cx| {
            let drawn = drawn.await;
            this.update(cx, |this, cx| {
                let cells = this.cells();
                // Somebody may have turned the light off in the meantime.
                if cells.is_dark != is_dark {
                    return;
                }
                cells.drawing.remove(&cell);
                if let Some(image) = drawn {
                    let kept = Kept { image, used: cells.clock, source: source.z };
                    if let Some(before) = cells.kept.insert(cell, kept) {
                        cx.drop_image(before.image, None);
                    }
                    if cells.kept.len() > KEPT {
                        let oldest = cells.kept.iter().min_by_key(|(_, kept)| kept.used).map(|(cell, _)| *cell);
                        if let Some(kept) = oldest.and_then(|cell| cells.kept.remove(&cell)) {
                            cx.drop_image(kept.image, None);
                        }
                    }
                    cx.notify();
                }
            })
        })
        .detach();
    }

    /// The names that whoever looks at the map can click on.
    pub fn names(&self) -> Option<&Names> {
        self.names.as_ref()
    }

    /// The names to draw and how much there is of each, from 0 to 1. New ones appear softly over those before them.
    pub fn shown_names(&mut self, cx: &mut gpui_kit::App) -> Vec<(Names, f32)> {
        let Some(names) = self.names.clone() else { return Vec::new() };
        let t = names.since.elapsed().as_secs_f32() / APPEAR.as_secs_f32();
        if t >= 1. || cx.reduce_motion() {
            if let Some(before) = self.before.take() {
                cx.drop_image(before.image, None);
            }
            return vec![(names, 1.)];
        }
        // Most names are the same and at the same place, where nothing should flicker.
        let is_same_size = |before: &Names| (before.frame.zoom - names.frame.zoom).abs() < 1e-6;
        let before = self.before.clone().map(|before| {
            let left = if is_same_size(&before) { 1. } else { 1. - t };
            (before, left)
        });
        before.into_iter().chain([(names, t)]).collect()
    }

    /// Whether new names are on their way to the eyes.
    pub fn is_appearing(&self) -> bool {
        self.before.is_some() || self.names.as_ref().is_some_and(|names| names.since.elapsed() < APPEAR)
    }

    /// Writes the names for this look, if those there are do not fit it.
    pub fn name<V: HasCells>(&mut self, naming: Naming, cx: &mut Context<V>) {
        let Naming { look, size, scale, map, arrived, letters, mut taken } = naming;
        // Around the window too, so that moving a little brings no names out of nowhere.
        let margin = (size.0 * 0.22).clamp(40., 260.);
        taken.iter_mut().flatten().for_each(|edge| *edge += margin);
        let fits = self.names.as_ref().is_some_and(|names| {
            let (x, y) = names.frame.place(look.center);
            let (x, y) = (x - names.frame.width / 2., y - names.frame.height / 2.);
            let is_near = |by: f32| by.abs() < margin * 0.7;
            let stays = |(before, now): (&Room, &Room)| {
                (0..4).all(|edge| (before[edge] - now[edge] - [x, y][edge % 2]).abs() < SHIFT)
            };
            names.arrived == arrived
                && (names.frame.zoom - look.zoom).abs() < 1e-6
                && names.frame.scale == scale
                && names.frame.width >= size.0 + margin
                && names.frame.height >= size.1 + margin
                && is_near(x)
                && is_near(y)
                && names.taken.len() == taken.len()
                && names.taken.iter().zip(&taken).all(stays)
        });
        if fits || self.is_naming {
            return;
        }
        self.is_naming = true;
        let frame = look.frame((size.0 + 2. * margin, size.1 + 2. * margin), scale);
        let (map, letters, is_dark) = (map.clone(), letters.clone(), self.is_dark);
        let written = cx.background_executor().spawn(async move {
            let labels = labels(&map, &frame, &letters, palette(is_dark), &taken)?;
            Some((shown(whole(labels.picture)), Arc::new(labels.sights), taken))
        });
        cx.spawn(async move |this, cx| {
            let written = written.await;
            this.update(cx, |this, cx| {
                let cells = this.cells();
                if cells.is_dark != is_dark {
                    return;
                }
                cells.is_naming = false;
                if let Some((image, sights, taken)) = written {
                    let names = Names { image, frame, sights, arrived, taken, since: Instant::now() };
                    let before = std::mem::replace(&mut cells.before, cells.names.replace(names));
                    if let Some(before) = before {
                        cx.drop_image(before.image, None);
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }
}

/// A view with a map in it.
pub trait HasCells: Sized + 'static {
    fn cells(&mut self) -> &mut Cells;
}

/// Where a square of the map is, as its corner and its width.
pub fn place(frame: &Frame, tile: Tile) -> ((f32, f32), (f32, f32)) {
    let (corner, wide) = tile.on_map();
    (frame.place(corner), frame.place(World { x: corner.x + wide, y: corner.y + wide }))
}

/// Takes the opacity out of the colours again, because the graphics card puts it in by itself.
fn whole(mut picture: Picture) -> Picture {
    for pixel in picture.pixels.as_chunks_mut::<4>().0 {
        let opacity = u32::from(pixel[3]);
        if opacity > 0 && opacity < 255 {
            for channel in &mut pixel[..3] {
                *channel = (u32::from(*channel) * 255 / opacity).min(255) as u8;
            }
        }
    }
    picture
}

fn shown(picture: Picture) -> Arc<RenderImage> {
    let pixels = image::RgbaImage::from_raw(picture.width, picture.height, picture.pixels);
    for_screen(pixels.expect("four bytes for each pixel"))
}

#[cfg(test)]
mod tests {
    use super::there;

    #[test]
    fn a_map_stays_sharp_while_it_zooms_out() {
        // The streets that were in view are drawn over what was made for the whole town, until they are too small.
        assert_eq!(there(16., 16., 11.), 1.);
        assert_eq!(there(16., 15.2, 11.), 1.);
        assert_eq!(there(16., 14.2, 11.), 0.);
        assert_eq!(there(11., 16., 11.), 1.);
    }

    #[test]
    fn it_goes_softly_to_the_pictures_for_the_new_zoom() {
        assert_eq!(there(14., 13.5, 13.), 1.);
        let half = there(14., 13.15, 13.);
        assert!(half > 0.4 && half < 0.6, "{half}");
        assert_eq!(there(14., 13., 13.), 0.);
    }

    #[test]
    fn what_is_closer_comes_when_the_map_is_near() {
        assert_eq!(there(16., 11., 16.), 0.);
        assert_eq!(there(16., 15.5, 16.), 1.);
    }
}
