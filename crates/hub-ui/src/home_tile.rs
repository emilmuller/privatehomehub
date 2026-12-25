//! What a tile on Home is made of. Each part of the app draws its own, in as much room as there is, and all of them have
//! the same edges, names and large numbers.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, ElementId, Pixels, Role, SharedString, Size, Window, div, px, size};

use crate::{ActiveStyle, Icon, StyledText, button::OnClick, focus::KeyboardFocus, high};

/// The corners of a tile.
pub const TILE_RADIUS: Pixels = px(22.);
/// From its edges to what is in it.
const ASIDE: Pixels = px(16.);
const ABOVE: Pixels = px(13.);

/// All of a tile leads somewhere, and lights up under the pointer. What is in it can still have buttons of its own.
#[derive(IntoElement)]
pub struct HomeTile {
    id: ElementId,
    name: SharedString,
    children: Vec<AnyElement>,
    on_click: OnClick,
}

impl HomeTile {
    /// `name` is what a screen reader says.
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), name: name.into(), children: Vec::new(), on_click: Rc::new(on_click) }
    }

    /// How much of a tile is for what it shows.
    pub fn inside(room: Size<Pixels>) -> Size<Pixels> {
        size(room.width - ASIDE * 2., room.height - ABOVE * 2.)
    }

    /// Whether it is as high as two tiles or more, with room for a name above what it shows.
    pub fn is_tall(room: Size<Pixels>) -> bool {
        room.height >= high(170.)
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
        let c = &style.colors;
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
            .rounded(TILE_RADIUS)
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .track_focus(&focus.handle)
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .children(self.children)
            .children(focus.ring(TILE_RADIUS, &style))
    }
}

/// The name of a tall tile, above what it shows. `more` stands at the end of the line.
pub fn tile_name(icon: Icon, name: impl Into<SharedString>, more: Option<AnyElement>, cx: &App) -> Div {
    let style = cx.style();
    let name = div().text_strong(&style).text_color(style.colors.text_secondary).truncate().child(name.into());
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(TILE_NAME)
        .mb(px(8.))
        .child(icon.size(px(18.)).painted())
        .child(div().flex_1().min_w_0().child(name))
        .children(more)
}

/// How high [`tile_name`] is. There are 8 pixels below it.
pub const TILE_NAME: Pixels = px(20.);

/// A large number with a line of words below it, and a picture at the end. In the middle of a low tile.
pub fn tile_figure(
    figure: impl Into<SharedString>,
    words: impl Into<SharedString>,
    picture: impl IntoElement,
    cx: &App,
) -> Div {
    let style = cx.style();
    let words = div().text_caption(&style).line_clamp(2).text_ellipsis().child(words.into());
    let said = div().flex_1().min_w_0().child(large_number(figure, px(30.), cx)).child(words);
    div().size_full().flex().items_center().gap(px(12.)).child(said).child(picture)
}

/// A number that is what a tile is about, such as how warm it is.
pub fn large_number(figure: impl Into<SharedString>, letters: Pixels, cx: &App) -> Div {
    // The line would be higher than the digits need, and they are all that is ever in it.
    div().flex_none().heading(&cx.style(), letters).line_height(letters * 1.12).child(figure.into())
}

/// What is the matter, with a picture before it and a sentence below it. In the middle of a tile with this much `room`.
pub fn tile_message(
    picture: impl IntoElement,
    title: impl Into<SharedString>,
    words: impl Into<SharedString>,
    room: Size<Pixels>,
    cx: &App,
) -> Div {
    let style = cx.style();
    let words = words.into();
    let title = div().text_strong(&style).line_height(high(18.)).line_clamp(2).text_ellipsis().child(title.into());
    let words = (!words.is_empty()).then(|| {
        let words = div().line_clamp(2).text_ellipsis().child(words);
        // In a small tile there is room for two lines of each then.
        if room.width < px(320.) { words.text_caption(&style) } else { words.text_note(&style) }
    });
    let said = div().flex_1().min_w_0().child(title).children(words);
    div().size_full().flex().items_center().gap(px(12.)).child(picture).child(said)
}
