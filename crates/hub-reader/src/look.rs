//! What a file looks like, for somebody who does not want to open it in another program: a photo, or the pages of a PDF.

use hub_media::{jpeg, on_white, open};
use image::{DynamicImage, GenericImageView};

use crate::{Kind, pdf::Document};

/// Of a longer document, only the size of these pages is told.
const MOST_PAGES: usize = 500;

pub struct Look(What);

enum What {
    Photo(DynamicImage),
    Pages(Document),
}

impl Look {
    /// Files come from anywhere, so call this and the rest where a crash does no harm.
    pub fn open(name: &str, mime: &str, bytes: &[u8]) -> Option<Self> {
        let what = match Kind::of(name, mime)? {
            Kind::Pdf => What::Pages(Document::open(bytes)?),
            Kind::Picture => What::Photo(on_white(open(bytes).ok()?)),
            _ => return None,
        };
        Some(Self(what))
    }

    /// The width and height of each page. What counts is how they relate, because a drawing on paper has no pixels.
    pub fn pages(&self) -> Vec<(u32, u32)> {
        match &self.0 {
            What::Photo(photo) => vec![photo.dimensions()],
            What::Pages(document) => {
                let mut pages = document.pages();
                let sizes = std::iter::from_fn(|| {
                    let (width, height) = pages.next_page()?.size();
                    Some((width.round().max(1.) as u32, height.round().max(1.) as u32))
                });
                sizes.take(MOST_PAGES).collect()
            }
        }
    }

    /// One page, with as many pixels as that along its longer side. Photos do not get larger than they are.
    pub fn page(&self, page: usize, side: u32) -> Option<DynamicImage> {
        match &self.0 {
            What::Photo(photo) if page == 0 => Some(match photo.width().max(photo.height()) > side {
                true => photo.thumbnail(side, side),
                false => photo.clone(),
            }),
            What::Photo(_) => None,
            What::Pages(document) => {
                let mut pages = document.pages();
                pages.go_to(page);
                pages.next_page()?.picture_as_long_as(side.into())
            }
        }
    }

    /// The same as a JPEG.
    pub fn draw(&self, page: usize, side: u32) -> Option<Vec<u8>> {
        let picture = self.page(page, side)?;
        jpeg(&picture.to_rgb8().into(), 84).ok()
    }
}
