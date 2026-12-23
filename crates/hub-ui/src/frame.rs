//! How a window is put together: a [`Toolbar`] that is its title bar at the same time, a pane that fills the rest, and
//! lists beside it that people can make wider.
//!
//! ```ignore
//! screen(Toolbar::new("Files").right(new_folder), body)
//! ```

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, CursorStyle, Div, DragMoveEvent, ElementId, Empty, FontWeight, Global, MouseButton,
    Pixels, Role, SharedString, Stateful, Window, WindowControlArea, WindowId, div, px,
};

use crate::{ActiveStyle, Icon, Platform, StyledText, window::window_buttons};

/// What the strip of icons takes away on the left of each window that has one.
#[derive(Default)]
struct Rails(HashMap<WindowId, Pixels>);

impl Global for Rails {}

/// Says that a window has a strip of icons on its left.
pub fn set_rail(width: Pixels, window: &Window, cx: &mut App) {
    cx.default_global::<Rails>().0.insert(window.window_handle().window_id(), width);
}

pub fn rail(window: &Window, cx: &App) -> Pixels {
    let id = window.window_handle().window_id();
    cx.try_global::<Rails>().and_then(|rails| rails.0.get(&id).copied()).unwrap_or_default()
}

/// The room that a page has from left to right.
pub fn page_width(window: &Window, cx: &App) -> Pixels {
    window.viewport_size().width - rail(window, cx)
}

/// The top of a page. It moves the window, and has the tools of the page and the buttons of the window in it.
#[derive(IntoElement, Default)]
pub struct Toolbar {
    lead: Option<AnyElement>,
    title: SharedString,
    detail: Option<SharedString>,
    left: Vec<AnyElement>,
    right: Vec<AnyElement>,
    bare: bool,
    inner: bool,
}

impl Toolbar {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), ..Self::default() }
    }

    /// Before the title, such as the face of somebody.
    pub fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    /// Quieter words after the title.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// A tool next to the title.
    pub fn left(mut self, tool: impl IntoElement) -> Self {
        self.left.push(tool.into_any_element());
        self
    }

    /// A tool at the other end.
    pub fn right(mut self, tool: impl IntoElement) -> Self {
        self.right.push(tool.into_any_element());
        self
    }

    /// Beside a list that reaches up to the top of the window, with a [`side_title`] of its own.
    pub fn inner(mut self) -> Self {
        self.inner = true;
        self
    }

    /// Without a line under it, for a page that goes on behind it.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }
}

impl RenderOnce for Toolbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let active = window.is_window_active();
        let edge = if self.inner { px(16.) } else { edge(window, cx) };
        // Tools are not for moving the window. Without this Windows would take every click on them for that.
        let tools = |tools: Vec<AnyElement>| tools.into_iter().map(|tool| div().flex_none().occlude().child(tool));
        div()
            .id("title-bar")
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .h(style.metrics.title_bar_height)
            .when(!self.bare, |this| this.border_b_1().border_color(c.divider))
            .child(drag_area())
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.))
                    .pl(edge)
                    .pr(px(8.))
                    .children(self.lead)
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .min_w_0()
                            .gap(px(8.))
                            .pr(px(8.))
                            .child(
                                div()
                                    .text_subtitle(&style)
                                    .truncate()
                                    .when(!active, |this| this.text_color(c.text_secondary))
                                    .child(self.title),
                            )
                            .children(self.detail.map(|detail| {
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_caption(&style)
                                    .text_color(c.text_tertiary)
                                    .child(detail)
                            })),
                    )
                    .children(tools(self.left))
                    .child(div().flex_1())
                    .children(tools(self.right)),
            )
            .when(style.platform != Platform::MacOs, |this| this.child(window_buttons(&style, window)))
    }
}

/// A place to go in the list beside a page. `count` says how much is there.
pub fn side_item(
    id: impl Into<ElementId>,
    icon: Icon,
    name: impl Into<SharedString>,
    count: Option<SharedString>,
    is_here: bool,
    cx: &App,
) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let name = name.into();
    div()
        .id(id)
        .role(Role::Tab)
        .aria_label(name.clone())
        .aria_selected(is_here)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(9.))
        .h(px(30.))
        .px(px(10.))
        .rounded(style.metrics.control_radius)
        .text_body(&style)
        .map(|this| match is_here {
            true => this.bg(c.subtle_pressed).font_weight(FontWeight::MEDIUM),
            false => this.text_color(c.text_secondary).hover(|this| this.bg(c.subtle_hover)),
        })
        .when(is_here, |this| {
            this.child(div().absolute().left_0().top(px(8.)).bottom(px(8.)).w(px(3.)).rounded_full().bg(c.accent))
        })
        .child(icon.size(px(16.)).flex_none().text_color(if is_here { c.accent_text } else { c.text_secondary }))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .children(count.map(|count| div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(count)))
}

/// Quiet words over some of the places in the list beside a page.
pub fn side_heading(words: impl Into<SharedString>, cx: &App) -> Div {
    let style = cx.style();
    div()
        .flex_none()
        .px(px(10.))
        .pt(px(14.))
        .pb(px(4.))
        .text_caption(&style)
        .text_color(style.colors.text_tertiary)
        .child(words.into())
}

/// How far from the left the title bar can begin to say something.
fn edge(window: &Window, cx: &App) -> Pixels {
    // The traffic lights of macOS stand over the strip of icons, and a bit further.
    match (cx.style().platform, rail(window, cx) > px(0.)) {
        (Platform::MacOs, true) => px(30.),
        (Platform::MacOs, false) => px(84.),
        _ => px(16.),
    }
}

/// The top of a list that reaches up to the top of the window. It moves the window like the rest of the title bar.
pub fn side_title(title: impl Into<SharedString>, tools: impl IntoElement, window: &Window, cx: &App) -> Div {
    let style = cx.style();
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .w_full()
        .h(style.metrics.title_bar_height)
        .pl(edge(window, cx))
        .pr(px(8.))
        .child(drag_area())
        .child(div().relative().flex_1().min_w_0().truncate().text_subtitle(&style).child(title.into()))
        .child(div().relative().flex_none().occlude().child(tools))
}

/// Moves the window. Lies under what is on the title bar.
pub fn drag_area() -> impl IntoElement {
    div()
        .id("title-bar-drag")
        .absolute()
        .inset_0()
        .window_control_area(WindowControlArea::Drag)
        // Windows moves the window by itself. The others want to be asked.
        .when(!cfg!(target_os = "windows"), |this| {
            this.on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
        })
}

/// A page: its tools at the top, and under them what it is about, from edge to edge.
pub fn screen(toolbar: Toolbar, body: impl IntoElement, cx: &App) -> Div {
    let style = cx.style();
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(style.colors.pane)
        .child(toolbar)
        .child(div().flex().flex_1().min_h_0().w_full().child(body))
}

/// A line at the bottom that says how much there is, or what just happened.
pub fn status_bar(cx: &App) -> Div {
    let style = cx.style();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(14.))
        .w_full()
        .h(px(26.))
        .px(px(14.))
        .border_t_1()
        .border_color(style.colors.divider)
        .bg(style.colors.side)
        .text_caption(&style)
        .text_color(style.colors.text_tertiary)
}

/// Where a list stands beside a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
}

/// How wide people made the lists, by name. The same in every window, and remembered with [`side_widths`].
#[derive(Default)]
struct Sides(HashMap<&'static str, f32>);

impl Global for Sides {}

struct SideDrag(&'static str);

/// How wide the lists are, to remember it.
pub fn side_widths(cx: &App) -> HashMap<String, f32> {
    let sides = cx.try_global::<Sides>().map(|sides| &sides.0);
    sides.into_iter().flatten().map(|(name, width)| ((*name).to_owned(), *width)).collect()
}

/// What [`side_widths`] said before.
#[derive(Default)]
pub struct KnownSides(pub HashMap<String, f32>);

impl Global for KnownSides {}

pub fn side_width(name: &'static str, usual: f32, cx: &App) -> f32 {
    let now = cx.try_global::<Sides>().and_then(|sides| sides.0.get(name).copied());
    now.or_else(|| cx.try_global::<KnownSides>()?.0.get(name).copied()).unwrap_or(usual)
}

/// A list beside a page. People can drag its edge.
pub fn side(name: &'static str, edge: Edge, usual: f32, content: impl IntoElement, cx: &App) -> impl IntoElement {
    let style = cx.style();
    let c = &style.colors;
    let width = side_width(name, usual, cx);
    let (least, most) = (usual * 0.7, usual * 1.9);
    let handle = div()
        .id(name)
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(7.))
        .map(|this| if edge == Edge::Left { this.right(px(-3.)) } else { this.left(px(-3.)) })
        .cursor(CursorStyle::ResizeLeftRight)
        .occlude()
        .child(div().h_full().w(px(1.)).mx(px(3.)))
        .hover(|this| this.bg(c.accent.opacity(0.35)))
        .on_drag(SideDrag(name), |_, _, _, cx| cx.new(|_| Empty))
        .on_drag_move(move |event: &DragMoveEvent<SideDrag>, window, cx| {
            if event.drag(cx).0 != name {
                return;
            }
            // The handle stays under the pointer, so what counts is how far away from its middle that is.
            let away = event.event.position.x - event.bounds.center().x;
            let away = if edge == Edge::Left { away } else { -away };
            let wanted = (side_width(name, usual, cx) + away.as_f32()).clamp(least, most);
            cx.default_global::<Sides>().0.insert(name, wanted);
            window.refresh();
        })
        .on_click(move |event, window, cx| {
            if event.click_count() == 2 {
                cx.default_global::<Sides>().0.insert(name, usual);
                window.refresh();
            }
        });
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h_full()
        .bg(c.side)
        .border_color(c.divider)
        .map(|this| if edge == Edge::Left { this.border_r_1() } else { this.border_l_1() })
        .child(content)
        .child(handle)
}

/// So that views can be shown while something is dragged.
impl Render for SideDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}
