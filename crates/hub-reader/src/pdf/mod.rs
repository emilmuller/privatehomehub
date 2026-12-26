//! PDFs: their words, the pictures and drawings on their pages, and the files that are attached to them.

mod figures;
mod files;
mod letters;
mod marks;

pub use figures::is_caption;
pub use marks::Headings;

use hayro::{
    RenderCache, RenderSettings,
    hayro_interpret::{
        Context, Device, InterpreterCache, InterpreterSettings, TransformExt, interpret_page,
        kurbo::{Affine, Rect},
    },
    hayro_syntax::{Pdf, page},
    vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit, color::palette::css::WHITE},
};
use image::{DynamicImage, RgbaImage};

use crate::enclosed::{Found, Take};

/// Enough for the small print on A4.
const LONGEST_SIDE: f64 = 1800.;

pub struct Document(Pdf);

impl Document {
    pub fn open(bytes: &[u8]) -> Option<Self> {
        Pdf::new(bytes.to_vec()).ok().map(Self)
    }

    /// Its own list of what is where.
    pub fn headings(&self) -> Headings {
        marks::headings(&self.0)
    }

    /// What whoever made it wrote about it.
    pub fn facts(&self) -> Vec<(&'static str, String)> {
        let about = self.0.metadata();
        let text = |text: &Option<Box<[u8]>>| {
            text.as_ref().map(|text| marks::plain(text).trim().to_owned()).filter(|text| !text.is_empty())
        };
        let all = [
            ("Title", text(&about.title)),
            ("Subject", text(&about.subject)),
            ("Keywords", text(&about.keywords)),
            ("Written by", text(&about.author)),
            ("Created", about.creation_date.map(|day| format!("{}-{:02}-{:02}", day.year, day.month, day.day))),
            ("Made with", text(&about.creator).or_else(|| text(&about.producer))),
            ("Pages", Some(self.0.pages().len().to_string())),
        ];
        all.into_iter().filter_map(|(name, value)| Some((name, value?))).collect()
    }

    pub fn pages(&self) -> Pages<'_> {
        Pages { pdf: &self.0, next: 0, letters: InterpreterCache::new(), drawn: RenderCache::new() }
    }
}

pub struct Pages<'a> {
    pdf: &'a Pdf,
    next: usize,
    letters: InterpreterCache<'a>,
    drawn: RenderCache<'a>,
}

impl<'a> Pages<'a> {
    /// Goes on with another page than the next one.
    pub fn go_to(&mut self, index: usize) {
        self.next = index;
    }

    pub fn next_page(&mut self) -> Option<Page<'a, '_>> {
        let page = self.pdf.pages().get(self.next)?;
        self.next += 1;
        Some(Page { page, letters: &self.letters, drawn: &self.drawn })
    }
}

pub struct Page<'a, 'b> {
    page: &'a page::Page<'a>,
    letters: &'b InterpreterCache<'a>,
    drawn: &'b RenderCache<'a>,
}

impl<'a> Page<'a, '_> {
    /// The page from its upper left corner. The unit is a 72nd of an inch.
    fn area(&self) -> Rect {
        let (width, height) = self.page.render_dimensions();
        Rect::new(0., 0., width.into(), height.into())
    }

    pub fn heading(&self, headings: &Headings) -> Option<String> {
        headings.get(&self.page.raw().obj_id()?).cloned()
    }

    /// Lets `device` see everything that is drawn on the page.
    fn show(&self, device: &mut impl Device<'a>) {
        let place = self.page.initial_transform(true).to_kurbo();
        let settings = InterpreterSettings::default();
        let mut context = Context::new(place, self.area(), self.letters, self.page.xref(), settings);
        interpret_page(self.page, &mut context, device);
    }

    pub fn picture(&self) -> Option<DynamicImage> {
        self.picture_as_long_as(LONGEST_SIDE)
    }

    /// The whole page, with so many pixels along its longer side.
    pub fn picture_as_long_as(&self, side: f64) -> Option<DynamicImage> {
        let area = self.area();
        self.picture_of(area, side / area.width().max(area.height()).max(1.))
    }

    /// How large it is on paper, in 72nds of an inch.
    pub fn size(&self) -> (f64, f64) {
        (self.area().width(), self.area().height())
    }

    /// What a part of the page looks like, with so many pixels for a 72nd of an inch.
    fn picture_of(&self, part: Rect, scale: f64) -> Option<DynamicImage> {
        let pixels = |length: f64| (length * scale).round().clamp(1., 8000.) as u16;
        let (width, height) = (pixels(part.width()), pixels(part.height()));
        let place = Affine::scale(scale)
            * Affine::translate((-part.x0, -part.y0))
            * self.page.initial_transform(true).to_kurbo();
        let mut context = RenderContext::new(width, height);
        let (interpret, render) = (InterpreterSettings::default(), RenderSettings::default());
        hayro::render_into(self.page, self.drawn, &interpret, &render, &mut context, place);
        context.flush();
        let mut drawn = Pixmap::new(width, height);
        let paper = RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() };
        context.render_with(&mut drawn, &mut Resources::default(), paper);
        // The paper is white, so no part of it is transparent.
        RgbaImage::from_raw(width.into(), height.into(), drawn.data_as_u8_slice().to_vec()).map(Into::into)
    }
}

/// Takes the pictures, drawings and attached files out.
pub fn take(bytes: &[u8], taker: &mut impl Take) -> Option<()> {
    let document = Document::open(bytes)?;
    let marks = marks::Marks::of(&document.0);
    let mut known = figures::Known::new();
    let mut pages = document.pages();
    let mut number = 0;
    while let Some(page) = pages.next_page() {
        number += 1;
        page.take_figures(number, &marks, &mut known, taker);
        if taker.is_full() {
            return Some(());
        }
    }
    for file in files::attached(&document.0) {
        let (_, mime) = hub_media::kind("", &file.name);
        let found = Found { name: Some(file.name), mime, page: file.page, about: file.about, ..Found::default() };
        taker.take(file.content, found);
    }
    Some(())
}
