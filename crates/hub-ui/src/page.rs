use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Pixels, SharedString, Stateful, Window, div, px,
};

use crate::{
    ActiveStyle, Icon, Scrolls, Style, StyledText,
    choose::dots_for_right_click,
    focus::Reachable,
    frame::{Toolbar, screen},
    pt,
    scroll::place,
};

/// A page to read and set things in: its title in the title bar, what it is for, and `body` as wide as is good to read.
pub fn page(id: &'static str, title: &'static str, text: &'static str, body: impl IntoElement, cx: &App) -> Div {
    let content = div()
        .id(id)
        .size_full()
        .scrolls()
        .px(PAGE_EDGE)
        .pt(px(18.))
        .pb(px(36.))
        .child(page_column().gap(px(16.)).child(intro(text, cx)).child(body));
    screen(Toolbar::new(title), content, cx)
}

/// What a page is for, above everything on it.
pub fn intro(words: impl Into<SharedString>, cx: &App) -> Div {
    let style = cx.style();
    div().px(CARD_EDGE).child(div().text_note(&style).max_w(note_width(&style)).child(words.into()))
}

/// Lines longer than this are hard to read, however wide the window is.
pub const PAGE_WIDTH: Pixels = px(860.);

/// The room at both sides of a page. The title in the toolbar above it begins there too.
pub const PAGE_EDGE: Pixels = px(20.);

/// How far everything in a card or a [`FormGroup`](crate::FormGroup) is from its sides. What stands above and below it, such
/// as its heading, begins there too.
pub const CARD_EDGE: Pixels = px(11.);

/// The line between two rows of a card. It is as long as what is in them and not as the card, and fainter than one that
/// parts a whole window.
pub trait LineAbove: Styled + ParentElement + Sized {
    fn line_above(self, style: &Style) -> Self {
        let line =
            div().absolute().top_0().left(CARD_EDGE).right(CARD_EDGE).h(px(1.)).bg(style.colors.divider.opacity(0.5));
        self.relative().child(line)
    }
}

impl<T: Styled + ParentElement> LineAbove for T {}

/// What a page has below each other, no wider than is good to read and in the middle of a window with more room.
pub fn page_column() -> Div {
    div().flex().flex_col().w_full().max_w(PAGE_WIDTH).mx_auto()
}

/// How wide a sentence gets that explains something. A little wider than text for reading, because it is short.
pub fn note_width(style: &Style) -> Pixels {
    style.metrics.body.size * 42.
}

/// The heading of a part of a page, with quiet words under it that explain it. There are none for an empty text.
pub fn heading(title: impl Into<SharedString>, words: impl Into<SharedString>, cx: &App) -> Div {
    heading_with(title, None::<Div>, words, cx)
}

/// A [`heading`] with something small right after its title that holds for all of it, such as who can see it.
pub fn heading_with(
    title: impl Into<SharedString>,
    sign: Option<impl IntoElement>,
    words: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let (style, title, words) = (cx.style(), title.into(), words.into());
    let words = (!words.is_empty()).then(|| div().text_note(&style).max_w(note_width(&style)).child(words));
    div()
        .relative()
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(CARD_EDGE)
        .child(place(title.clone()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().min_w_0().text_strong(&style).child(title))
                .children(sign.map(|sign| div().flex_none().child(sign))),
        )
        .children(words)
}

/// A part of a page: its [`heading`], and what is added to it goes below that. It keeps more room to what is above it than
/// to its own, so that people see what belongs together.
pub fn section(title: impl Into<SharedString>, words: impl Into<SharedString>, cx: &App) -> Div {
    section_with(title, words, None::<Div>, cx)
}

/// A [`section`] with something small right after its title, see [`heading_with`].
pub fn signed_section(
    title: impl Into<SharedString>,
    sign: impl IntoElement,
    words: impl Into<SharedString>,
    cx: &App,
) -> Div {
    div().flex().flex_col().gap(px(10.)).pt(px(12.)).child(heading_with(title, Some(sign), words, cx))
}

/// A [`section`] with a button beside its heading, for what belongs to all of it, such as adding something or choosing the
/// model that does it.
pub fn section_with(
    title: impl Into<SharedString>,
    words: impl Into<SharedString>,
    button: Option<impl IntoElement>,
    cx: &App,
) -> Div {
    let words = words.into();
    let is_short = words.is_empty();
    let heading = heading(title, words, cx).flex_1().min_w_0();
    // Beside several lines, the button belongs to the last one.
    let row = div().flex().gap(px(16.)).map(|row| if is_short { row.items_center() } else { row.items_end() });
    let row = row.child(heading);
    let row = row.children(button.map(|button| div().flex_none().child(button)));
    div().flex().flex_col().gap(px(10.)).pt(px(12.)).child(row)
}

/// What a page shows while it has nothing, in the middle of its room: a large quiet symbol, what is missing and how
/// something gets there. Buttons that add the first one go below, with `.child(..)`.
pub fn empty_page(icon: Icon, title: impl Into<SharedString>, words: impl Into<SharedString>, cx: &App) -> Div {
    let color = cx.style().colors.text_tertiary.opacity(0.7);
    empty_page_with(icon.size(px(40.)).text_color(color), title, words, cx)
}

/// An [`empty_page`] with a picture of its own, such as the faces of a group.
pub fn empty_page_with(
    picture: impl IntoElement,
    title: impl Into<SharedString>,
    words: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let (style, words) = (cx.style(), words.into());
    let color = style.colors.text_secondary;
    let words = (!words.is_empty()).then(|| {
        let words = div().max_w(px(440.)).text_center().child(words);
        words.text_subtitle(&style).font_weight(FontWeight::NORMAL).text_color(color)
    });
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .w_full()
        .min_h_full()
        .gap(px(4.))
        .px(px(24.))
        .py(px(48.))
        .child(div().mb(px(16.)).child(picture))
        .child(
            div()
                .text_subtitle(&style)
                .font_weight(FontWeight::BOLD)
                .text_color(color)
                .text_center()
                .child(title.into()),
        )
        .children(words)
}

/// Asks at the top of a page whether to turn something on, with what comes of it and one or two buttons. In a narrow window
/// the buttons go under the words.
pub fn offer(
    icon: Icon,
    question: impl Into<SharedString>,
    text: impl Into<SharedString>,
    buttons: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let words = div()
        .flex_1()
        .min_w_0()
        .child(div().text_strong(&style).child(question.into()))
        .child(div().text_body(&style).text_color(c.text_secondary).max_w(note_width(&style)).child(text.into()));
    let icon = icon.size(px(24.)).flex_none().text_color(c.accent_text);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_x(px(18.))
        .gap_y(px(12.))
        .p(px(16.))
        .rounded(style.metrics.card_radius)
        .bg(c.selected)
        .border_1()
        .border_color(c.selected_border)
        .child(
            div().flex_1().flex_basis(px(400.)).min_w_0().flex().items_center().gap(px(18.)).child(icon).child(words),
        )
        .child(div().flex().flex_none().gap(px(8.)).children(buttons))
}

/// A line in a card under the [`row`] that it belongs to, such as one of the things that the row is about.
pub fn row_within(
    title: impl Into<SharedString>,
    text: Option<SharedString>,
    actions: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let style = cx.style();
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_x(px(16.))
        .gap_y(px(8.))
        // As far in as the words of the row, which come after an icon.
        .pl(CARD_EDGE + px(38.))
        .pr(CARD_EDGE)
        .pb(px(10.))
        .child(
            div()
                .flex_1()
                .min_w(px(200.))
                .child(div().text_body(&style).line_clamp(2).child(title.into()))
                .children(text.map(|text| div().text_note(&style).child(text))),
        )
        .child(div().flex().flex_none().items_center().gap(px(8.)).children(actions))
}

/// A row in a card: something to recognise it by, a title, a text that may need several lines in a narrow window, and
/// what can be done with it. If that includes three dots, a right click on the row opens them too.
pub fn row(
    front: impl IntoElement,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    actions: Vec<AnyElement>,
    first: bool,
    cx: &App,
) -> Div {
    row_of(front, title.into(), text.into(), None, actions, first, cx)
}

/// Lets a [`row`] lead to the page or the dialog of what it is about, such as that of a calendar. All of it can be
/// clicked and an arrow says so, which is calmer than the same button again and again in a list. It is for a row with one
/// thing to do. `name` is what screen readers say.
pub fn leads_to(
    row: Div,
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    go: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    const GROUP: &str = "leads-to";
    let style = cx.style();
    let c = &style.colors;
    let radius = style.metrics.control_radius;
    let light = div()
        .id("light")
        .absolute()
        .inset(px(3.))
        .rounded(radius)
        .group_hover(GROUP, |this| this.bg(c.subtle_hover))
        .group_active(GROUP, |this| this.bg(c.subtle_pressed));
    row.relative()
        .child(Icon::ChevronRight.size(pt(14.)).flex_none().text_color(c.text_tertiary))
        .child(light)
        .id(id)
        .group(GROUP)
        .rounded(style.metrics.card_radius)
        .on_click(go)
        .as_button(name, cx)
}

/// What stands in front of a [`row`] that is about a thing and not about somebody. It is grey, so that a color, such as that
/// of a warning, says something.
pub fn row_icon(icon: Icon, cx: &App) -> Div {
    let color = cx.style().colors.text_secondary;
    div().flex().flex_none().justify_center().w(px(24.)).text_color(color).child(icon.size(px(20.)))
}

/// The same for a text that others have written and that can be of any length. Two lines of it are enough to recognise it.
pub fn short_row(
    front: impl IntoElement,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    actions: Vec<AnyElement>,
    first: bool,
    cx: &App,
) -> Div {
    row_of(front, title.into(), text.into(), Some(2), actions, first, cx)
}

fn row_of(
    front: impl IntoElement,
    title: SharedString,
    text: SharedString,
    lines: Option<usize>,
    actions: Vec<AnyElement>,
    first: bool,
    cx: &App,
) -> Div {
    let style = cx.style();
    // Without a text, the title stands in the middle.
    let text = (!text.is_empty()).then(|| {
        let text = div().text_note(&style).max_w(note_width(&style)).child(text);
        text.when_some(lines, |this, lines| this.line_clamp(lines).text_ellipsis())
    });
    let words = div()
        .relative()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(place(title.clone()))
        .child(div().text_body(&style).line_clamp(2).child(title))
        .children(text);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_x(px(16.))
        .gap_y(px(8.))
        .min_h(px(56.))
        .px(CARD_EDGE)
        .py(px(9.))
        .when(!first, |this| this.line_above(&style))
        // When there is no room for both, all that can be done goes under the words instead of squeezing them.
        .child(div().flex_1().min_w(px(230.)).flex().items_center().gap(px(14.)).child(front).child(words))
        .when(!actions.is_empty(), |this| {
            let actions = div().flex().flex_wrap().items_center().justify_end().gap(px(8.)).children(actions);
            this.child(actions.max_w_full())
        })
        .child(dots_for_right_click())
}
