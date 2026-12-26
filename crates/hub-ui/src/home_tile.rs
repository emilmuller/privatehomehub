//! What a pane on Home is made of, like a widget on a Mac. Each part of the app draws its own, and all of them have the same
//! edges, names, rows and large numbers. On a photo everything on them is white, as on clear glass there.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Hsla, Pixels, Role, SharedString, Size, Window, div, px, size,
};

use crate::{ActiveStyle, Icon, StyledText, button::OnClick, focus::KeyboardFocus, high, icon::SizedIcon};

/// The corners of a pane.
pub const TILE_RADIUS: Pixels = px(22.);
/// From its edges to what is in it.
const ASIDE: Pixels = px(18.);
const ABOVE: Pixels = px(16.);
/// Below its name.
const UNDER_NAME: Pixels = px(8.);

/// All of a pane leads somewhere. What is in it can still have rows and buttons of its own.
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

    /// How much of a pane is for what it shows below its name.
    pub fn inside(room: Size<Pixels>) -> Size<Pixels> {
        size(room.width - ASIDE * 2., room.height - ABOVE * 2. - high(TILE_NAME) - UNDER_NAME)
    }

    /// How many rows fit below its name that are this high.
    pub fn rows(room: Size<Pixels>, row: Pixels) -> usize {
        ((Self::inside(room).height + px(1.)) / row).floor().max(1.) as usize
    }

    /// The same for one without a name, because what it shows says enough.
    pub fn rows_alone(room: Size<Pixels>, row: Pixels) -> usize {
        ((room.height - ABOVE * 2. + px(1.)) / row).floor().max(1.) as usize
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

/// A large number with a line or two of words below it, at the bottom of a pane, and its picture above.
pub fn tile_figure(
    picture: impl IntoElement,
    figure: impl Into<SharedString>,
    words: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let words = div().text_caption(&cx.style()).line_clamp(2).text_ellipsis().child(words.into());
    let picture = div().flex().flex_1().min_h_0().child(picture);
    div().flex().flex_col().flex_1().min_h_0().child(picture).child(large_number(figure, px(36.), cx)).child(words)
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
    let (style, words) = (cx.style(), words.into());
    let title = div().truncate().text_strong(&style).child(title.into());
    let words = (!words.is_empty()).then(|| div().truncate().text_caption(&style).text_color(color).child(words));
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .child(tile_picture(picture))
        .child(div().flex_1().min_w_0().child(title).children(words))
        .children(end)
}

/// The picture of something in a pane. On a photo it is white, so that the glass stays calm, and in its own colors
/// elsewhere.
pub fn tile_icon(icon: Icon, size: Pixels, cx: &App) -> SizedIcon {
    let style = cx.style();
    if style.on_photo { icon.size(size).text_color(style.colors.text) } else { icon.size(size).painted() }
}

/// Room for a picture, so that everything beside pictures of any shape begins at the same place.
pub fn tile_picture(picture: impl IntoElement) -> Div {
    div().flex().flex_none().size(px(28.)).items_center().justify_center().child(picture)
}
