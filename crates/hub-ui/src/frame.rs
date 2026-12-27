//! How a window is put together: a [`Toolbar`] that is its title bar at the same time, a pane that fills the rest, and
//! lists beside it that people can make wider.
//!
//! ```ignore
//! screen(Toolbar::new("Files").right(new_folder), body)
//! ```

use std::{any::Any, collections::HashMap, rc::Rc};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Div, ElementId, Entity, FontWeight, Global, GlobalElementId,
    InspectorElementId, KeyDownEvent, LayoutId, Pixels, Point, Role, SharedString, Stateful, Window, WindowControlArea,
    WindowId, div, fill, linear_color_stop, linear_gradient, point, px, size,
};

use crate::{
    ActiveStyle, Field, Icon, OnGlass, Reachable, Sign, Style, StyledText,
    arranged::{self, WithBeside, called_here, is_its_name, width_beside},
    button::{Button, OnClick},
    cancel::{Out, leads_out},
    choose::{Menu, Segmented, asked_about},
    drawer::{self, WhereButton, hide_list, list_folds, list_shown, toggle_button},
    glass::capsule,
    high,
    icon::SizedIcon,
    logo,
    motion::{Appears, USUAL_SPRING, mix},
    page::PAGE_EDGE,
    pull::{pull_edge, stop_pulling},
    spring::{Spring, Springs},
    wide,
    window::{WindowMenuArea, left_of_window, window_buttons},
    window_glass::{self, page_fill},
};

/// What a window has around its page.
#[derive(Default, Clone, Copy, PartialEq)]
struct Around {
    /// How high the row of tabs is right now, see [`set_tabs`].
    tabs: Pixels,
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

/// Everything that asked what is [`around`] is drawn again for a change, so what stays the same isn't written.
fn change_around(window: &Window, cx: &mut App, change: impl FnOnce(&mut Around)) {
    let before = around(window, cx);
    let mut after = before;
    change(&mut after);
    if after != before {
        cx.default_global::<Windows>().0.insert(window.window_handle().window_id(), after);
    }
}

type DrawTabs = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// The row of tabs of a window. As in Finder and Safari it's below the tools of the page, so whatever draws these draws
/// it as well.
struct TabRow {
    draw: DrawTabs,
    is_open: bool,
    /// From 0 to 1, while it opens or closes.
    height: Spring,
    springs: Springs,
}

/// Each is an entity of its own, so that only the tools of its own window are drawn again when something about it changes.
#[derive(Default)]
struct TabRows(HashMap<WindowId, Entity<TabRow>>);

impl Global for TabRows {}

fn tab_row_of(window: &Window, cx: &App) -> Option<Entity<TabRow>> {
    cx.try_global::<TabRows>()?.0.get(&window.window_handle().window_id()).cloned()
}

/// How high the row is, with the room below the tabs.
fn tabs_high() -> Pixels {
    high(28.) + px(10.)
}

/// Says how a window draws its tabs, and whether it shows them. Call it again when something about them changes.
pub fn set_tabs(
    is_open: bool,
    draw: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let draw: DrawTabs = Rc::new(draw);
    if let Some(row) = tab_row_of(window, cx) {
        row.update(cx, |row, cx| {
            (row.draw, row.is_open) = (draw, is_open);
            cx.notify();
        });
        return;
    }
    let height = Spring::at(f32::from(is_open));
    let row = cx.new(|_| TabRow { draw, is_open, height, springs: Springs::default() });
    cx.default_global::<TabRows>().0.insert(window.window_handle().window_id(), row);
}

pub(crate) fn tab_row(window: &mut Window, cx: &mut App) -> Option<Div> {
    let (draw, open) = tab_row_of(window, cx)?.draw(cx, |row, cx| {
        row.springs.begin(cx);
        let open = row.springs.send(&mut row.height, f32::from(row.is_open), USUAL_SPRING, 0.004).clamp(0., 1.);
        row.springs.end(window);
        (row.draw.clone(), open)
    });
    change_around(window, cx, |around| around.tabs = tabs_high() * open);
    if open <= 0. {
        return None;
    }
    let tabs = div().absolute().left_0().right_0().bottom_0().h(tabs_high()).child(draw(window, cx));
    let row = div().relative().flex_none().w_full().h(tabs_high() * open).child(tabs);
    Some(row.when(open < 1., |this| this.overflow_hidden().opacity(open)))
}

/// How high the tools at the top of a page are, with the row of tabs.
pub fn tools_height(window: &Window, cx: &App) -> Pixels {
    cx.style().metrics.title_bar_height + around(window, cx).tabs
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
    cx.default_global::<TabRows>().0.remove(&window);
    crate::window_icon::forget(window, cx);
    arranged::forget(window, cx);
    drawer::forget(window, cx);
    window_glass::forget(window, cx);
    crate::window::forget(window, cx);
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

/// The button with the menu of the app, for the corner of a window.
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
        .size(MENU_BUTTON)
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

/// The room that a page has from left to right.
pub fn page_width(window: &Window, cx: &App) -> Pixels {
    let whole = whole_page_width(window, cx);
    whole - width_beside(whole, window, cx)
}

/// The same with what is beside it, see [`Arranged`](crate::Arranged).
pub(crate) fn whole_page_width(window: &Window, cx: &App) -> Pixels {
    window.viewport_size().width - around(window, cx).rail()
}

/// Where the page is in its window, with its toolbar.
pub fn page_bounds(window: &Window, cx: &App) -> Bounds<Pixels> {
    let rail = around(window, cx).rail();
    let whole = window.viewport_size();
    Bounds { origin: point(rail, px(0.)), size: size(whole.width - rail, whole.height) }
}

/// The button with the menu of the app is as wide and as high as this.
const MENU_BUTTON: Pixels = px(30.);
/// Between the tools on a bar.
const GAP: Pixels = px(8.);
/// A field to search in is no narrower than this.
const LEAST_TO_SEARCH: Pixels = px(130.);
/// A toolbar with less room than this leaves its quieter words out where its title opens the list.
const ROOM_FOR_ONE_LINE: f32 = 560.;
/// About what the list takes that is beside an inner toolbar.
const LIST: f32 = 280.;
/// A list that hangs under its name is a little wider than most are beside a page.
const LEAST_UNDER_NAME: f32 = 250.;

/// Said to a whole page: what stands beside its title, whatever that says at the moment. See [`with_title_sign`].
#[derive(Clone)]
struct BesideTitle {
    of: SharedString,
    draw: Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>,
}

impl PartialEq for BesideTitle {
    fn eq(&self, other: &Self) -> bool {
        self.of == other.of
    }
}

/// Puts something small beside the title of a page, such as who can see everything on it. A page can have several titles
/// over time, and one above a list beside another. Each of them gets it, and the page doesn't have to know. `of` says which
/// sign it is, because one that stays the same isn't drawn again.
pub fn with_title_sign(
    of: impl Into<SharedString>,
    draw: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    page: impl IntoElement,
) -> impl IntoElement {
    Says(BesideTitle { of: of.into(), draw: Rc::new(draw) }, page.into_any_element())
}

/// The place for it, right after the words of a title. It takes no room when there is nothing.
#[derive(IntoElement)]
pub(crate) struct TitleSign;

impl RenderOnce for TitleSign {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let beside = window.surroundings::<BesideTitle>().cloned();
        let sign = beside.map(|beside| div().ml(px(10.)).child((beside.draw)(window, cx)));
        div().relative().flex_none().occlude().children(sign)
    }
}

/// Something that people do on a [`Toolbar`].
struct Tool {
    draw: Box<dyn FnOnce(bool) -> AnyElement>,
    /// Whether it stands on a ground that the toolbar gives it. Something with a color of its own does not.
    is_on_ground: bool,
    /// Only an icon. Those next to each other share one ground, so that few shapes stand on the bar.
    is_quiet: bool,
    /// How wide it would like to be, for one that makes room for the title.
    width: Option<Pixels>,
    id: Option<ElementId>,
}

impl Tool {
    fn new<T: IntoElement + 'static>(tool: T) -> Self {
        let it: &dyn Any = &tool;
        let (button, menu) = (it.downcast_ref::<Button>(), it.downcast_ref::<Menu>());
        let is_quiet = button.is_some_and(Button::is_quiet) || menu.is_some_and(Menu::is_quiet);
        let is_colored = button.is_some_and(Button::is_colored);
        let views = it.downcast_ref::<Segmented>();
        let id = button.map(Button::id).or(menu.map(Menu::id)).or(views.map(Segmented::id)).cloned();
        let is_on_ground = !is_colored && (button.is_some() || menu.is_some() || views.is_some());
        let draw = |mut tool: T, in_group| {
            let it: &mut dyn Any = &mut tool;
            if let Some(button) = it.downcast_mut::<Button>() {
                button.put_in_toolbar(in_group);
            } else if let Some(menu) = it.downcast_mut::<Menu>() {
                menu.put_in_toolbar(in_group);
            } else if let Some(views) = it.downcast_mut::<Segmented>() {
                views.put_in_toolbar();
            }
            tool.into_any_element()
        };
        Self { draw: Box::new(move |in_group| draw(tool, in_group)), is_on_ground, is_quiet, width: None, id }
    }

    /// What the ground of a group is called that begins with this.
    fn ground(&self) -> Option<ElementId> {
        self.id.clone().map(|id| (id, "ground").into())
    }
}

/// What the tools of a group float on: a round piece of glass over the page. `is_parted` puts a line between them, for
/// steps back and forward.
fn group(tools: Vec<Tool>, is_parted: bool, style: &Style) -> Div {
    let height = style.metrics.tool_height;
    let id = tools[0].ground().unwrap_or_else(|| "ground".into());
    let mut drawn = Vec::new();
    for tool in tools {
        if is_parted && !drawn.is_empty() {
            drawn.push(div().flex_none().w(px(1.)).h(px(16.)).bg(style.colors.divider).into_any_element());
        }
        drawn.push((tool.draw)(true));
    }
    let ground = div().relative().flex().flex_none().items_center().h(height).rounded(height / 2.);
    let tools = div().relative().flex().items_center().gap(px(1.)).children(drawn);
    div().flex_none().child(ground.on_glass(capsule(height / 2.)).child(tools).swells(id))
}

/// Tools in their order. Icons next to each other are a group, and everything else has a ground of its own.
fn tools(tools: Vec<Tool>, cx: &App) -> Vec<Div> {
    let style = cx.style();
    let mut groups: Vec<(bool, Vec<Tool>)> = Vec::new();
    for tool in tools {
        match groups.last_mut() {
            Some((true, group)) if tool.is_quiet => group.push(tool),
            _ => groups.push((tool.is_quiet, vec![tool])),
        }
    }
    let alone = |tools: Vec<Tool>| {
        let tools = tools.into_iter().map(|tool| match tool.ground() {
            // A button with a color is its own piece of glass.
            Some(id) if !tool.is_on_ground => (tool.draw)(false).swells(id).into_any_element(),
            _ => (tool.draw)(false),
        });
        div().flex_none().children(tools)
    };
    let draw = |tools: Vec<Tool>| match tools[0].width {
        Some(width) => alone(tools).flex_shrink(1000.).w(width).min_w(LEAST_TO_SEARCH),
        None if tools.iter().all(|tool| tool.is_on_ground) => group(tools, false, &style),
        None => alone(tools),
    };
    groups.into_iter().map(|(_, tools)| draw(tools)).collect()
}

/// A tool inside of something else that is one, such as what opens a flyout. It leaves presses to that as well, so it
/// doesn't keep them from what is behind it like [`Tools`].
pub(crate) fn tool_in_another(tool: impl IntoElement + 'static, cx: &App) -> Div {
    div().flex().flex_none().children(tools(vec![Tool::new(tool)], cx))
}

/// The same without a ground, for a tool that something else gives one.
pub(crate) fn bare_tool(tool: impl IntoElement + 'static) -> AnyElement {
    debug_assert!(!(&tool as &dyn Any).is::<AnyElement>(), "Any element could be a button that keeps its own size");
    (Tool::new(tool).draw)(true)
}

/// Tools that belong together and share one ground, such as those beside the title of a list, or the steps to the days
/// before and after with the word for today between them.
#[derive(IntoElement, Default)]
pub struct Tools(Vec<Tool>);

impl Tools {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tool(mut self, tool: impl IntoElement + 'static) -> Self {
        self.0.push(Tool::new(tool));
        self
    }
}

impl RenderOnce for Tools {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_group = !self.0.is_empty() && self.0.iter().all(|tool| tool.is_on_ground);
        // Nothing of what is behind them gets a press between them.
        let row = div().flex().flex_none().items_center().gap(px(8.)).occlude();
        if is_group { row.child(group(self.0, true, &cx.style())) } else { row.children(tools(self.0, cx)) }
    }
}

/// The top of a page. It moves the window, and has the tools of the page and the buttons of the window in it.
#[derive(IntoElement, Default)]
pub struct Toolbar {
    sign: Option<AnyElement>,
    lead: Option<AnyElement>,
    title: SharedString,
    goes_on: Option<SharedString>,
    detail: Option<SharedString>,
    left: Vec<Tool>,
    middle: Option<Tool>,
    right: Vec<Tool>,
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

    /// How the title goes on in thinner letters, such as the year after a month. Both are larger then, because the title is
    /// what people look for on this page.
    pub fn goes_on(mut self, words: impl Into<SharedString>) -> Self {
        self.goes_on = Some(words.into());
        self
    }

    /// Quieter words under the title.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into()).filter(|detail: &SharedString| !detail.is_empty());
        self
    }

    /// A tool next to the title.
    pub fn left(mut self, tool: impl IntoElement + 'static) -> Self {
        self.left.push(Tool::new(tool));
        self
    }

    /// In the middle of the window. It gets narrower and makes room when what is at both ends needs it.
    pub fn middle(mut self, tool: impl IntoElement + 'static) -> Self {
        self.middle = Some(Tool::new(tool));
        self
    }

    /// A tool at the other end. Icons that stand next to each other become one group. A toolbar has at most three groups,
    /// and the main action is the last one.
    pub fn right(mut self, tool: impl IntoElement + 'static) -> Self {
        self.right.push(Tool::new(tool));
        self
    }

    /// The field to search in, which goes where the next tool on the right would. It is `width` wide where there is room
    /// for that, and gets narrower before the title is cut off.
    pub fn search(mut self, field: Field, width: Pixels) -> Self {
        self.right.push(Tool { width: Some(width), ..Tool::new(field) });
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let on_click = self.on_click;
        leads_out(Out::Back, &"above".into(), Some(on_click.clone()), window, cx);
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
        let has_words = name.is_some() || !self.title.is_empty();
        let has_title = has_words || self.detail.is_some() || self.sign.is_some();
        let inner = self.inner && !folds;
        // Its list slides out of the window while somebody hides it, and what takes its place comes from the same side.
        let shown = if inner { list_shown(window, cx) } else { 0. };
        // The corner of the window belongs to a list that stays.
        let corner = if around(window, cx).rail > 0. { PAGE_EDGE } else { edge(window, cx) };
        let edge = if inner { px(mix(corner.as_f32(), PAGE_EDGE.as_f32(), shown)) } else { corner };
        let room = page_width(window, cx) - px(LIST * shown);
        // As in macOS the quieter words are under the title.
        let is_stacked = self.detail.is_some() && name.is_none();
        let menu = window_menu_button(window, cx).filter(|_| shown < 1. && around(window, cx).rail <= 0.);
        let show_list = (inner && shown < 1.).then(|| tools(vec![Tool::new(toggle_button(false))], cx));
        let sign = self.sign.filter(|_| menu.is_none() || !has_sign(window, cx));
        // The sign in the corner says it as well.
        let can_go = menu.is_some() && !is_stacked && self.on_title.is_none() && is_its_name(&self.title, window, cx);
        let height = style.metrics.tool_height;
        let first = (menu.is_some() || show_list.is_some()).then(|| {
            let menu_takes = if menu.is_some() { MENU_BUTTON + GAP } else { px(0.) };
            let takes = menu_takes + if show_list.is_some() { height + GAP } else { px(0.) };
            let first = div().flex().flex_none().items_center().gap(GAP);
            first.ml(-takes * shown).opacity(1. - shown).children(menu).children(show_list.into_iter().flatten())
        });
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
        let goes_on = self.goes_on.filter(|_| name.is_none());
        // Without a title the quieter words are in the middle, not on its line.
        let title = match name {
            Some(name) => Some(WhereButton(name).into_any_element()),
            None if can_go && goes_on.is_none() => {
                let words = div().text_subtitle(&style).when(!active, |this| this.text_color(c.text_secondary));
                Some(whole_or_nothing(style.metrics.subtitle.line, Some(words.child(self.title))).into_any_element())
            }
            None if let Some(words) = goes_on => {
                let words = div().font_weight(FontWeight::LIGHT).child(words);
                let title = div().flex().gap(px(7.)).truncate().text_title(&style);
                Some(title.child(self.title).child(words).into_any_element())
            }
            None => Some(self.title).filter(|title| !title.is_empty()).map(|title| {
                div()
                    .map(|this| if is_stacked { this.text_strong(&style) } else { this.text_subtitle(&style) })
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
        let buttons = window_buttons(window, cx);
        // Nothing of the page behind them gets a press on them.
        let on_the_bar = |drawn| tools(drawn, cx).into_iter().map(|tool| tool.occlude()).collect::<Vec<_>>();
        let lead = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(GAP)
            .pl(edge)
            .children(first)
            .children(before)
            .children(lead)
            // Something else can be in its place, such as a path.
            .children(has_title.then(|| {
                let sign = has_words.then_some(TitleSign);
                div().flex().items_center().min_w_0().pr(px(8.)).child(title).children(sign)
            }))
            .children(on_the_bar(self.left));
        let right = on_the_bar(self.right);
        let bar = div()
            .id("title-bar")
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .h(style.metrics.title_bar_height)
            .child(drag_area());
        let bar = match self.middle.map(|tool| tools(vec![tool], cx)) {
            // What is at both ends takes the same room, as long as there is enough for it.
            Some(middle) => {
                let side = |this: Div| {
                    let mut this = this.flex_1();
                    this.style().flex_basis = Some(px(0.).into());
                    this.style().min_size.width = Some(gpui_kit::Length::Auto);
                    this
                };
                bar.child(side(lead).pr(px(12.)))
                    .child(div().relative().flex().flex_initial().min_w_0().items_center().occlude().children(middle))
                    .child(
                        side(div())
                            .relative()
                            .flex()
                            .justify_end()
                            .child(div().flex().items_center().gap(px(8.)).pl(px(12.)).pr(px(10.)).children(right))
                            .children(buttons),
                    )
            }
            None => bar.child(lead.pr(px(10.)).child(div().flex_1()).children(right)).children(buttons),
        };
        let tabs = tab_row(window, cx);
        div().flex().flex_col().flex_none().w_full().child(bar).children(tabs)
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
    row.relative().rounded(style.metrics.control_radius).map(|this| match is_here {
        // Somebody is there already, so a click does nothing.
        true => this.bg(c.here).active(|this| this),
        false => this
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .child(asked_about(style.metrics.control_radius)),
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
    side_item_with(id, side_icon(icon, cx), name, count, is_here, cx)
}

/// How wide such an icon is.
const SIDE_ICON: f32 = 18.;
/// The room for it. A face takes all of it, so the names begin below each other whatever is in front of them.
const SIDE_FRONT: f32 = 20.;

/// An icon in front of the name of such a row.
pub fn side_icon(icon: Icon, cx: &App) -> SizedIcon {
    icon.size(wide(SIDE_ICON)).flex_none().text_color(cx.style().colors.accent_sign)
}

/// The same with anything of up to 20 pixels in front of the name, such as the color of a label.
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
        .gap(px(8.))
        .h(style.metrics.row_height)
        .px(px(10.))
        .text_body(&style)
        .when(is_here, |this| this.font_weight(FontWeight::SEMIBOLD))
        .child(div().flex().flex_none().justify_center().min_w(wide(SIDE_FRONT)).child(front))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .children(count.map(|count| div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(count)))
}

/// Quiet words over some of the places in the list beside a page.
pub fn side_heading(words: impl Into<SharedString>, cx: &App) -> Div {
    let style = cx.style();
    div()
        .flex_none()
        .px(px(10.))
        .pt(px(16.))
        .pb(px(4.))
        .text_caption(&style)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(style.colors.text_tertiary)
        .child(words.into())
}

/// How far from the left the title bar can begin to say something.
fn edge(window: &Window, cx: &App) -> Pixels {
    let around = around(window, cx);
    let taken = if around.rail > 0. { px(0.) } else { left_of_window(cx) };
    match (around.has_menu, taken > px(0.)) {
        // The button with the menu has room of its own around it.
        (true, true) => taken - px(4.),
        (true, false) => px(13.),
        (false, _) => taken.max(PAGE_EDGE),
    }
}

/// The top of a list that reaches up to the top of the window, with what people do there. It moves the window like the
/// rest of the title bar. On a Mac its title is only told where the list hangs under it, because the page beside it says
/// where somebody is.
pub fn side_title(title: impl Into<SharedString>, tools: Tools, window: &Window, cx: &App) -> Div {
    let style = cx.style();
    // The list hangs under its name then, which is on the title bar.
    if list_folds(window, cx) {
        let title = called_here(title.into(), window, cx);
        let title = div().flex_1().min_w_0().truncate().text_caption(&style).child(title);
        let title = title.text_color(style.colors.text_tertiary);
        return div().flex().flex_none().items_center().h(high(40.)).pl(px(18.)).pr(px(8.)).child(title).child(tools);
    }
    let menu = window_menu_button(window, cx);
    // Windows has the name of a program there, and a Mac has the buttons of the window.
    let title = (left_of_window(cx) <= px(0.)).then(|| called_here(title.into(), window, cx));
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
        .child(
            whole_or_nothing(style.metrics.body.line, title.map(|title| div().text_strong(&style).child(title)))
                .flex_1(),
        )
        .child(div().relative().flex_none().occlude().child(tools))
        .child(Tools::new().tool(toggle_button(true)))
}

/// Words that go away where there is no room for all of them, because the first letters alone say nothing.
fn whole_or_nothing(line: Pixels, words: Option<Div>) -> Div {
    // What doesn't fit wraps to a second line, which nobody sees.
    let first = div().flex_none().w(px(0.)).h(line);
    let words = words.map(|words| words.flex_none().h(line).whitespace_nowrap());
    div().min_w_0().h(line).overflow_hidden().flex().flex_wrap().content_start().child(first).children(words)
}

/// The top of a second list between the first one and the page, such as the messages of a mailbox.
pub fn list_title(title: impl Into<SharedString>, tools: Tools, cx: &App) -> Div {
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
        .child(div().relative().min_w_0().truncate().text_subtitle(&style).child(title.into()))
        .child(TitleSign)
        .child(div().flex_1().min_w(px(10.)))
        .child(div().relative().flex().items_center().gap(px(4.)).occlude().child(tools))
}

/// Moves the window. Lies under what is on the title bar, or under everything in a dialog: whatever does something with a
/// press gets it, and doesn't move the window.
pub fn drag_area() -> impl IntoElement {
    div()
        .id("title-bar-drag")
        .absolute()
        .inset_0()
        .window_control_area(WindowControlArea::Drag)
        .offers_window_menu()
        // Windows moves the window by itself. The others want to be asked.
        .when(!cfg!(target_os = "windows"), |this| {
            this.on_background_mouse_down(|event, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
        })
}

/// A page: its tools at the top, and under them what it is about. All of it lies on one calmer place that goes up to the
/// edges of the window, as in macOS.
pub fn screen(toolbar: impl IntoElement, body: impl IntoElement, _: &App) -> Div {
    on_page(below(toolbar, body))
}

pub(crate) fn below(toolbar: impl IntoElement, body: impl IntoElement) -> Div {
    let body = div().flex().flex_1().min_h_0().w_full().child(WithBeside(body.into_any_element()));
    // The tools are drawn after the page, because they float over what scrolls there.
    let tools = div().flex_none().w_full().child(toolbar);
    div().size_full().flex().flex_col_reverse().child(Says(ToolsAbove, body.into_any_element())).child(tools)
}

/// Said to what a page has below its tools. A box in it that begins right there goes on behind them when somebody scrolls,
/// see [`goes_behind`].
#[derive(Clone, PartialEq)]
struct ToolsAbove;

/// Said to what a list beside a page has in it, with its width. Rows that scroll get a line above them there, see
/// [`scroll_edge`].
#[derive(Clone, PartialEq)]
struct InSide(Pixels);

/// Says something to everything that is inside it, however deep that is and whenever it's drawn.
pub(crate) struct Says<T>(pub(crate) T, pub(crate) AnyElement);

impl<T: Clone + PartialEq + 'static> Element for Says<T> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.with_surroundings(self.0.clone(), |window| self.1.request_layout(window, cx)), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_surroundings(self.0.clone(), |window| self.1.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_surroundings(self.0.clone(), |window| self.1.paint(window, cx));
    }
}

/// How far a box that scrolls goes on behind the tools of its page, if it begins right below them.
pub(crate) fn goes_behind(at: Bounds<Pixels>, window: &Window, cx: &App) -> Option<Pixels> {
    let height = tools_height(window, cx);
    let is_beneath = window.surroundings::<ToolsAbove>().is_some();
    (is_beneath && (at.top() - height).abs() < px(1.5)).then_some(height)
}

/// The part of a box where its bar can be: below the tools of the window, and not in its round corners.
pub(crate) fn clear_of_frame(at: Bounds<Pixels>, window: &Window, cx: &App) -> Bounds<Pixels> {
    // How far the curve of a corner reaches into the strip that the bar has at the edge.
    const CORNER: Pixels = px(window_glass::RADIUS * 0.6);
    let id = window.window_handle().window_id();
    let Some(around) = cx.try_global::<Windows>().and_then(|windows| windows.0.get(&id)) else { return at };
    let whole = window.viewport_size();
    let (starts_at_top, is_at_side) = (at.top() < px(1.5), at.right() > whole.width - CORNER);
    let top = if starts_at_top { around.tabs + cx.style().metrics.title_bar_height } else { at.top() };
    let bottom = if is_at_side { at.bottom().min(whole.height - CORNER) } else { at.bottom() };
    let top = top.min(bottom);
    Bounds::from_corners(point(at.left(), top), point(at.right(), bottom))
}

/// Keeps the tools easy to read while such a box has something behind them. Before anything has scrolled there it is not
/// there at all. `tools` is the part of them that is above the box, and `gone` how much of it is out of view above.
pub(crate) fn tools_veil(tools: Bounds<Pixels>, gone: Pixels, window: &mut Window, cx: &App) {
    let shown = (gone / px(14.)).clamp(0., 1.);
    if shown <= 0. {
        return;
    }
    let style = cx.style();
    let (page, line) = (style.colors.pane, style.colors.divider);
    // Words that shine through between tabs look like a part of their names.
    let least = if around(window, cx).tabs > px(0.) { 0.97 } else { 0.91 };
    let veil = linear_gradient(
        180.,
        linear_color_stop(page.opacity(0.97 * shown), 0.),
        linear_color_stop(page.opacity(least * shown), 1.),
    );
    window.paint_quad(fill(tools, veil));
    let edge = Bounds::new(point(tools.left(), tools.bottom() - px(1.)), size(tools.size.width, px(1.)));
    window.paint_quad(fill(edge, line.opacity(shown)));
}

/// Puts something on the calmer place that a page is, together with its tools, see [`page_fill`].
pub fn on_page(content: impl IntoElement) -> Div {
    div().relative().size_full().child(page_fill()).child(div().relative().size_full().child(content))
}

/// The line that is under the tools once something has scrolled there, or under what is above the rows of a list beside a
/// page, such as a search field. Before that there is none, because nothing has to be told apart. `at` is what scrolls,
/// and `gone` how much of it is out of view above.
pub(crate) fn scroll_edge(at: Bounds<Pixels>, gone: Pixels, window: &mut Window, cx: &mut App) {
    let title_bar = cx.style().metrics.title_bar_height;
    let is_same = |a: Pixels, b: Pixels| (a - b).abs() < px(1.5);
    let is_side = window.surroundings().is_some_and(|InSide(width)| is_same(at.size.width, *width));
    let is_below_tools = is_same(at.top(), title_bar) || is_same(at.top(), tools_height(window, cx));
    if gone > px(0.) && (is_side || is_below_tools) {
        let color = cx.style().colors.divider;
        let line = Bounds::new(at.origin, size(at.size.width, px(1.)));
        window.paint_quad(fill(line, color.opacity((gone / px(10.)).min(1.))));
    }
}

/// The same for a page that goes on behind its tools, up to the top of the window, such as a map. It fades there, so that
/// they are easy to read.
pub fn screen_behind(toolbar: Toolbar, body: impl IntoElement, window: &Window, cx: &App) -> Div {
    let pane = cx.style().colors.pane;
    let veil =
        linear_gradient(180., linear_color_stop(pane.opacity(0.88), 0.), linear_color_stop(pane.opacity(0.), 1.));
    let at_top = || div().absolute().top_0().left_0().right_0();
    div()
        .relative()
        .size_full()
        .child(page_fill())
        .child(div().flex().size_full().child(WithBeside(body.into_any_element())))
        .child(at_top().h(tools_height(window, cx) * 1.6).bg(veil))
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
    /// For a list that is something to read itself, such as the letters of a mailbox. It lies on a page of its own,
    /// together with its [title](list_title).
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
        self.lay_shown(page, None, cx)
    }

    /// The same for the list of a window, which people can hide: `shown` is how much of it is there, from 0 to 1. As in
    /// macOS it also goes away when somebody pulls its edge far to the left.
    pub(crate) fn lay_shown(self, page: impl IntoElement, shown: Option<f32>, cx: &App) -> Div {
        let Self { name, edge, usual, .. } = self;
        let width = side_width(name, usual, cx);
        let usual = f32::from(wide(usual));
        let can_hide = shown.is_some();
        let on_pull = move |wanted: Option<f32>, window: &mut Window, cx: &mut App| {
            if can_hide && wanted.is_some_and(|wanted| wanted < usual * 0.35) {
                // It is as wide as before when it comes back.
                if let Some(before) = stop_pulling(cx) {
                    cx.default_global::<Sides>().0.insert(name, before);
                }
                return hide_list(window, cx);
            }
            let wanted = wanted.map_or(usual, |wanted| wanted.clamp(usual * 0.7, usual * 1.9));
            cx.default_global::<Sides>().0.insert(name, wanted);
        };
        // On the line between the two, and over both of them.
        let line = div().absolute().top_0().bottom_0().w_0().child(pull_edge(name, edge, width, on_pull, cx));
        let whole = div().relative().size_full().flex();
        let page = div().flex_1().min_w_0().h_full().child(page);
        match edge {
            Edge::Left if let Some(shown) = shown.filter(|shown| *shown < 1.) => {
                let list = div().absolute().top_0().bottom_0().right_0().w(px(width)).child(self);
                whole.child(div().relative().flex_none().w(px(width * shown)).h_full().child(list)).child(page)
            }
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
        // A side list and a page are told apart by their tone, and two pages by a line.
        if !is_page {
            return list.child(Says(InSide(px(width)), content));
        }
        let list = list.border_color(cx.style().colors.divider);
        let list = if edge == Edge::Left { list.border_r_1() } else { list.border_l_1() };
        list.child(on_page(content))
    }
}
