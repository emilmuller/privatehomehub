//! What everything that draws a design does the same way.

use std::ops::Range;

use hub_protocol::{
    design::{Amount, Fill, Ink, Length, Node, Order, Role, Span, Stop, Tone},
    screens::Part,
};
use jiff::Timestamp;

use crate::{Rgba, Scheme, Surface, Use};

/// How large words are that do not say so, like `text_body` in the app. See `docs/reading.md`.
pub const BODY: f32 = 15.;
/// Nothing is smaller than this, except in a drawing, which grows as a whole.
pub const SMALLEST: f32 = 12.;

/// Words that are so large that they need less contrast to be read.
pub fn is_large(size: f32, weight: u16) -> bool {
    size >= 24. || size >= 18. && weight >= 600
}

/// Whether the digits of these words are all as wide as each other. Those that change every second are. A time that
/// changes every minute and large numbers would only look as if there were gaps in them, whatever their design says.
pub fn has_even_digits(span: &Span, says_so: bool, size: f32, now: Timestamp) -> bool {
    span.live.as_ref().map_or(says_so && size < 18., |live| live.ticks(now))
}

/// Whether an icon is lines in one color, that of the words around it, instead of painted in its own ones. It is where
/// somebody chose a color, on something colorful, and where it is as small as the words next to it, like everywhere in the
/// app. Only lines can be turned.
pub fn is_plain_icon(on: &Surface, ink: Ink, size: f32, is_turned: bool) -> bool {
    on.own || ink != Ink::role(Role::Text) || size < 24. || is_turned
}

/// Whoever draws a design knows how wide words are in its own fonts.
pub trait Measure {
    /// How words look that say nothing about it themselves.
    type Words: Clone;

    /// How they look in this box.
    fn inside(&self, around: &Self::Words, node: &Node) -> Self::Words;

    /// How wide this part of a span is on one line, in points.
    fn width(&self, text: &str, span: &Span, words: &Self::Words) -> f32;
}

/// A word with more letters than this is an address or something else that can be broken anywhere.
const LONGEST_WORD: usize = 24;

/// How narrow a box in a row can get before its words run into what is next to it, in points: its longest word has to fit.
/// None for what has no words, and gets as narrow as everything else in a browser does.
pub fn least<M: Measure>(node: &Node, around: &M::Words, by: &M) -> Option<f32> {
    let is_fixed = node.icon.is_some() || node.photo.is_some() || node.drawing.is_some();
    (!is_fixed).then(|| narrowest(node, around, false, by))
}

fn narrowest<M: Measure>(node: &Node, around: &M::Words, is_whole: bool, by: &M) -> f32 {
    let place = &node.place;
    if place.floats {
        return 0.;
    }
    let points = |length: Option<Length>| match length {
        Some(Length::Points(Amount::Always(points))) => Some(points),
        _ => None,
    };
    match place.width {
        Some(Length::Points(_)) => return points(place.width).unwrap_or(0.),
        // It says itself how much of the room it wants.
        Some(Length::Share(_)) => return 0.,
        Some(Length::Auto) | None => {}
    }
    let words = by.inside(around, node);
    let letters = || node.words.iter().map(|span| span.text.chars().count()).sum::<usize>();
    // A badge is one thing, and not some words that happen to have a color behind them.
    let is_badge = node.paint.back.is_some() && !node.words.is_empty() && letters() <= LONGEST_WORD;
    let is_whole = node.text.whole.unwrap_or(is_whole || is_badge);
    let inside = || node.inside.iter().map(|child| narrowest(child, &words, is_whole, by));
    let inner = match place.order {
        _ if place.cuts || place.scrolls || node.text.lines.is_some() => 0.,
        _ if !node.words.is_empty() => longest(&node.words, &words, is_whole, by),
        _ if let Some(Part::Button(button)) = node.part.as_deref() => {
            by.width(&button.label, &Span::default(), &words) + if button.icon.is_some() { 49. } else { 26. }
        }
        Order::Right | Order::Left if !place.wrap => {
            let gaps = node.inside.iter().filter(|child| !child.place.floats).count().saturating_sub(1);
            inside().sum::<f32>() + gaps as f32 * place.gap[0]
        }
        // Its columns share the room, whatever is in them.
        Order::Grid(_) | Order::Fit(_) => 0.,
        _ => inside().fold(0., f32::max),
    };
    let edges = place.padding[1] + place.padding[3] + node.paint.border[1] + node.paint.border[3];
    let least = (inner + edges).max(points(place.least[0]).unwrap_or(0.));
    points(place.most[0]).map_or(least, |most| least.min(most))
}

/// How wide the longest word is, or the longest line of those that stay whole. A word can go on in the next span.
fn longest<M: Measure>(spans: &[Span], words: &M::Words, is_whole: bool, by: &M) -> f32 {
    let (mut longest, mut now) = (0_f32, 0.);
    for span in spans {
        for (index, word) in span.text.split(|letter| letter == '\n' || letter == ' ' && !is_whole).enumerate() {
            if index > 0 {
                now = 0.;
            }
            let end = word.char_indices().nth(LONGEST_WORD).filter(|_| !is_whole);
            now += by.width(end.map_or(word, |(end, _)| &word[..end]), span, words);
            longest = longest.max(now);
        }
    }
    longest
}

/// A number the way people like to read it.
pub fn number(value: f64, unit: Option<&str>) -> String {
    let rounded = if value.abs() >= 100. { value.round() } else { (value * 100.).round() / 100. };
    let text = format!("{}", rounded.abs());
    let (whole, rest) = text.split_once('.').map_or((text.as_str(), None), |(whole, rest)| (whole, Some(rest)));
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            grouped.push('\u{a0}');
        }
        grouped.push(digit);
    }
    let sign = if rounded < 0. { "−" } else { "" };
    let rest = rest.map(|rest| format!(".{rest}")).unwrap_or_default();
    let unit = unit.map(|unit| format!("\u{a0}{unit}")).unwrap_or_default();
    format!("{sign}{grouped}{rest}{unit}")
}

/// The numbers beside a chart: round ones from below the smallest value to above the largest one. Zero is always in it, because bars and areas
/// lie about sizes otherwise.
pub fn steps(lowest: f64, highest: f64) -> Vec<f64> {
    let (lowest, highest) = (lowest.min(0.), highest.max(0.));
    let span = if highest > lowest { highest - lowest } else { 1. };
    let raw = span / 4.;
    let power = 10_f64.powf(raw.log10().floor());
    let step = [1., 2., 2.5, 5., 10.].into_iter().map(|times| times * power).find(|step| *step >= raw * 0.999);
    let step = step.unwrap_or(10. * power);
    let first = (lowest / step).floor() as i64;
    let last = ((if highest > lowest { highest } else { 1. }) / step).ceil() as i64;
    (first..=last).map(|times| times as f64 * step).collect()
}

/// How steep a smooth line is at each of these points, which lie from left to right. It goes through all of them and
/// never beyond them, so it shows no values that were not there, and it has no steps where the values change evenly.
pub fn slopes(points: &[(f32, f32)]) -> Vec<f32> {
    let steep = |pair: &[(f32, f32)]| (pair[1].1 - pair[0].1) / (pair[1].0 - pair[0].0).max(f32::EPSILON);
    let between: Vec<f32> = points.windows(2).map(steep).collect();
    let (Some(first), Some(last)) = (between.first(), between.last()) else { return vec![0.; points.len()] };
    // The harmonic mean of both sides stays below three times either of them, which is as far as it may go.
    let at = |sides: &[f32]| match sides {
        [before, after] if before * after > 0. => 2. * before * after / (before + after),
        _ => 0.,
    };
    std::iter::once(*first).chain(between.windows(2).map(at)).chain([*last]).collect()
}

impl Scheme {
    /// The colors of a fill, as they look on what is behind it.
    pub fn stops(&self, fill: &Fill, behind: &Surface) -> Vec<(Rgba, f32)> {
        let stops: &[Stop] = match fill {
            Fill::Plain(ink) => return vec![(self.paint(*ink, Use::Back, behind), 0.)],
            Fill::Line { stops, .. } | Fill::Round { stops, .. } | Fill::Around { stops, .. } => stops,
        };
        let has_color = |stop: &&Stop| stop.ink.opacity > 0. && stop.ink.tone != Tone::Same;
        let each = stops.iter().enumerate().map(|(index, stop)| {
            if has_color(&stop) {
                return (self.paint(stop.ink, Use::Back, behind), stop.at);
            }
            // From a color to nothing is from a color to the same one without any of it. Otherwise it gets gray.
            let near = stops[..index].iter().rev().find(has_color).or(stops[index..].iter().find(has_color));
            let color = near.map_or(behind.color, |stop| self.paint(stop.ink, Use::Back, behind));
            (color.faded(0.), stop.at)
        });
        each.collect()
    }
}

/// Those that are pictures although they are among the signs, where most fonts have black ones for some of them.
const PICTURES: &str = "⌚⌛⏩⏪⏫⏬⏰⏳◽◾☔☕♈♉♊♋♌♍♎♏♐♑♒♓♿⚓⚡⚪⚫⚽⚾⛄⛅⛎⛔⛪⛲⛳⛵⛺⛽✅✊✋✨❌❎❓❔❕❗➕➖➗➰➿⬛⬜⭐⭕";

/// The parts of a text that are emoji, and those that are not.
pub fn pieces(text: &str) -> Vec<(Range<usize>, bool)> {
    let mut pieces: Vec<(Range<usize>, bool)> = Vec::new();
    let mut letters = text.char_indices().peekable();
    while let Some((start, letter)) = letters.next() {
        let next = letters.peek().map(|(_, next)| *next);
        let joins = matches!(letter, '\u{fe0f}' | '\u{200d}' | '\u{20e3}' | '\u{1f3fb}'..='\u{1f3ff}');
        let was_emoji = pieces.last().is_some_and(|(_, is_emoji)| *is_emoji);
        let is_emoji = matches!(letter, '\u{1f000}'..='\u{1fbff}')
            || PICTURES.contains(letter)
            || next == Some('\u{fe0f}')
            || joins && was_emoji;
        let end = start + letter.len_utf8();
        match pieces.last_mut() {
            Some((range, same)) if *same == is_emoji => range.end = end,
            _ => pieces.push((start..end, is_emoji)),
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every letter is ten points wide.
    struct Even;

    impl Measure for Even {
        type Words = ();

        fn inside(&self, (): &(), _: &Node) {}

        fn width(&self, text: &str, _: &Span, (): &()) -> f32 {
            text.chars().count() as f32 * 10.
        }
    }

    #[test]
    fn a_row_gets_as_narrow_as_its_longest_words() {
        let words = |text: &str| Node { words: vec![Span { text: text.into(), ..Span::default() }], ..Node::default() };
        let least = |node: &Node| least(node, &(), &Even).unwrap();
        assert_eq!(least(&words("Total interest paid")), 80.);
        let mut row = Node { inside: vec![words("Interest"), words("in all")], ..Node::default() };
        (row.place.order, row.place.gap, row.place.padding) = (Order::Right, [8., 0.], [0., 4., 0., 4.]);
        assert_eq!(least(&row), 80. + 8. + 30. + 8.);
        row.place.wrap = true;
        assert_eq!(least(&row), 88.);
        row.inside[0].text.lines = Some(1);
        assert_eq!(least(&row), 38.);
        let mut split = words("13 8");
        split.words.push(Span { text: "91 kr".into(), ..Span::default() });
        assert_eq!(least(&split), 30.);
        split.text.whole = Some(true);
        assert_eq!(least(&split), 90.);
        let mut badge = words("2 min late");
        badge.paint.back = Some(Fill::Plain(Ink::role(Role::Accent)));
        assert_eq!(least(&badge), 100.);
    }

    #[test]
    fn the_numbers_beside_a_chart_are_round_and_hold_everything() {
        assert_eq!(steps(0., 87.), [0., 25., 50., 75., 100.]);
        assert_eq!(steps(-3., 9.), [-5., 0., 5., 10.]);
        assert_eq!(steps(0., 0.).last(), Some(&1.));
        for (low, high) in [(0., 0.03), (-120., 5.), (5., 12_345.)] {
            let steps = steps(low, high);
            assert!(steps[0] <= low && steps[steps.len() - 1] >= high && steps.len() < 9, "{steps:?}");
        }
    }

    #[test]
    fn a_line_through_even_values_is_straight() {
        assert_eq!(slopes(&[(0., 4.), (1., 3.), (2., 2.), (3., 1.)]), [-1.; 4]);
        // Level where it turns, so it stays between its values.
        assert_eq!(slopes(&[(0., 0.), (1., 2.), (2., 0.)]), [2., 0., -2.]);
        assert_eq!(slopes(&[(0., 1.)]), [0.]);
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(number(12345.6, Some("kr")), "12\u{a0}346\u{a0}kr");
        assert_eq!((number(-2.5, None), number(0.1 + 0.2, None)), ("−2.5".into(), "0.3".into()));
    }

    #[test]
    fn emoji_are_found_among_words() {
        let told = |text: &'static str| {
            pieces(text).into_iter().map(|(range, is_emoji)| (&text[range], is_emoji)).collect::<Vec<_>>()
        };
        assert_eq!(told("Hi 🎉❤️ you"), [("Hi ", false), ("🎉❤️", true), (" you", false)]);
        assert_eq!(told("★ 4.5 → ✓"), [("★ 4.5 → ✓", false)]);
        assert_eq!(told("👨‍👩‍👧"), [("👨‍👩‍👧", true)]);
        assert!(told("").is_empty());
    }
}
