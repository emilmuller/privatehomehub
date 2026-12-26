//! The pictures of people and the logos of companies.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use gpui_kit::{App, BorrowAppContext, Global, RenderImage};
use image::{Frame, ImageError, RgbaImage, imageops::FilterType};
use uuid::Uuid;

/// The picture of a person, ready to be drawn at any size.
#[derive(Clone)]
pub struct Face {
    whole: Arc<RgbaImage>,
    /// Each half as wide as the one before it. A graphics card only looks at a few pixels of a picture that it makes
    /// much smaller, which leaves sharp and restless edges.
    sizes: Arc<[Arc<RenderImage>]>,
    /// Whether it is the logo of a company and not somebody's face.
    is_logo: bool,
}

/// How round everything about a person is, as a share of its width: a circle.
pub(crate) const CIRCLE: f32 = 0.5;
/// The same for the logo of a company. Most of them are made for the screen of a phone, which has such corners.
const LOGO: f32 = 0.24;

/// Smaller ones are not worth keeping, because no face is ever drawn that small.
const SMALLEST: u32 = 32;
/// Sharp at the top of a page about somebody.
const SMALL: u32 = 192;

impl Face {
    /// `picture` is square, as the hub makes them. This takes a few milliseconds, so not while something is drawn.
    pub fn new(picture: &[u8]) -> Result<Self, ImageError> {
        Ok(Self::of(image::load_from_memory(picture)?.into_rgba8()))
    }

    /// The same for one of many, such as a contact. It takes a seventh of the memory.
    pub fn small(picture: &[u8]) -> Result<Self, ImageError> {
        let whole = image::load_from_memory(picture)?.into_rgba8();
        let is_large = whole.width() > SMALL;
        Ok(Self::of(if is_large { image::imageops::thumbnail(&whole, SMALL, SMALL) } else { whole }))
    }

    /// The same for the logo of a company. It has corners, which tells it apart from a person at a glance.
    pub fn logo(picture: &[u8]) -> Result<Self, ImageError> {
        Ok(Self { is_logo: true, ..Self::small(picture)? })
    }

    fn of(whole: RgbaImage) -> Self {
        let mut sizes = vec![for_screen(whole.clone())];
        let mut smaller = whole.clone();
        while smaller.width() / 2 >= SMALLEST {
            let side = smaller.width() / 2;
            smaller = image::imageops::resize(&smaller, side, side, FilterType::Triangle);
            sizes.push(for_screen(smaller.clone()));
        }
        Self { whole: Arc::new(whole), sizes: sizes.into(), is_logo: false }
    }

    /// As a share of its width.
    pub(crate) fn round(&self) -> f32 {
        if self.is_logo { LOGO } else { CIRCLE }
    }

    /// The smallest picture that is still sharp when it covers `side` pixels of the screen.
    pub(crate) fn at(&self, side: f32) -> Arc<RenderImage> {
        let large_enough = |image: &&Arc<RenderImage>| image.size(0).width.0 as f32 >= side;
        self.sizes.iter().rev().find(large_enough).unwrap_or(&self.sizes[0]).clone()
    }

    /// For the icon of a window: round, exactly `side` pixels wide, and clear in the corners.
    pub(crate) fn icon(&self, side: u32) -> RgbaImage {
        let mut icon = image::imageops::resize(&*self.whole, side, side, FilterType::Lanczos3);
        let radius = side as f32 / 2.;
        for (x, y, pixel) in icon.enumerate_pixels_mut() {
            let from_middle = (x as f32 + 0.5 - radius).hypot(y as f32 + 0.5 - radius);
            // How much of the pixel is inside of the circle.
            pixel[3] = (f32::from(pixel[3]) * (radius - from_middle + 0.5).clamp(0., 1.)) as u8;
        }
        icon
    }
}

/// A picture that is not here, and that something on the screen has a place for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wanted {
    /// Of a person or a contact.
    Face(Uuid),
    /// Of a company that wrote an email.
    Logo(Uuid),
}

type Get = Rc<dyn Fn(Wanted, &mut App)>;

/// Everybody whose picture is known, and groups with a photo, by the id of their chat. When somebody chooses another one,
/// whatever shows it is drawn again by itself.
///
/// People are found by their id and never by their name, because somebody in another home may have the same name.
///
/// There can be thousands of contacts and companies, so their pictures come once somebody would see them.
#[derive(Default)]
pub struct Faces {
    all: HashMap<Uuid, Face>,
    get: Option<Get>,
    /// What was asked for, whether there was anything or not.
    asked: RefCell<HashSet<Wanted>>,
}

impl Global for Faces {}

impl Faces {
    /// Shows this person as `face` from now on, or with their initials when there is none.
    pub fn set(person: Uuid, face: Option<Face>, cx: &mut App) {
        let before = cx.update_global::<Self, _>(|faces, _| match face {
            Some(face) => faces.all.insert(person, face),
            None => faces.all.remove(&person),
        });
        cx.draw_changed();
        // The graphics card may still have it.
        for image in before.iter().flat_map(|face| face.sizes.iter()) {
            cx.drop_image(image.clone(), None);
        }
    }

    pub fn knows(person: Uuid, cx: &App) -> bool {
        cx.global::<Self>().all.contains_key(&person)
    }

    /// How round the picture of somebody is, as a share of its width, for whatever lies on it or around it.
    pub fn round(person: Uuid, cx: &App) -> f32 {
        cx.global::<Self>().all.get(&person).map_or(CIRCLE, Face::round)
    }

    /// Has `get` called once for each picture that somebody would see if it were here.
    pub fn get_with(get: impl Fn(Wanted, &mut App) + 'static, cx: &mut App) {
        Self::set_get(Some(Rc::new(get)), cx);
    }

    /// Nobody is there who could get one.
    pub fn get_no_more(cx: &mut App) {
        Self::set_get(None, cx);
    }

    fn set_get(get: Option<Get>, cx: &mut App) {
        cx.update_global::<Self, _>(|faces, _| {
            faces.get = get;
            faces.asked.take();
        });
        cx.draw_changed();
    }

    /// There may be pictures of these now, or others than before.
    pub fn ask_again(people: impl IntoIterator<Item = Uuid>, cx: &mut App) {
        cx.update_global::<Self, _>(|faces, _| {
            people.into_iter().for_each(|person| {
                faces.asked.get_mut().remove(&Wanted::Face(person));
            });
        });
        cx.draw_changed();
    }

    /// Somebody would see this one now.
    pub(crate) fn want(wanted: Wanted, cx: &mut App) {
        let faces = cx.global::<Self>();
        if let Some(get) = faces.get.clone().filter(|_| faces.asked.borrow_mut().insert(wanted)) {
            cx.defer(move |cx| get(wanted, cx));
        }
    }

    pub(crate) fn whole(&self, person: Uuid) -> Option<Arc<RgbaImage>> {
        Some(self.all.get(&person)?.whole.clone())
    }

    /// Everybody with a picture.
    pub fn people(cx: &App) -> Vec<Uuid> {
        cx.global::<Self>().all.keys().copied().collect()
    }
}

/// The picture of a person that is sharp at `side` pixels of the screen.
pub(crate) fn face(person: Uuid, side: f32, cx: &App) -> Option<Arc<RenderImage>> {
    Some(cx.global::<Faces>().all.get(&person)?.at(side))
}

/// All sizes of the picture of a person.
pub(crate) fn whole_face(person: Uuid, cx: &App) -> Option<Face> {
    cx.global::<Faces>().all.get(&person).cloned()
}

/// The graphics card wants blue first.
fn for_screen(mut pixels: RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{DynamicImage, ImageFormat, Rgba};

    use super::*;

    #[test]
    fn faces_are_sharp_and_icons_are_round() {
        let red = DynamicImage::from(RgbaImage::from_pixel(512, 512, Rgba([200, 20, 10, 255])));
        let mut png = Vec::new();
        red.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        let face = Face::new(&png).unwrap();
        let width = |side| face.at(side).size(0).width.0;
        assert_eq!([width(20.), width(33.), width(64.), width(110.), width(900.)], [32, 64, 64, 128, 512]);

        let icon = face.icon(48);
        assert_eq!(icon.dimensions(), (48, 48));
        assert_eq!((icon.get_pixel(0, 0)[3], *icon.get_pixel(24, 24)), (0, Rgba([200, 20, 10, 255])));
        assert!(icon.get_pixel(24, 0)[3] > 240);
    }
}
