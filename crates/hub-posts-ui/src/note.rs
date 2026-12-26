//! What a note looks like, wherever it is: on the page, in the widget and on Home.
//!
//! People read notes in passing, so the words are as large as fits. It is all in the color of the note, or on its photo.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, Hsla, Pixels, Role, Size, Window, black, div, linear_color_stop, linear_gradient,
    px, white,
};
use hub_app::tint::Tint;
use hub_client::protocol::{Note, NoteEnd, Post};
use hub_files_ui::{Shelf, Shot};
use hub_ui::{ActiveStyle, Avatar, Icon, Letters, Style, StyledText, high, region, wide};
use hub_written::in_words;
use jiff::{ToSpan, ZonedDateTime, civil::Time};

use crate::{feed::show_newest, widget::add_button};

/// From the edges to what is on it.
const ASIDE: Pixels = px(14.);
const ABOVE: Pixels = px(12.);
/// The line at the bottom that says from whom it is.
const FOOT: f32 = 20.;
/// Between the words and that line.
const UNDER: Pixels = px(8.);
/// How wide a letter is compared to its size, a little more than most of them, because words don't fill their lines.
const LETTER: f32 = 0.56;

/// How large the words are.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Voice {
    /// Only an emoji or two.
    Picture(Pixels),
    Large(Pixels),
    Subtitle,
    /// So many lines, and the rest when somebody opens it.
    Reading(usize),
}

impl Voice {
    fn of(words: &str, room: Size<Pixels>, from_afar: bool, style: &Style) -> Self {
        if is_picture(words) {
            let one = words.chars().filter(|letter| is_emoji(*letter)).count().max(1) as f32;
            return Self::Picture((room.width / one * 0.7).min(room.height * 0.7).min(px(96.)));
        }
        let metrics = &style.metrics;
        let fits = |size: Pixels, line: Pixels| lines(words, room.width, size) as f32 * line <= room.height;
        let (display, title) = (metrics.display, metrics.title);
        let large = [display, display * 0.84, display * 0.7, display * 0.58, title, title * 0.84];
        let large = large.into_iter().skip(if from_afar { 0 } else { 4 });
        if let Some(size) = large.into_iter().find(|size| fits(*size, (*size * 1.36).ceil())) {
            Self::Large(size)
        } else if fits(metrics.subtitle.size, metrics.subtitle.line) {
            Self::Subtitle
        } else {
            Self::Reading(((room.height / metrics.reading.line).floor() as usize).max(1))
        }
    }
}

/// How many lines it takes, by a guess that is rather too high.
fn lines(words: &str, width: Pixels, size: Pixels) -> usize {
    let room = ((width / (size * LETTER)).floor() as usize).max(1);
    let lines = words.lines().map(|line| {
        let (mut count, mut used) = (1, 0);
        for word in line.split_whitespace().map(|word| word.chars().count()) {
            let with_gap = used + usize::from(used > 0) + word;
            if with_gap <= room {
                used = with_gap;
                continue;
            }
            // A word that is longer than a line goes on in the next one.
            count += usize::from(used > 0) + (word - 1) / room;
            used = (word - 1) % room + 1;
        }
        count
    });
    lines.sum()
}

fn is_emoji(letter: char) -> bool {
    matches!(letter, '\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '\u{2b00}'..='\u{2bff}')
}

/// Whether it is nothing but one to three emoji.
fn is_picture(words: &str) -> bool {
    let joins = |letter: char| matches!(letter, '\u{fe0f}' | '\u{200d}' | '\u{1f3fb}'..='\u{1f3ff}');
    let count = words.chars().filter(|letter| is_emoji(*letter) && !joins(*letter)).count();
    (1..=3).contains(&count) && words.chars().all(|letter| is_emoji(letter) || joins(letter) || letter.is_whitespace())
}

/// Whether the words are few enough to be large where all of a note is shown. Not those with a link, because somebody
/// wants to click on it.
pub fn is_brief(text: &str) -> bool {
    text.chars().count() <= 140 && !text.contains("://") && !text.contains("www.")
}

/// The words without signs, line by line.
pub fn plain(text: &str) -> String {
    text.lines().map(in_words).collect::<Vec<_>>().join("\n").trim().to_owned()
}

/// Whether it should get twice the width to be read without opening it.
pub fn is_long(note: &Post, width: Pixels, height: Pixels, style: &Style) -> bool {
    let words = plain(&note.text);
    let reading: Letters = style.metrics.reading;
    let room = height - ABOVE * 2. - high(FOOT) - UNDER;
    lines(&words, width - ASIDE * 2., reading.size) as f32 * reading.line > room
}

/// When it is over, or else when it came, in as few words as there is room for on a note.
pub fn when(post: &Post) -> String {
    let now = ZonedDateTime::now();
    match post.note.as_ref().and_then(|note| note.until) {
        Some(until) => {
            let until = until.to_zoned_datetime(now.time_zone().clone());
            format!("until {}", short(&until, &now, true))
        }
        None => short(&post.at.to_zoned_datetime(now.time_zone().clone()), &now, false),
    }
}

fn short(moment: &ZonedDateTime, now: &ZonedDateTime, is_ahead: bool) -> String {
    let (day, today) = (moment.date(), now.date());
    let next = if is_ahead { today.tomorrow() } else { today.yesterday() };
    let away = (day - today).get_days().abs();
    match () {
        () if day == today => region().time(moment.time()),
        () if next.as_ref().is_ok_and(|next| *next == day) => match is_ahead {
            // The end of today is the beginning of tomorrow.
            true if moment.time() == Time::midnight() => "midnight".into(),
            true if moment.time() < Time::constant(4, 0, 0, 0) => region().time(moment.time()),
            true => "tomorrow".into(),
            false => "yesterday".into(),
        },
        () if away < 7 => moment.strftime("%A").to_string(),
        () => moment.strftime("%-d %b").to_string(),
    }
}

/// When a note goes, for people who look at it closely. Nothing if it stays.
pub fn end_in_words(note: &Note) -> String {
    match (note.until, note.chosen_by) {
        (Some(until), _) => {
            let now = ZonedDateTime::now();
            let until = until.to_zoned_datetime(now.time_zone().clone());
            let time = region().time(until.time());
            let day = until.date();
            let end_of = until.time() == Time::midnight();
            let day = match () {
                () if end_of && day == now.date().saturating_add(1.day()) => {
                    return "Will be removed at midnight".into();
                }
                () if day == now.date() => "today".to_owned(),
                () if day == now.date().saturating_add(1.day()) => "tomorrow".to_owned(),
                () if (day - now.date()).get_days() < 7 => until.strftime("on %A").to_string(),
                () => until.strftime("on %-d %B").to_string(),
            };
            format!("Will be removed {day} at {time}")
        }
        (None, NoteEnd::Undecided) => "The assistant is choosing when to remove it".into(),
        (None, NoteEnd::Assistant | NoteEnd::Person) => "Stays until someone removes it".into(),
    }
}

/// What the line at the bottom has besides from whom the note is and when.
#[derive(Default)]
pub struct Foot {
    /// How many notes there are that don't fit.
    pub more: usize,
    /// Whether somebody can write another one there.
    pub adds: bool,
    /// What the assistant offers to do about it, or did. There is no room for much else then.
    pub offer: Option<AnyElement>,
}

/// Where a note is, which it fills.
#[derive(Clone, Copy)]
pub struct Place {
    pub room: Size<Pixels>,
    pub radius: Pixels,
    /// Whether people read it from a few steps away. The words are as large as fits then, and not as large as those of
    /// the notes next to it.
    pub from_afar: bool,
}

pub fn paper(
    note: &Post,
    shots: &[Shot],
    place: Place,
    foot: Foot,
    shelf: &Shelf,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    paper_with(note, shots, place, |ink, cx| self::foot(note, ink, place.room.width, foot, cx), shelf, window, cx)
}

/// The same with something else in the line at the bottom. It hears the color of the text.
pub fn paper_with(
    note: &Post,
    shots: &[Shot],
    Place { room, radius, from_afar }: Place,
    foot: impl FnOnce(Hsla, &mut App) -> AnyElement,
    shelf: &Shelf,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let style = cx.style();
    let color = note.note.as_ref().map(|note| note.color.as_str()).unwrap_or_default();
    let tint = Tint::of(color, &style);
    let words = plain(&note.text);
    let photo = shots.first();
    let is_on_photo = photo.is_some();
    let ink = if is_on_photo { white() } else { tint.text };
    let inside = gpui_kit::size(room.width - ASIDE * 2., room.height - ABOVE * 2. - high(FOOT) - UNDER);
    // On a photo the words are below what it shows.
    let inside = if is_on_photo { gpui_kit::size(inside.width, inside.height * 0.6) } else { inside };
    let voice = Voice::of(&words, inside, from_afar, &style);
    let text = div().text_color(ink).child(words.clone());
    let text = match voice {
        Voice::Picture(size) => div().text_emoji(size).child(words.clone()),
        Voice::Large(size) => text.heading(&style, size).text_color(ink),
        Voice::Subtitle => text.text_subtitle(&style).text_color(ink),
        Voice::Reading(lines) => {
            text.text_reading(&style).text_color(ink).text_ellipsis().line_clamp(lines).max_h(inside.height)
        }
    };
    let ground = div().absolute().inset_0().rounded(radius);
    let ground = match photo {
        None => ground
            .bg(linear_gradient(180., linear_color_stop(tint.soft, 0.), linear_color_stop(tint.soft_hover, 1.6)))
            .border_1()
            .border_color(tint.solid.opacity(0.16)),
        Some(photo) => {
            let shade = linear_gradient(
                180.,
                linear_color_stop(black().opacity(0.), 0.25),
                linear_color_stop(black().opacity(0.66), 1.),
            );
            ground
                .overflow_hidden()
                .child(shelf.shot(photo, room.width > px(420.), radius, window, cx))
                .child(div().absolute().inset_0().rounded(radius).bg(shade))
        }
    };
    let foot = foot(ink, cx);
    div().relative().w(room.width).h(room.height).child(ground).child(
        div()
            .relative()
            .size_full()
            .px(ASIDE)
            .py(ABOVE)
            .flex()
            .flex_col()
            .when(is_on_photo, |this| this.justify_end())
            .child(
                div()
                    .when(!is_on_photo, |this| this.flex_1())
                    .min_h_0()
                    .overflow_hidden()
                    .children((!words.is_empty()).then_some(text)),
            )
            .child(div().flex_none().pt(UNDER).child(foot)),
    )
}

/// From whom it is, when it is over, and that people said something about it.
fn foot(note: &Post, ink: Hsla, width: Pixels, Foot { more, adds, offer }: Foot, cx: &App) -> AnyElement {
    let style = cx.style();
    let is_free = offer.is_none();
    // With little room, the name says enough.
    let has_face = width >= wide(170.);
    let has_talk = (more == 0 && is_free) || !has_face || width >= wide(290.);
    let sign = |icon: Icon, count: usize| {
        (count > 0 && has_talk).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(3.))
                .child(icon.size(px(12.)).plain().text_color(ink))
                .child(count.to_string())
        })
    };
    let has_signs = more > 0 || adds || !note.talk.hearts.is_empty() || !note.talk.comments.is_empty();
    let words = match has_face || !has_signs {
        true => format!("{} · {}", note.author.first_name(), when(note)),
        false => note.author.first_name().to_owned(),
    };
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .h(high(FOOT))
        .text_caption(&style)
        .text_color(ink.opacity(0.86))
        .when(has_face || !is_free, |this| {
            this.child(Avatar::new(note.author.name.clone()).of(note.author.id).size(px(20.)))
        })
        .child(match offer {
            None => div().flex_1().min_w_0().truncate().child(words),
            Some(offer) => div().flex().flex_1().min_w_0().justify_end().child(offer),
        })
        .children(sign(Icon::Loved, note.talk.hearts.len()))
        .children(sign(Icon::Comment, note.talk.comments.len()))
        .when(more > 0, |this| {
            let all = div().id("more").role(Role::Button).flex_none().cursor_pointer().hover(|this| this.underline());
            let open = |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                show_newest(cx);
            };
            this.child(all.on_click(open).child(format!("{more} more")))
        })
        .when(adds, |this| this.child(add_button()))
        .into_any_element()
}

/// What a screen reader says for it.
pub fn in_full(note: &Post) -> String {
    format!("{}: {}. {}", note.author.first_name(), in_words(&note.text), when(note))
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;

    #[test]
    fn times_are_short() {
        let at =
            |moment: &str| moment.parse::<jiff::civil::DateTime>().unwrap().to_zoned_datetime(TimeZone::UTC).unwrap();
        let now = at("2026-12-26T14:20");
        let ahead = |moment| short(&at(moment), &now, true);
        assert_eq!(ahead("2026-12-26T16:30"), "16:30");
        assert_eq!(ahead("2026-12-27T00:00"), "midnight");
        assert_eq!(ahead("2026-12-27T01:30"), "01:30");
        assert_eq!(ahead("2026-12-27T18:00"), "tomorrow");
        assert_eq!(ahead("2026-12-30T18:00"), "Wednesday");
        assert_eq!(ahead("2027-01-14T18:00"), "14 Jan");
        let before = |moment| short(&at(moment), &now, false);
        assert_eq!(
            ["2026-12-26T09:05", "2026-12-25T09:05", "2026-12-21T09:05"].map(before),
            ["09:05", "yesterday", "Monday"]
        );
    }

    #[test]
    fn lines_are_counted_by_words() {
        let ten = px(10. * LETTER * 10.);
        assert_eq!(lines("at store", ten, px(10.)), 1);
        assert_eq!(lines("I'm at the store", ten, px(10.)), 2);
        assert_eq!(lines("one\ntwo", ten, px(10.)), 2);
        assert_eq!(lines("extraordinarily", ten, px(10.)), 2);
        assert_eq!(lines("", ten, px(10.)), 0);
    }

    #[test]
    fn a_few_emoji_are_a_picture() {
        assert!(is_picture("🍲") && is_picture("❤️ 🎉"));
        assert!(!is_picture("Soup 🍲") && !is_picture("") && !is_picture("🎉🎉🎉🎉"));
    }
}
