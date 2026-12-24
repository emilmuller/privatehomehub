//! PDFs know where each letter goes on the paper, not which words and lines they are. This puts them together again.

use hayro::hayro_interpret::{
    BlendMode, ClipPath, Device, DrawMode, DrawProps, Image, ImageDrawProps, SoftMask,
    font::{Glyph, GlyphRun},
    hayro_cmap::BfString,
    kurbo::{BezPath, Point, Rect, Shape},
};

use super::Page;

/// A page with fewer letters than this that shows a picture is a scan with a stamp or a number on it.
const FEW: usize = 40;

impl Page<'_, '_> {
    /// The words of the page, or nothing if they are only in a picture or if nobody can tell which letters they are.
    pub fn text(&self) -> Option<String> {
        let mut found = Letters::on(self.area());
        self.show(&mut found);
        let known = found.known();
        let is_scan = found.is_bare() && found.has_picture;
        // Some programs leave out which letters their shapes are.
        let is_secret = found.unknown > known;
        (!is_scan && !is_secret).then(|| text(&lines(found.letters)))
    }
}

/// One letter, or several that are drawn as one.
#[derive(Clone, Debug)]
pub struct Letter {
    pub text: String,
    /// Where it starts on the line it stands on, and where it ends if it can be seen.
    pub start: Point,
    end: Option<f64>,
    pub size: f64,
    /// Which way it is written: by quarters, clockwise from left to right. Words at the axis of a chart often go up.
    turn: u8,
}

impl Letter {
    /// The page turned, so that this is written from left to right.
    fn upright(self) -> Self {
        let Point { x, y } = self.start;
        let start = match self.turn {
            1 => Point::new(y, -x),
            2 => Point::new(-x, -y),
            3 => Point::new(-y, x),
            _ => self.start,
        };
        Self { start, ..self }
    }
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

/// All letters on a page.
#[derive(Default)]
pub struct Letters {
    area: Rect,
    pub letters: Vec<Letter>,
    unknown: usize,
    has_picture: bool,
}

impl Letters {
    pub fn on(area: Rect) -> Self {
        Self { area, ..Self::default() }
    }

    pub fn is_bare(&self) -> bool {
        self.known() < FEW
    }

    fn known(&self) -> usize {
        self.letters.iter().filter(|letter| !letter.text.trim().is_empty()).count()
    }

    pub fn add(&mut self, run: &GlyphRun<'_, '_>, props: &DrawProps<'_>) {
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
                    (shape.width() > 0.).then(|| shape.x1 + shape.x0.max(0.))
                }
                Glyph::Type3(shape) => shape.advance_width().map(f64::from),
            };
            // Shapes are drawn on a square of 1000.
            let size = (place * Point::new(0., 1000.) - start).hypot();
            let ahead = place * Point::new(1000., 0.) - start;
            let turn = match (ahead.x.abs() >= ahead.y.abs(), ahead.x > 0., ahead.y > 0.) {
                (true, true, _) => 0,
                (false, _, true) => 1,
                (true, false, _) => 2,
                (false, _, false) => 3,
            };
            let mut letter = Letter { text, start, end: None, size, turn };
            if let Some(end) = end {
                letter.end = Some(Letter { start: place * Point::new(end, 0.), ..letter.clone() }.upright().start.x);
            }
            self.letters.push(letter);
        }
    }
}

impl<'a> Device<'a> for Letters {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        self.add(run, &props);
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.has_picture = true;
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// Letters that stand next to each other.
#[derive(Debug)]
pub struct Line {
    /// Where it is on the page, from the top of its letters to their feet.
    pub area: Rect,
    /// Of the largest letter.
    pub size: f64,
    pub text: String,
}

/// Puts letters next to each other on lines, from the top down. Those that are written another way come after the rest.
pub fn lines(letters: Vec<Letter>) -> Vec<Line> {
    each_way(letters, |letters| rows(letters).iter().filter_map(|(y, row)| line(*y, row)).collect())
}

/// The same, but what stands in different columns is on different lines.
pub fn lines_in_columns(letters: Vec<Letter>) -> Vec<Line> {
    each_way(letters, |letters| {
        let mut lines = Vec::new();
        for (y, row) in rows(letters) {
            let mut row = row.as_slice();
            while !row.is_empty() {
                let is_gap = |at: &usize| {
                    let before = row[..*at].iter().rfind(|letter| !letter.text.trim().is_empty());
                    let end = before.map(|before| before.end.unwrap_or(before.start.x + before.size / 2.));
                    let letter = &row[*at];
                    !letter.text.trim().is_empty() && end.is_some_and(|end| letter.start.x - end > COLUMN * letter.size)
                };
                let (column, rest) = row.split_at((1..row.len()).find(is_gap).unwrap_or(row.len()));
                lines.extend(line(y, column));
                row = rest;
            }
        }
        lines
    })
}

fn each_way(letters: Vec<Letter>, lines: impl Fn(Vec<Letter>) -> Vec<Line>) -> Vec<Line> {
    let mut ways: [Vec<Letter>; 4] = Default::default();
    for letter in letters {
        ways[usize::from(letter.turn)].push(letter.upright());
    }
    let mut all = Vec::new();
    for (turn, letters) in ways.into_iter().enumerate() {
        all.extend(lines(letters).into_iter().map(|line| {
            let Rect { x0, y0, x1, y1 } = line.area;
            let area = match turn {
                1 => Rect::new(-y1, x0, -y0, x1),
                2 => Rect::new(-x1, -y1, -x0, -y0),
                3 => Rect::new(y0, -x1, y1, -x0),
                _ => line.area,
            };
            Line { area, ..line }
        }));
    }
    all
}

fn rows(mut letters: Vec<Letter>) -> Vec<(f64, Vec<Letter>)> {
    // What stands on one line rarely differs by more than a hair, except for small raised letters.
    const LEVEL: f64 = 0.35;
    letters.sort_by(|a, b| a.start.y.total_cmp(&b.start.y));
    let mut rows: Vec<(f64, Vec<Letter>)> = Vec::new();
    for letter in letters {
        match rows.last_mut() {
            Some((y, row)) if letter.start.y - *y < LEVEL * letter.size.max(row[0].size) => row.push(letter),
            _ => rows.push((letter.start.y, vec![letter])),
        }
    }
    for (_, row) in &mut rows {
        row.sort_by(|a, b| a.start.x.total_cmp(&b.start.x));
    }
    rows
}

/// Nothing if there are only spaces.
fn line(y: f64, letters: &[Letter]) -> Option<Line> {
    let seen = || letters.iter().filter(|letter| !letter.text.trim().is_empty());
    let from = seen().next()?.start.x;
    let to = seen().map(|letter| letter.end.unwrap_or(letter.start.x)).fold(from + 1., f64::max);
    let size = letters.iter().map(|letter| letter.size).fold(0., f64::max);
    // Capital letters are not as high as the square they are drawn on.
    Some(Line { area: Rect::new(from, y - 0.75 * size, to, y), size, text: words(letters).trim().to_owned() })
}

/// The letters as people read them.
pub fn text(lines: &[Line]) -> String {
    let mut text = String::new();
    let mut before: Option<&Line> = None;
    for line in lines {
        // A gap in the paper is a new paragraph.
        if before.is_some_and(|before| (line.area.y1 - before.area.y1).abs() > 1.9 * before.size) {
            text.push('\n');
        }
        before = Some(line);
        text += &line.text;
        text.push('\n');
    }
    text
}

/// Of the size of the letters: what is wider than letters in a word ever stand apart, and than words do.
const SPACE: f64 = 0.17;
const COLUMN: f64 = 1.2;

/// The words of a line. Programs may leave spaces out and just move on.
fn words(line: &[Letter]) -> String {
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
            turn: 0,
        };
        text.chars().enumerate().map(place).collect()
    }

    #[test]
    fn words_that_go_up_are_read() {
        // As at the axis of a chart, from below to above.
        let up = letters("kWh a year", 0., 30.).into_iter().map(|letter| Letter {
            start: Point::new(letter.start.y, 200. - letter.start.x),
            end: letter.end.map(|end| end - 200.),
            turn: 3,
            ..letter
        });
        let mut all: Vec<Letter> = up.collect();
        all.extend(letters("Jan", 40., 210.));
        let lines = lines(all);
        assert_eq!(text(&lines), "Jan\nkWh a year\n");
        assert_eq!(lines[1].area.y1, 200.);
        assert!(lines[1].area.y0 < 160. && lines[1].area.x1 == 30.);
    }

    #[test]
    fn letters_become_lines() {
        let mut all = letters("9 kr", 200., 20.2);
        all.extend(letters("Sum", 10., 20.));
        all.extend(letters("Hei", 10., 8.));
        all.extend(letters("du", 27.5, 8.));
        all.extend(letters("Takk", 10., 60.));
        assert_eq!(text(&lines(all)), "Hei du\nSum  9 kr\n\nTakk\n");
    }
}
