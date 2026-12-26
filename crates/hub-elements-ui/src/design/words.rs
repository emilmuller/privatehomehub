//! Lines of words in a design.

use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Font, FontFeatureTag, FontFeatures, FontStyle, FontWeight, InteractiveText, Pixels, SharedString,
    StrikethroughStyle, StyledText, TextRun, UnderlineStyle, Window, WindowTextSystem, div, px,
};
use hub_client::protocol::design::{Align, Ink, Node, Paint, Role, Span, Tone, Type};
use hub_design::{Measure, Rgba, Use, has_even_digits};
use hub_ui::{Letters, Style, StyledText as _, pt};
use jiff::Timestamp;
use serde_json::Map;

use super::{Around, Artist, look::hsla, told};
use crate::Live;

/// From this size on, words are written in the font for headings.
const LARGE: f32 = 20.;

/// How words look, unless they say something else themselves.
#[derive(Clone)]
pub struct Words {
    pub size: f32,
    line: Option<f32>,
    pub weight: Option<u16>,
    italic: bool,
    mono: bool,
    even: bool,
    align: Align,
    lines: Option<u16>,
    whole: bool,
    underline: bool,
    ink: Ink,
}

impl Default for Words {
    fn default() -> Self {
        Self {
            size: hub_design::BODY,
            line: None,
            weight: None,
            italic: false,
            mono: false,
            even: false,
            align: Align::Start,
            lines: None,
            whole: false,
            underline: false,
            ink: Ink::role(Role::Text),
        }
    }
}

impl Words {
    /// In a box that says this about them.
    pub fn inside(&self, text: &Type, paint: &Paint) -> Self {
        Self {
            size: text.size.unwrap_or(self.size),
            // A line that was high enough for smaller words is not for larger ones.
            line: text.line.or(self.line.filter(|_| text.size.is_none())),
            weight: text.weight.or(self.weight),
            italic: text.italic.unwrap_or(self.italic),
            mono: text.mono.unwrap_or(self.mono),
            even: text.even.unwrap_or(self.even),
            align: text.align.unwrap_or(self.align),
            lines: text.lines.or(self.lines),
            whole: text.whole.unwrap_or(self.whole),
            underline: self.underline || paint.underline,
            ink: self.ink(paint.color),
        }
    }

    /// The color of something in them.
    pub fn ink(&self, given: Option<Ink>) -> Ink {
        match given {
            None => self.ink,
            Some(Ink { tone: Tone::Same, opacity }) => Ink { opacity: self.ink.opacity * opacity, ..self.ink },
            Some(ink) => ink,
        }
    }

    /// How one of the spans among them looks.
    fn of(&self, span: &Span, now: Timestamp) -> Self {
        Self {
            weight: span.weight.or(self.weight),
            italic: span.italic || self.italic,
            mono: span.mono || self.mono,
            even: has_even_digits(span, self.even, self.size, now),
            ..self.clone()
        }
    }

    fn letters(&self) -> Letters {
        let size = pt(self.size);
        let line = self.line.unwrap_or(self.size * 1.5) / self.size;
        Letters { size, line: px((size.as_f32() * line).round()) }
    }

    fn font(&self, style: &Style) -> Font {
        let family = match () {
            () if self.mono => &style.mono_font,
            () if self.size >= LARGE => &style.display_font,
            () => &style.text_font,
        };
        let even = || FontFeatures::new([(FontFeatureTag::expect_valid(*b"tnum"), 1)]);
        Font {
            family: family.clone(),
            features: if self.even { even() } else { FontFeatures::default() },
            fallbacks: None,
            weight: FontWeight(f32::from(self.weight.unwrap_or(400))),
            style: if self.italic { FontStyle::Italic } else { FontStyle::Normal },
        }
    }

    /// How far it is from the line that they stand on to the bottom of it.
    pub fn below_line(&self, style: &Style, window: &Window) -> Pixels {
        let Letters { size, line } = self.letters();
        let system = window.text_system();
        line - system.baseline_offset(system.resolve_font(&self.font(style)), size, line)
    }
}

/// Measures words in the fonts of the app.
pub struct Ruler<'a> {
    pub style: &'a Style,
    pub system: &'a WindowTextSystem,
    /// How large a point is.
    pub points: f32,
    pub now: Timestamp,
}

impl Measure for Ruler<'_> {
    type Words = Words;

    fn inside(&self, around: &Words, node: &Node) -> Words {
        around.inside(&node.text, &node.paint)
    }

    fn width(&self, text: &str, span: &Span, words: &Words) -> f32 {
        if text.is_empty() {
            return 0.;
        }
        let run = TextRun { len: text.len(), font: words.of(span, self.now).font(self.style), ..TextRun::default() };
        let line = self.system.shape_line(text.to_owned().into(), words.letters().size, &[run], None);
        // Anything narrower than the words breaks them, so there is no rounding down.
        line.width.as_f32().ceil() / self.points
    }
}

impl Artist<'_, '_, '_, '_> {
    /// `inks` are the colors of these spans.
    pub(super) fn words(
        &mut self,
        spans: &[Span],
        inks: &[Rgba],
        words: &Words,
        path: &str,
        around: &Around,
    ) -> AnyElement {
        let style = self.draw.style.clone();
        let mut text = String::new();
        let mut runs = Vec::new();
        let mut presses = Vec::new();
        for (span, ink) in spans.iter().zip(inks) {
            let start = text.len();
            match &span.live {
                Some(live) => {
                    let (now, changes) = live.now(self.now);
                    self.changes = self.changes.min(changes);
                    text.push_str(&now);
                }
                None => text.push_str(&span.text),
            }
            let font = words.of(span, self.now).font(&style);
            let run = TextRun {
                len: 0,
                font: font.clone(),
                color: hsla(*ink),
                background_color: span.back.map(|back| hsla(self.scheme.paint(back, Use::Back, &around.on))),
                underline: (span.underline || words.underline).then(|| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(hsla(ink.faded(0.6))),
                    wavy: false,
                }),
                strikethrough: span.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(hsla(*ink)) }),
            };
            for (range, is_emoji) in hub_design::pieces(&text[start..]) {
                let font = if is_emoji { Font { family: EMOJI.into(), ..font.clone() } } else { font.clone() };
                runs.push(TextRun { len: range.len(), font, ..run.clone() });
            }
            if let Some(press) = span.press.as_ref().filter(|press| !self.is_chosen(press)) {
                presses.push((start..text.len(), press.clone()));
            }
        }
        let drawn = StyledText::new(text).with_runs(runs);
        let drawn = if presses.is_empty() {
            drawn.into_any_element()
        } else {
            let ranges: Vec<Range<usize>> = presses.iter().map(|(range, _)| range.clone()).collect();
            let tips: Vec<_> = presses
                .iter()
                .filter_map(|(range, press)| Some((range.clone(), SharedString::from(told(None, Some(press))?))))
                .collect();
            let live = self.draw.cx.weak_entity();
            InteractiveText::new(SharedString::from(format!("{path} words")), drawn)
                .on_click(ranges, move |index, window, cx| {
                    let press = presses[index].1.clone();
                    cx.stop_propagation();
                    let _ = live.update(cx, |live: &mut Live, cx| live.press(&press, Map::new(), window, cx));
                })
                .tooltip(move |at, window, cx| {
                    let (_, words) = tips.iter().find(|(range, _)| range.contains(&at))?;
                    Some(gpui_kit::component::tooltip::Tooltip::new(words.clone()).build(window, cx))
                })
                .into_any_element()
        };
        let place = div().w_full().letters(words.letters());
        let place = match words.align {
            Align::Center => place.text_center(),
            Align::End => place.text_right(),
            _ => place,
        };
        let place = match words.lines {
            Some(1) => place.truncate(),
            Some(lines) => place.line_clamp(usize::from(lines)).text_ellipsis(),
            None if words.whole => place.whitespace_nowrap(),
            None => place,
        };
        place.child(drawn).into_any_element()
    }
}

const EMOJI: &str = if cfg!(windows) {
    "Segoe UI Emoji"
} else if cfg!(target_os = "macos") {
    "Apple Color Emoji"
} else {
    "Noto Color Emoji"
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_box_says_about_words_counts_in_it() {
        let around = Words::default().inside(
            &Type { size: Some(20.), line: Some(26.), ..Type::default() },
            &Paint { color: Some("white".parse().unwrap()), ..Paint::default() },
        );
        let faint = Paint { color: Some("same/50".parse().unwrap()), ..Paint::default() };
        let inner = around.inside(&Type { size: Some(12.), ..Type::default() }, &faint);
        assert_eq!((inner.line, inner.ink.to_string().as_str()), (None, "white/50"));
    }
}
