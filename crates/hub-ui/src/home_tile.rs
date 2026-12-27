//! What a pane on Home is made of, like a widget on a Mac. Each part of the app draws its own, and all of them have the same
//! edges, names, rows and large numbers. On a photo everything on them is white, as on clear glass there.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Hsla, Pixels, Role, SharedString, Size, Window, div, px,
    size,
};

use crate::{ActiveStyle, Avatar, Icon, StyledText, button::OnClick, focus::KeyboardFocus, high, icon::SizedIcon};

/// The corners of a pane.
pub const TILE_RADIUS: Pixels = px(26.);
/// From its edges to what is in it.
const ASIDE: Pixels = px(18.);
const ABOVE: Pixels = px(16.);
/// Below its name.
const UNDER_NAME: Pixels = px(8.);

/// How high a row with two lines is in every pane, for [`high`]. So the rows of all panes beside each other line up.
pub const TILE_ROW: f32 = 43.;

/// All of a pane leads somewhere. What is in it can still have rows and buttons of its own.
#[derive(IntoElement)]
pub struct HomeTile {
    id: ElementId,
    name: SharedString,
    children: Vec<AnyElement>,
    is_justified: bool,
    on_click: OnClick,
}

impl HomeTile {
    /// `name` is what a screen reader says.
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            children: Vec::new(),
            is_justified: false,
            on_click: Rc::new(on_click),
        }
    }

    /// From the upper to the lower edge, with the room that is left between its parts.
    pub fn justified(mut self) -> Self {
        self.is_justified = true;
        self
    }

    /// How much of a pane stays empty along its edges, both sides together.
    pub fn around() -> Size<Pixels> {
        size(ASIDE * 2., ABOVE * 2.)
    }

    /// How much of a pane is for what it shows below its name.
    pub fn inside(room: Size<Pixels>) -> Size<Pixels> {
        size(room.width - ASIDE * 2., room.height - ABOVE * 2. - high(TILE_NAME) - UNDER_NAME)
    }

    /// How many rows fit below its name, see [`TILE_ROW`].
    pub fn rows(room: Size<Pixels>) -> usize {
        ((Self::inside(room).height + px(1.)) / high(TILE_ROW)).floor().max(1.) as usize
    }

    /// How far these rows are apart below its name. Where one more doesn't fit, the others share what is left.
    pub fn between(rows: usize, room: Size<Pixels>) -> Pixels {
        const MOST: Pixels = px(10.);
        if rows < Self::rows(room) || rows > 3 {
            return px(0.);
        }
        let left = Self::inside(room).height - high(TILE_ROW) * rows as f32;
        (left / rows as f32).clamp(px(0.), MOST).floor()
    }
}

impl ParentElement for HomeTile {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for HomeTile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let on_click = self.on_click;
        div()
            .id(self.id)
            .role(Role::Link)
            .aria_label(self.name)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .px(ASIDE)
            .py(ABOVE)
            .when(self.is_justified, |this| this.justify_between())
            .rounded(TILE_RADIUS)
            .active(|this| this.bg(style.colors.subtle_pressed))
            .track_focus(&focus.handle)
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .children(self.children)
            .children(focus.ring(TILE_RADIUS, &style))
    }
}

/// How high the name of a pane is, for [`high`].
const TILE_NAME: f32 = 18.;

/// The name of a pane, above what it shows. `more` stands at the end of the line.
pub fn tile_name(name: impl Into<SharedString>, more: Option<AnyElement>, cx: &App) -> Div {
    let name = div().flex_1().min_w_0().truncate().child(name.into());
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(high(TILE_NAME))
        .mb(UNDER_NAME)
        .text_caption(&cx.style())
        .font_weight(FontWeight::SEMIBOLD)
        .child(name)
        .children(more)
}

/// How many of something are in a pane that shows the first ones, for the end of [`tile_name`].
pub fn tile_more(count: usize) -> Option<AnyElement> {
    (count > 0).then(|| div().flex_none().child(format!("{count} more")).into_any_element())
}

/// A large number with a line or two of words below it, at the bottom of a pane, and its picture above. Of a figure such as
/// `3 to pack for the cabin`, only the number is large.
pub fn tile_figure(
    picture: impl IntoElement,
    figure: impl Into<SharedString>,
    words: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let (style, figure, words) = (cx.style(), figure.into(), words.into());
    let (large, rest) = number_and_words(&figure);
    let letters = match large.chars().count() {
        ..=5 => 36.,
        6..=8 => 26.,
        _ => 20.,
    };
    let large = large_number(large.to_owned(), px(letters), cx).flex_shrink(1.).line_clamp(2).text_ellipsis();
    let line = |words: String| div().text_caption(&style).line_clamp(2).text_ellipsis().child(words);
    let rest = (!rest.is_empty())
        .then(|| line(rest.to_owned()).font_weight(FontWeight::SEMIBOLD).text_color(style.colors.text));
    let words = (!words.is_empty()).then(|| line(words.to_string()));
    let picture = div().flex().flex_1().min_h_0().child(picture);
    div().flex().flex_col().flex_1().min_h_0().child(picture).child(large).children(rest).children(words)
}

/// A large number with a small line above it that says what it is, such as the day of the month below the weekday.
pub fn tile_number(words: impl Into<SharedString>, figure: impl Into<SharedString>, cx: &App) -> Div {
    let words = div().truncate().text_caption(&cx.style()).font_weight(FontWeight::SEMIBOLD).child(words.into());
    div().flex().flex_col().flex_none().child(words).child(large_number(figure, px(38.), cx))
}

/// Takes the number from the beginning of a few words. What is short already stays as it is, such as `12 July`.
fn number_and_words(figure: &str) -> (&str, &str) {
    let is_number = |word: &str| word.chars().any(|letter| letter.is_ascii_digit());
    match figure.trim().split_once(' ') {
        Some((number, rest))
            if is_number(number) && rest.contains(' ') && !is_number(rest.split(' ').next().unwrap_or("")) =>
        {
            (number, rest)
        }
        _ => (figure.trim(), ""),
    }
}

/// A number that is what a pane is about, such as how warm it is.
pub fn large_number(figure: impl Into<SharedString>, letters: Pixels, cx: &App) -> Div {
    // Its first digit begins where the words below it do.
    div().flex_none().ml(letters * -0.04).heading(&cx.style(), letters).child(figure.into())
}

/// One of several things in a pane: a picture, what is the matter, a line about it, and what somebody can do.
pub fn tile_row(
    picture: impl IntoElement,
    title: impl Into<SharedString>,
    words: impl Into<SharedString>,
    color: Hsla,
    end: Option<AnyElement>,
    cx: &App,
) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .child(tile_picture(picture))
        .child(tile_words(title, words, cx).text_color(color))
        .children(end)
}

/// What a row says: its title, and a line about it. A title that is too long for one line takes the other one as well,
/// because half of a name says less than all of it and nothing about it.
pub fn tile_words(title: impl Into<SharedString>, words: impl Into<SharedString>, cx: &App) -> Div {
    let (style, words) = (cx.style(), words.into());
    let title = div().w_full().line_clamp(2).text_ellipsis().text_strong(&style).child(title.into());
    let words = (!words.is_empty()).then(|| div().w_full().truncate().text_caption(&style).child(words));
    // The line that has no room any more goes to a second column, which is out of sight.
    let both = div().flex().flex_col().flex_wrap().justify_center().h(high(TILE_ROW - 2.)).overflow_hidden();
    both.flex_1().min_w_0().child(title).children(words)
}

/// The picture of something in a pane. On a photo it is white, so that the glass stays calm, and in its own colors
/// elsewhere.
pub fn tile_icon(icon: Icon, size: Pixels, cx: &App) -> SizedIcon {
    let style = cx.style();
    if style.on_photo { icon.size(size).plain() } else { icon.size(size).painted() }
}

const FACES_APART: Pixels = px(3.);

/// Faces beside each other, not smaller than [`LEAST_FACE`](crate::LEAST_FACE). Of more than `most`, the last place says
/// how many more there are.
pub fn tile_faces(faces: Vec<Avatar>, most: usize, size: Pixels, cx: &App) -> Div {
    let (count, style) = (faces.len(), cx.style());
    let shown = if count > most { most.saturating_sub(1) } else { count };
    let rest = (count > shown).then(|| {
        let rest = div().flex().flex_none().items_center().justify_center().size(size).rounded_full();
        rest.bg(style.colors.text.opacity(0.1)).text_caption(&style).child(format!("+{}", count - shown))
    });
    let faces = faces.into_iter().take(shown).map(|face| face.size(size)).collect::<Vec<_>>();
    div().flex().flex_none().gap(FACES_APART).children(faces).children(rest)
}

/// How wide so many of them are together.
pub fn faces_wide(count: usize, size: Pixels) -> Pixels {
    (size + FACES_APART) * count as f32 - if count > 0 { FACES_APART } else { px(0.) }
}

/// How large the room for a picture is, see [`tile_picture`].
pub const TILE_PICTURE: Pixels = px(28.);

/// Room for a picture, so that everything beside pictures of any shape begins at the same place.
pub fn tile_picture(picture: impl IntoElement) -> Div {
    div().flex().flex_none().size(TILE_PICTURE).items_center().justify_center().child(picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_number_is_large() {
        assert_eq!(number_and_words("3 to pack for the cabin"), ("3", "to pack for the cabin"));
        assert_eq!(number_and_words("2/5 to buy"), ("2/5", "to buy"));
        for whole in ["12 July", "1 250 kr", "21°", "All of it is done"] {
            assert_eq!(number_and_words(whole), (whole, ""));
        }
    }
}
