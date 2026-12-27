//! What a note looks like, wherever it is: on the page, in the widget and on Home.
//!
//! People read notes in passing, so the words are as large as fits. It is all in the color of the note, or on its photo.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, Hsla, Pixels, Role, SharedString, Size, Window, black, div, linear_color_stop,
    linear_gradient, px, size, white,
};
use hub_app::tint::Tint;
use hub_client::protocol::Post;
use hub_files_ui::{Shelf, Shot};
use hub_ui::{
    ActiveStyle, Avatar, Button, HomeTile, Icon, Kind, LEAST_FACE, Letters, Style, StyledText, TILE_RADIUS, emoji_row,
    high, region, wide,
};
use hub_views::{
    emoji::only_emoji,
    notes::{self, lines, plain},
};
use jiff::ZonedDateTime;

/// From the edges to what is on it.
const ASIDE: Pixels = px(14.);
const ABOVE: Pixels = px(12.);
/// Between the words and the line at the bottom.
const UNDER: Pixels = px(8.);

/// Whether a note of this width has room for the face of whoever wrote it. With less, the name says enough.
fn has_face(width: Pixels) -> bool {
    width >= wide(170.)
}

/// How high the line at the bottom is that says from whom it is.
pub fn foot_high(width: Pixels) -> Pixels {
    if has_face(width) { high(28.) } else { high(20.) }
}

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
        if let Some(count) = only_emoji(words).map(|all| all.len()) {
            return Self::Picture((room.width / count as f32 * 0.7).min(room.height * 0.7).min(px(96.)));
        }
        let metrics = &style.metrics;
        let fits =
            |size: Pixels, line: Pixels| lines(words, room.width.into(), size.into()) as f32 * line <= room.height;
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

/// Whether it should get twice the width to be read without opening it.
pub fn is_long(note: &Post, width: Pixels, height: Pixels, style: &Style) -> bool {
    let words = plain(&note.text);
    let reading: Letters = style.metrics.reading;
    let room = height - ABOVE * 2. - foot_high(width) - UNDER;
    lines(&words, (width - ASIDE * 2.).into(), reading.size.into()) as f32 * reading.line > room
}

/// What a press on something in that line does.
pub type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the line at the bottom has besides from whom the note is and when.
#[derive(Default)]
pub struct Foot {
    /// How many notes there are that don't fit, and what shows them.
    pub more: Option<(usize, OnPress)>,
    /// Lets somebody write another one there.
    pub adds: Option<OnPress>,
    /// What the assistant offers to do about it, or did. On a narrow note, there is no room for much else then.
    pub offer: Option<AnyElement>,
    /// What the hub made of it by itself, as a sign, and in words for whoever points at it.
    pub came: Option<(Icon, SharedString)>,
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

impl Place {
    /// How much of it stays empty along its edges, both sides together. A note that is a whole pane keeps its words as far
    /// from them as the panes beside it.
    fn around(self) -> Size<Pixels> {
        if self.radius < TILE_RADIUS { size(ASIDE * 2., ABOVE * 2.) } else { HomeTile::around() }
    }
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
    place: Place,
    foot: impl FnOnce(Hsla, &mut App) -> AnyElement,
    shelf: &Shelf,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let (Place { room, radius, from_afar }, around) = (place, place.around());
    let style = cx.style();
    let color = note.note.as_ref().map(|note| note.color.as_str()).unwrap_or_default();
    let tint = Tint::of(color, &style);
    let words = plain(&note.text);
    let photo = shots.first();
    let is_on_photo = photo.is_some();
    let ink = if is_on_photo { white() } else { tint.text };
    let inside = size(room.width - around.width, room.height - around.height - foot_high(room.width) - UNDER);
    // On a photo the words are below what it shows.
    let inside = if is_on_photo { size(inside.width, inside.height * 0.6) } else { inside };
    let voice = Voice::of(&words, inside, from_afar, &style);
    let text = div().text_color(ink).child(words.clone());
    let text = match voice {
        Voice::Picture(size) => emoji_row(only_emoji(&words).unwrap_or_default(), size),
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
            .px(around.width / 2.)
            .py(around.height / 2.)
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
fn foot(note: &Post, ink: Hsla, width: Pixels, Foot { more, adds, offer, came }: Foot, cx: &App) -> AnyElement {
    let style = cx.style();
    let is_wide = width >= wide(290.);
    let has_words = is_wide || offer.is_none();
    let has_face = has_face(width);
    let has_talk = is_wide || (more.is_none() && offer.is_none());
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
    let came = came.filter(|_| has_words).map(|(icon, words)| {
        let sign = div().id("came").flex_none().child(icon.size(px(12.)).plain().text_color(ink));
        sign.tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
    });
    let has_signs = more.is_some() || adds.is_some() || !note.talk.hearts.is_empty() || !note.talk.comments.is_empty();
    let words = match has_face || !has_signs {
        true => format!("{} · {}", note.author.first_name(), notes::when(note, &ZonedDateTime::now(), region())),
        false => note.author.first_name().to_owned(),
    };
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .h(foot_high(width))
        .text_caption(&style)
        .text_color(ink)
        .when(has_face, |this| this.child(Avatar::new(note.author.name.clone()).of(note.author.id).size(LEAST_FACE)))
        .when(has_words, |this| {
            let words = div().truncate().child(words);
            this.child(if offer.is_some() { words.flex_none() } else { words.flex_1().min_w_0() })
        })
        .children(offer.map(|offer| div().flex().flex_1().min_w_0().justify_end().child(offer)))
        .children(came)
        .children(sign(Icon::Loved, note.talk.hearts.len()))
        .children(sign(Icon::Comment, note.talk.comments.len()))
        .when_some(more, |this, (more, show)| {
            let all = div().id("more").role(Role::Button).flex_none().cursor_pointer().hover(|this| this.underline());
            let show = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                show(window, cx);
            };
            this.child(all.on_click(show).child(format!("{more} more")))
        })
        .children(adds.map(|add| {
            Button::icon_only("new-note", Icon::Add, "New note").small().kind(Kind::Subtle).on_click(
                move |_, window, cx| {
                    cx.stop_propagation();
                    add(window, cx);
                },
            )
        }))
        .into_any_element()
}
