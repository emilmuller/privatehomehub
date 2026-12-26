//! How a window is put together: a [`Toolbar`] that is its title bar at the same time, a pane that fills the rest, and
//! lists beside it that people can make wider.
//!
//! ```ignore
//! screen(Toolbar::new("Files").right(new_folder), body)
//! ```

use std::{collections::HashMap, rc::Rc};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Div, ElementId, FontWeight, Global, KeyDownEvent, MouseButton, Pixels, Point,
    Role, SharedString, Stateful, Window, WindowControlArea, WindowId, div, linear_color_stop, linear_gradient, point,
    px, relative, size,
};

use crate::{
    ActiveStyle, Icon, Platform, Reachable, Sign, StyledText,
    arranged::{self, WithBeside, called_here, width_beside},
    button::{Button, OnClick},
    drawer::{self, WhereButton, list_folds},
    high,
    icon::SizedIcon,
    logo,
    pull::pull_edge,
    wide,
    window::window_buttons,
    window_glass::{self, page_fill},
};

/// What a window has around its page.
#[derive(Default, Clone, Copy)]
struct Around {
    /// How high the row of tabs is. It is the title bar then, with the buttons of the window.
    strip: Pixels,
    /// What a list on the left takes that stays while pages change, at the usual text size.
    rail: f32,
    has_menu: bool,
}

impl Around {
    fn rail(&self) -> Pixels {
        wide(self.rail)
    }
}

#[derive(Default)]
struct Windows(HashMap<WindowId, Around>);

/// What the windows show, for their corners.
#[derive(Default)]
struct Corners(HashMap<WindowId, Sign>);

impl Global for Corners {}

/// Puts a sign on the button in the corner of a window, instead of the one of the app.
pub fn set_corner(sign: Sign, window: &Window, cx: &mut App) {
    cx.default_global::<Corners>().0.insert(window.window_handle().window_id(), sign);
}

impl Global for Windows {}

fn around(window: &Window, cx: &App) -> Around {
    let id = window.window_handle().window_id();
    cx.try_global::<Windows>().and_then(|windows| windows.0.get(&id).copied()).unwrap_or_default()
}

fn change_around(window: &Window, cx: &mut App, change: impl FnOnce(&mut Around)) {
    change(cx.default_global::<Windows>().0.entry(window.window_handle().window_id()).or_default());
}

/// Says that a window has a row of tabs at the top, or none with a height of 0.
pub fn set_strip(height: Pixels, window: &Window, cx: &mut App) {
    change_around(window, cx, |around| around.strip = height);
}

/// Says that the page in a window has a list on its left that is not part of it. It gets wider with larger text, as
/// [`wide`] says.
pub fn set_rail(usual: f32, window: &Window, cx: &mut App) {
    change_around(window, cx, |around| around.rail = usual);
}

/// Forgets a window that is closed.
pub fn forget_window(window: WindowId, cx: &mut App) {
    cx.default_global::<Windows>().0.remove(&window);
    cx.default_global::<Corners>().0.remove(&window);
    crate::window_icon::forget(window, cx);
    arranged::forget(window, cx);
    drawer::forget(window, cx);
    window_glass::forget(window, cx);
}

/// What the button in the corner of the windows does. The app sets it.
pub struct WindowMenu(pub fn(Point<Pixels>, &mut Window, &mut App));

impl Global for WindowMenu {}

/// Gives a window the button with the menu of the app.
pub fn show_window_menu(window: &Window, cx: &mut App) {
    change_around(window, cx, |around| around.has_menu = true);
}

fn open_window_menu(window: &Window, cx: &App) -> Option<impl Fn(&ClickEvent, &mut Window, &mut App) + use<>> {
    let menu = cx.try_global::<WindowMenu>().filter(|_| around(window, cx).has_menu)?.0;
    Some(move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
        menu(event.position() + point(px(-12.), px(16.)), window, cx);
    })
}

/// The button with the menu of the app, for a window with tabs. Those have their icons at the left, where the one of the
/// window would be, so the menu is behind an arrow after them.
pub fn window_menu_arrow(window: &Window, cx: &App) -> Option<Button> {
    Some(Button::icon_only("window-menu", Icon::ChevronDown, "Menu").on_click(open_window_menu(window, cx)?))
}

/// The button with the menu of the app, for the corner of a window without tabs.
pub fn window_menu_button(window: &Window, cx: &App) -> Option<AnyElement> {
    let open = open_window_menu(window, cx)?;
    let corner = cx.try_global::<Corners>().and_then(|corners| corners.0.get(&window.window_handle().window_id()));
    let style = cx.style();
    let c = &style.colors;
    let button = div()
        .id("window-menu")
        .role(Role::Button)
        .aria_label("Menu")
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(30.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .active(|this| this.bg(c.subtle_pressed))
        .on_click(open)
        .child(match corner {
            Some(sign) => sign.size(px(20.)),
            None => logo(px(20.)).into_any_element(),
        });
    Some(button.into_any_element())
}

/// Whether the button in the corner shows what is in the window, and not the app.
fn has_sign(window: &Window, cx: &App) -> bool {
    cx.try_global::<Corners>().is_some_and(|corners| corners.0.contains_key(&window.window_handle().window_id()))
}

/// Whether the page is right under the edge of the window, and so has its buttons.
pub(crate) fn is_at_top(window: &Window, cx: &App) -> bool {
    around(window, cx).strip <= px(0.)
}

/// The room that a page has from left to right, below its toolbar.
pub fn page_width(window: &Window, cx: &App) -> Pixels {
    let whole = whole_page_width(window, cx);
    whole - width_beside(whole, window, cx) - AROUND_PAGE * 2.
}

/// The same with what is beside it and around it, see [`Arranged`](crate::Arranged).
pub(crate) fn whole_page_width(window: &Window, cx: &App) -> Pixels {
    window.viewport_size().width - around(window, cx).rail()
}

/// Where the page is in its window, with its toolbar and with what is around it.
pub fn page_bounds(window: &Window, cx: &App) -> Bounds<Pixels> {
    let around = around(window, cx);
    let (strip, rail) = (around.strip, around.rail());
    let whole = window.viewport_size();
    Bounds { origin: point(rail, strip), size: size(whole.width - rail, whole.height - strip) }
}

/// A toolbar with less room than this has its quieter words under the title and not after it.
const ROOM_FOR_ONE_LINE: f32 = 560.;
/// About what the list takes that is beside an inner toolbar.
const LIST: f32 = 280.;
/// A list that hangs under its name is a little wider than most are beside a page.
const LEAST_UNDER_NAME: f32 = 250.;

/// The top of a page. It moves the window, and has the tools of the page and the buttons of the window in it.
#[derive(IntoElement, Default)]
pub struct Toolbar {
    sign: Option<AnyElement>,
    lead: Option<AnyElement>,
    title: SharedString,
    detail: Option<SharedString>,
    left: Vec<AnyElement>,
    middle: Option<AnyElement>,
    right: Vec<AnyElement>,
    inner: bool,
    opens_list: bool,
    places: Option<SharedString>,
    on_title: Option<(SharedString, OnClick)>,
}

impl Toolbar {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), ..Self::default() }
    }

    /// What the page is about, such as the face of somebody, before the title. It is left out where the corner of the
    /// window shows the same.
    pub fn sign(mut self, sign: impl IntoElement) -> Self {
        self.sign = Some(sign.into_any_element());
        self
    }

    /// The title opens more about what the page is about. `name` says what, for the pointer and for a screen reader.
    pub fn on_title(
        mut self,
        name: impl Into<SharedString>,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_title = Some((name.into(), Rc::new(listener)));
        self
    }

    /// The name of what this is in, before the title and like the path of a folder: `Albums › Summer`. A click leads
    /// there. A window has no button that leads back.
    pub fn inside(
        self,
        name: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.lead(Above { name: name.into(), on_click: Rc::new(on_click) })
    }

    /// Before the title, such as a button that leads back.
    pub fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    /// Quieter words after the title.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into()).filter(|detail: &SharedString| !detail.is_empty());
        self
    }

    /// A tool next to the title.
    pub fn left(mut self, tool: impl IntoElement) -> Self {
        self.left.push(tool.into_any_element());
        self
    }

    /// In the middle of the window. It gets narrower and makes room when what is at both ends needs it.
    pub fn middle(mut self, tool: impl IntoElement) -> Self {
        self.middle = Some(tool.into_any_element());
        self
    }

    /// A tool at the other end.
    pub fn right(mut self, tool: impl IntoElement) -> Self {
        self.right.push(tool.into_any_element());
        self
    }

    /// Beside a list that reaches up to the top of the window, with a [`side_title`] of its own. In a narrow window the
    /// title is a button that opens that list, unless there is something else before the title.
    pub fn inner(mut self) -> Self {
        self.inner = true;
        self
    }

    /// The title always opens the list, see [`Side::under_title`].
    pub fn opens_list(mut self) -> Self {
        self.opens_list = true;
        self
    }

    /// What the list beside it has in it, such as “Letters”. For a page without a title, or with one that says nothing
    /// about the list: this is what the button is called then.
    pub fn places(mut self, name: impl Into<SharedString>) -> Self {
        self.places = Some(name.into());
        self
    }
}

/// A step of the path to a page, see [`Toolbar::inside`].
#[derive(IntoElement)]
struct Above {
    name: SharedString,
    on_click: OnClick,
}

impl RenderOnce for Above {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let on_click = self.on_click;
        let name = div()
            .id("above")
            .role(Role::Link)
            .aria_label(self.name.clone())
            .occlude()
            .px(px(6.))
            .py(px(3.))
            .ml(px(-6.))
            .rounded(style.metrics.control_radius)
            .text_subtitle(&style)
            .text_color(c.text_secondary)
            .hover(|this| this.bg(c.subtle_hover).text_color(c.text))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .reachable(cx)
            .child(self.name);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .child(name)
            .child(Icon::ChevronRight.size(px(14.)).text_color(c.text_tertiary))
    }
}

impl RenderOnce for Toolbar {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.title = called_here(self.title, window, cx);
        self.places = self.places.map(|places| called_here(places, window, cx));
        let style = cx.style();
        let c = &style.colors;
        let active = window.is_window_active();
        // Its list opens from the title then, and nothing is left of it.
        let folds = self.opens_list || (self.inner && list_folds(window, cx));
        // Before a path it is there as well, and a title makes way for a button that leads back.
        let (places, lead) = (self.places.filter(|_| folds), self.lead);
        let is_place = folds && lead.is_none() && !self.title.is_empty();
        let name = places.clone().or_else(|| is_place.then(|| self.title.clone())).filter(|_| lead.is_none());
        let before = places.filter(|_| lead.is_some()).map(WhereButton);
        let has_title = name.is_some() || !self.title.is_empty() || self.detail.is_some() || self.sign.is_some();
        let inner = self.inner && !folds;
        let edge = if inner { px(16.) } else { edge(window, cx) };
        let at_top = is_at_top(window, cx);
        let room = page_width(window, cx) - px(if inner { LIST } else { 0. });
        let is_stacked = self.detail.is_some() && name.is_none() && room < px(ROOM_FOR_ONE_LINE);
        let menu = window_menu_button(window, cx).filter(|_| at_top && !inner && around(window, cx).rail <= 0.);
        let sign = self.sign.filter(|_| menu.is_none() || !has_sign(window, cx));
        // In a narrow window a name that opens the list needs all of the room.
        let is_told = name.is_none() || room >= px(ROOM_FOR_ONE_LINE);
        let detail = self.detail.filter(|_| is_told).map(|detail| {
            div()
                .min_w_0()
                .truncate()
                // These quieter words make room before the title does.
                .map(|mut this| {
                    this.style().flex_shrink = Some(1000.);
                    this
                })
                .text_caption(&style)
                .text_color(c.text_tertiary)
                .child(detail)
        });
        // Without a title the quieter words are in the middle, not on its line.
        let title = match name {
            Some(name) => Some(WhereButton(name).into_any_element()),
            None => Some(self.title).filter(|title| !title.is_empty()).map(|title| {
                div()
                    .text_subtitle(&style)
                    .truncate()
                    .when(!active, |this| this.text_color(c.text_secondary))
                    .child(title)
                    .into_any_element()
            }),
        };
        let title = div()
            .flex()
            .min_w_0()
            .map(|this| match is_stacked {
                true => this.flex_col(),
                false => this.items_baseline().gap(px(8.)),
            })
            .children(title)
            .children(detail);
        let title = match self.on_title {
            Some((name, on_click)) => div()
                .id("title")
                .role(Role::Button)
                .aria_label(name.clone())
                .occlude()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .px(px(6.))
                .py(px(3.))
                .mx(px(-6.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .reachable(cx)
                .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                .on_click(move |event, window, cx| on_click(event, window, cx))
                .children(sign)
                .child(title)
                .into_any_element(),
            None => div().flex().min_w_0().items_center().gap(px(6.)).children(sign).child(title).into_any_element(),
        };
        // Tools are not for moving the window. Without this Windows would take every click on them for that.
        let tools = |tools: Vec<AnyElement>| tools.into_iter().map(|tool| div().flex_none().occlude().child(tool));
        let has_buttons = at_top && style.platform != Platform::MacOs;
        let buttons = has_buttons.then(|| window_buttons(&style, window));
        let lead = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .pl(edge)
            .children(menu)
            .children(before)
            .children(lead)
            // Something else can be in its place, such as a path.
            .children(has_title.then(|| div().flex().min_w_0().pr(px(8.)).child(title)))
            .children(tools(self.left));
        let right = tools(self.right);
        let bar = div()
            .id("title-bar")
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .h(style.metrics.title_bar_height)
            .child(drag_area());
        match self.middle {
            // What is at both ends takes the same room, as long as there is enough for it.
            Some(middle) => {
                let side = |this: Div| {
                    let mut this = this.flex_1();
                    this.style().flex_basis = Some(px(0.).into());
                    this.style().min_size.width = Some(gpui_kit::Length::Auto);
                    this
                };
                bar.child(side(lead).pr(px(12.)))
                    .child(div().relative().flex().flex_initial().min_w_0().items_center().occlude().child(middle))
                    .child(
                        side(div())
                            .relative()
                            .flex()
                            .justify_end()
                            .child(div().flex().items_center().gap(px(6.)).pl(px(12.)).pr(px(8.)).children(right))
                            .children(buttons),
                    )
            }
            None => bar.child(lead.pr(px(8.)).child(div().flex_1()).children(right)).children(buttons),
        }
    }
}

/// Makes a row of a list into one that leads somewhere, such as to another page. Where somebody is looks the same in every
/// list. In one where people select something, [`ListKeys::row`](crate::ListKeys::row) does this instead.
pub fn to_go_to(row: Stateful<Div>, is_here: bool, cx: &App) -> Stateful<Div> {
    marked(row, is_here, cx).reachable(cx).on_key_down(up_and_down)
}

/// How a row looks where somebody is, and everywhere else.
pub(crate) fn marked(row: Stateful<Div>, is_here: bool, cx: &App) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let side = relative(0.27);
    let mark = || div().absolute().left_0().top(side).bottom(side).w(px(3.)).rounded_full().bg(c.accent);
    row.relative().rounded(style.metrics.control_radius).map(|this| match is_here {
        true => this.bg(c.subtle_pressed).child(mark()),
        false => this.hover(|this| this.bg(c.subtle_hover)).active(|this| this.bg(c.subtle_pressed)),
    })
}

/// Goes from one row of a list to the next with the arrow keys, when every row is [`Reachable`].
pub fn up_and_down(event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    if event.keystroke.modifiers.modified() {
        return;
    }
    match event.keystroke.key.as_str() {
        "up" => window.focus_prev(cx),
        "down" => window.focus_next(cx),
        _ => return,
    }
    cx.stop_propagation();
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
    side_item_with(id, side_icon(icon, is_here, cx), name, count, is_here, cx)
}

/// An icon in front of the name of such a row.
pub fn side_icon(icon: Icon, is_here: bool, cx: &App) -> SizedIcon {
    let c = &cx.style().colors;
    icon.size(wide(16.)).flex_none().text_color(if is_here { c.accent_text } else { c.text_secondary })
}

/// The same with anything of 16 pixels in front of the name, such as the icon of a folder.
pub fn side_item_with(
    id: impl Into<ElementId>,
    front: impl IntoElement,
    name: impl Into<SharedString>,
    count: Option<SharedString>,
    is_here: bool,
    cx: &App,
) -> Stateful<Div> {
    to_go_to(item(id, front, name, count, is_here, cx).role(Role::Tab), is_here, cx)
}

/// What is in such a row.
pub(crate) fn item(
    id: impl Into<ElementId>,
    front: impl IntoElement,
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
        .aria_label(name.clone())
        .aria_selected(is_here)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(9.))
        .h(high(30.))
        .px(px(10.))
        .text_body(&style)
        .map(|this| match is_here {
            true => this.font_weight(FontWeight::MEDIUM),
            false => this.text_color(c.text_secondary),
        })
        .child(front)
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
    let around = around(window, cx);
    let at_top = around.strip <= px(0.);
    match cx.style().platform {
        // The traffic lights of macOS stand here.
        Platform::MacOs if at_top && around.rail <= 0. => px(84.),
        // The button in the corner has room of its own around it.
        _ if at_top && around.has_menu && around.rail <= 0. => px(9.),
        _ => px(16.),
    }
}

/// The top of a list that reaches up to the top of the window. It moves the window like the rest of the title bar.
pub fn side_title(title: impl Into<SharedString>, tools: impl IntoElement, window: &Window, cx: &App) -> Div {
    let style = cx.style();
    let title = called_here(title.into(), window, cx);
    // The list hangs under its name then, which is on the title bar.
    if list_folds(window, cx) {
        let title = div().flex_1().min_w_0().truncate().text_caption(&style).child(title);
        let title = title.text_color(style.colors.text_tertiary);
        return div().flex().flex_none().items_center().h(high(40.)).pl(px(18.)).pr(px(8.)).child(title).child(tools);
    }
    let menu = window_menu_button(window, cx).filter(|_| is_at_top(window, cx));
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .w_full()
        .h(style.metrics.title_bar_height)
        .pl(edge(window, cx))
        .pr(px(8.))
        .child(drag_area())
        .children(menu)
        .child(div().relative().flex_1().min_w_0().truncate().text_subtitle(&style).child(title))
        .child(div().relative().flex_none().occlude().child(tools))
}

/// The top of a second list between the first one and the page, such as the messages of a mailbox.
pub fn list_title(title: impl Into<SharedString>, tools: impl IntoElement, cx: &App) -> Div {
    let style = cx.style();
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .h(style.metrics.title_bar_height)
        .pl(px(16.))
        .pr(px(10.))
        .child(drag_area())
        .child(div().relative().flex_1().min_w_0().truncate().text_subtitle(&style).child(title.into()))
        .child(div().relative().flex().items_center().gap(px(4.)).occlude().child(tools))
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

/// How much of the glass of its window is around a page, and how round its corners are. That goes with the corners of the
/// window, which are this much further out.
pub(crate) const AROUND_PAGE: Pixels = px(8.);
pub const PAGE_RADIUS: Pixels = px(12.);

/// A page: its tools at the top, right on the glass of the window, and under them what it is about, on a calmer place.
pub fn screen(toolbar: Toolbar, body: impl IntoElement, _: &App) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(toolbar)
        .child(div().flex().flex_1().min_h_0().w_full().child(WithBeside(on_page(body).into_any_element())))
}

/// Puts something on the calmer place that a page is, with a little of the window around it, see [`page_fill`].
pub fn on_page(content: impl IntoElement) -> Div {
    let content = div().relative().size_full().overflow_hidden().child(content);
    let page = div().relative().size_full().child(page_fill(PAGE_RADIUS)).child(content);
    div().size_full().px(AROUND_PAGE).pb(AROUND_PAGE).child(page)
}

/// The same for a page that goes on behind its tools, up to the top of the window, such as a map. It fades there, so that
/// they are easy to read.
pub fn screen_behind(toolbar: Toolbar, body: impl IntoElement, cx: &App) -> Div {
    let style = cx.style();
    let pane = style.colors.pane;
    let veil =
        linear_gradient(180., linear_color_stop(pane.opacity(0.88), 0.), linear_color_stop(pane.opacity(0.), 1.));
    let at_top = || div().absolute().top_0().left_0().right_0();
    div()
        .relative()
        .size_full()
        .bg(pane)
        .child(div().flex().size_full().child(WithBeside(body.into_any_element())))
        .child(at_top().h(style.metrics.title_bar_height * 1.6).bg(veil))
        .child(at_top().child(toolbar))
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
        .h(high(26.))
        .px(px(14.))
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

/// How wide the lists are, to remember it.
pub fn side_widths(cx: &App) -> HashMap<String, f32> {
    let sides = cx.try_global::<Sides>().map(|sides| &sides.0);
    sides.into_iter().flatten().map(|(name, width)| ((*name).to_owned(), *width)).collect()
}

/// What [`side_widths`] said before.
#[derive(Default)]
pub struct KnownSides(pub HashMap<String, f32>);

impl Global for KnownSides {}

/// How wide this list is: as somebody made it, or as wide as the text size needs it.
pub fn side_width(name: &'static str, usual: f32, cx: &App) -> f32 {
    let now = cx.try_global::<Sides>().and_then(|sides| sides.0.get(name).copied());
    now.or_else(|| cx.try_global::<KnownSides>()?.0.get(name).copied()).unwrap_or_else(|| wide(usual).into())
}

/// A list beside a page. It stands right on the glass of the window, like the tools above the page. People can pull its
/// edge, see [`Side::lay`].
pub fn side(name: &'static str, edge: Edge, usual: f32, content: impl IntoElement, _: &App) -> Side {
    Side { name, edge, usual, content: content.into_any_element(), under_title: false, is_page: false }
}

#[derive(IntoElement)]
pub struct Side {
    name: &'static str,
    edge: Edge,
    usual: f32,
    content: AnyElement,
    under_title: bool,
    is_page: bool,
}

impl Side {
    /// For a list that is something to read itself, such as the letters of a mailbox. It lies on a page of its own, below
    /// its [title](list_title).
    pub fn is_page(self) -> Self {
        Self { is_page: true, ..self }
    }

    /// For a list that people seldom need. It leaves all of the room to the page and opens under its title like a menu, in
    /// a wide window as well. The page has a [`Toolbar`] that [opens it](Toolbar::opens_list).
    pub fn under_title(self) -> Self {
        Self { under_title: true, ..self }
    }

    pub(crate) fn is_under_title(&self, window: &Window, cx: &App) -> bool {
        self.edge == Edge::Left && (self.under_title || list_folds(window, cx))
    }

    /// Puts it beside `page`, which gets the rest of the room.
    pub fn lay(self, page: impl IntoElement, cx: &App) -> Div {
        let Self { name, edge, usual, .. } = self;
        let width = side_width(name, usual, cx);
        let usual = f32::from(wide(usual));
        let on_pull = move |wanted: Option<f32>, _: &mut Window, cx: &mut App| {
            let wanted = wanted.map_or(usual, |wanted| wanted.clamp(usual * 0.7, usual * 1.9));
            cx.default_global::<Sides>().0.insert(name, wanted);
        };
        // On the line between the two, and over both of them.
        let line = div().absolute().top_0().bottom_0().w_0().child(pull_edge(name, edge, width, on_pull, cx));
        let whole = div().relative().size_full().flex();
        let page = div().flex_1().min_w_0().h_full().child(page);
        match edge {
            Edge::Left => whole.child(self).child(page).child(line.left(px(width - 1.))),
            Edge::Right => whole.child(page).child(self).child(line.right(px(width - 1.))),
        }
    }
}

impl RenderOnce for Side {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_under_title = self.is_under_title(window, cx);
        let Self { name, edge, usual, content, under_title, is_page } = self;
        // Nobody can pull the edge of one that is never beside the page.
        let width = if under_title { wide(usual).into() } else { side_width(name, usual, cx) };
        // It hangs under its name then, as high as what is in it, see `with_list`.
        if is_under_title {
            let width = px(width.max(LEAST_UNDER_NAME));
            return div().flex().flex_col().min_h_0().w(width).max_w_full().child(content);
        }
        let list = div().relative().flex_none().w(px(width)).h_full().overflow_hidden();
        if is_page {
            let top = cx.style().metrics.title_bar_height;
            let page = div().absolute().top(top).bottom(AROUND_PAGE).left(AROUND_PAGE).right_0();
            let content = div().relative().size_full().pl(AROUND_PAGE).pb(AROUND_PAGE).child(content);
            return list.child(page.child(page_fill(PAGE_RADIUS))).child(content);
        }
        let list = list.pb(AROUND_PAGE).child(content);
        // The page has some room around it already.
        if edge == Edge::Left { list.pl(AROUND_PAGE) } else { list.pr(AROUND_PAGE) }
    }
}
