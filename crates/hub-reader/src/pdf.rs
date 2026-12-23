//! PDFs know where each letter goes on the paper, not which words and lines they are. This puts them together again.

use hayro::{
    PixmapSettings, RenderCache, RenderSettings,
    hayro_interpret::{
        BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache,
        InterpreterSettings, SoftMask, TransformExt,
        font::{Glyph, GlyphRun},
        hayro_cmap::BfString,
        interpret_page,
        kurbo::{BezPath, Point, Rect, Shape},
    },
    hayro_syntax::{Pdf, page},
    vello_cpu::color::palette::css::WHITE,
};
use image::{DynamicImage, RgbaImage};

/// Enough for the small print on A4.
const LONGEST_SIDE: f32 = 1800.;
/// A page with fewer letters than this that shows a picture is a scan with a stamp or a number on it.
const FEW: usize = 40;

pub struct Document(Pdf);

impl Document {
    pub fn open(bytes: &[u8]) -> Option<Self> {
        Pdf::new(bytes.to_vec()).ok().map(Self)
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

impl Page<'_, '_> {
    /// The words of the page, or nothing if they are only in a picture or if nobody can tell which letters they are.
    pub fn text(&self) -> Option<String> {
        let (width, height) = self.page.render_dimensions();
        let area = Rect::new(0., 0., width.into(), height.into());
        let place = self.page.initial_transform(true).to_kurbo();
        let mut context = Context::new(place, area, self.letters, self.page.xref(), InterpreterSettings::default());
        let mut found = Letters { area, ..Letters::default() };
        interpret_page(self.page, &mut context, &mut found);
        let known = found.letters.iter().filter(|letter| !letter.text.trim().is_empty()).count();
        let is_scan = known < FEW && found.has_picture;
        // Some programs leave out which letters their shapes are.
        let is_secret = found.unknown > known;
        (!is_scan && !is_secret).then(|| lines(found.letters))
    }

    pub fn picture(&self) -> Option<DynamicImage> {
        let (width, height) = self.page.render_dimensions();
        let scale = LONGEST_SIDE / width.max(height).max(1.);
        let size = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
        let drawn =
            hayro::render(self.page, self.drawn, &InterpreterSettings::default(), &RenderSettings::default(), &size);
        let (width, height) = (u32::from(drawn.width()), u32::from(drawn.height()));
        // The paper is white, so no part of it is transparent.
        RgbaImage::from_raw(width, height, drawn.data_as_u8_slice().to_vec()).map(Into::into)
    }
}

/// One letter, or several that are drawn as one.
#[derive(Debug)]
struct Letter {
    text: String,
    /// Where it starts on the line it stands on, and where it ends if it can be seen.
    start: Point,
    end: Option<f64>,
    size: f64,
}

/// Some fonts draw two or three letters as one, and nobody types those.
fn apart(letter: char) -> String {
    match letter {
        'ﬀ' => "ff".into(),
        'ﬁ' => "fi".into(),
        'ﬂ' => "fl".into(),
        'ﬃ' => "ffi".into(),
        'ﬄ' => "ffl".into(),
        letter => letter.into(),
    }
}

#[derive(Default)]
struct Letters {
    area: Rect,
    letters: Vec<Letter>,
    unknown: usize,
    has_picture: bool,
}

impl<'a> Device<'a> for Letters {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let place = props.transform * glyph.transform();
            let start = place * Point::ZERO;
            if !self.area.contains(start) {
                continue;
            }
            let text = match glyph.as_unicode() {
                Some(BfString::Char(letter)) => apart(letter),
                Some(BfString::String(letters)) => letters,
                None => {
                    self.unknown += 1;
                    continue;
                }
            };
            let end = match &**glyph {
                Glyph::Outline(shape) => {
                    // How wide it is meant to be is not told, but letters mostly have as much air on both sides.
                    let shape = shape.outline().bounding_box();
                    (shape.width() > 0.).then(|| (place * Point::new(shape.x1 + shape.x0.max(0.), 0.)).x)
                }
                Glyph::Type3(shape) => shape.advance_width().map(|width| (place * Point::new(width.into(), 0.)).x),
            };
            // Shapes are drawn on a square of 1000.
            let size = (place * Point::new(0., 1000.) - start).hypot();
            self.letters.push(Letter { text, start, end, size });
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.has_picture = true;
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// Puts letters next to each other on lines, from the top down.
fn lines(mut letters: Vec<Letter>) -> String {
    // What stands on one line rarely differs by more than a hair, except for small raised letters.
    const LEVEL: f64 = 0.35;
    letters.sort_by(|a, b| a.start.y.total_cmp(&b.start.y));
    let mut lines: Vec<(f64, Vec<Letter>)> = Vec::new();
    for letter in letters {
        match lines.last_mut() {
            Some((y, line)) if letter.start.y - *y < LEVEL * letter.size.max(line[0].size) => line.push(letter),
            _ => lines.push((letter.start.y, vec![letter])),
        }
    }
    let mut text = String::new();
    let mut before: Option<(f64, f64)> = None;
    for (y, mut line) in lines {
        line.sort_by(|a, b| a.start.x.total_cmp(&b.start.x));
        let size = line.iter().map(|letter| letter.size).fold(0., f64::max);
        let words = words(&line);
        if words.trim().is_empty() {
            continue;
        }
        // A gap in the paper is a new paragraph.
        if before.is_some_and(|(above, size)| y - above > 1.9 * size) {
            text.push('\n');
        }
        before = Some((y, size));
        text += words.trim();
        text.push('\n');
    }
    text
}

/// The words of a line. Programs may leave spaces out and just move on.
fn words(line: &[Letter]) -> String {
    /// Of the size of the letters: what is wider than letters in a word ever stand apart, and than words do.
    const SPACE: f64 = 0.17;
    const COLUMN: f64 = 1.2;
    let mut text = String::new();
    let mut end: Option<f64> = None;
    for letter in line {
        let is_space = letter.text.trim().is_empty();
        if let Some(end) = end
            && !is_space
        {
            let gap = (letter.start.x - end) / letter.size.max(0.1);
            if gap > COLUMN {
                text.truncate(text.trim_end().len());
                text += "  ";
            } else if gap > SPACE && !text.ends_with(char::is_whitespace) {
                text.push(' ');
            }
        }
        if !is_space {
            text += &letter.text;
            end = letter.end.or(Some(letter.start.x + letter.size / 2.));
        } else if !text.ends_with(char::is_whitespace) {
            text.push(' ');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letters(text: &str, x: f64, y: f64) -> Vec<Letter> {
        let place = |(at, letter): (usize, char)| Letter {
            text: letter.into(),
            start: Point::new(x + at as f64 * 5., y),
            end: Some(x + at as f64 * 5. + 4.5),
            size: 10.,
        };
        text.chars().enumerate().map(place).collect()
    }

    #[test]
    fn letters_become_lines() {
        let mut all = letters("9 kr", 200., 20.2);
        all.extend(letters("Sum", 10., 20.));
        all.extend(letters("Hei", 10., 8.));
        all.extend(letters("du", 27.5, 8.));
        all.extend(letters("Takk", 10., 60.));
        assert_eq!(lines(all), "Hei du\nSum  9 kr\n\nTakk\n");
    }
}
