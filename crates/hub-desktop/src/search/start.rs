//! The start window: what the app shows when somebody opens the app itself, where there is no Home. It is a window like
//! all others, so it stays where somebody puts it until they close it, and what they open from it opens over it.
//!
//! It is one picture with a few things on it: the field and the apps in the sky, and at the bottom who is here, what needs
//! them, and what there is to do. Between them the picture is free, because somebody chose it to see it. The window is
//! as high as all of that, so nothing scrolls and nothing is cut off unless the screen is too small. Nothing on it comes or
//! goes in a way that moves something else.
//!
//! What somebody types is searched in the same window: one pane with what was found takes the place of all the rest.
//!
//! For whoever has not chosen any widgets yet there are a few below the apps, because nobody looks for something that they
//! don't know of.

use std::time::{Duration, Instant};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyWindowHandle, App, Bounds, Context, Div, Entity, Global, Pixels, Role, SharedString,
    Stateful, Task, WeakEntity, Window, WindowBounds, WindowOptions, div, point, px, size,
};
use hub_app::{Account, Hit, app_id, follow_start_window, known_place, remember_window, show_window};
use hub_day_ui::{Front, Today};
use hub_pages_ui::{
    behind::{Behind, framed, placed},
    home::background_menu,
};
use hub_ui::{
    ActiveStyle, Backdrop, Button, Icon, Kind, Menu, OnGlass, Picked, RightClickMenu, Scrolls, StyledText, TILE_RADIUS,
    Tools, app_window_options, buttons_without_maximize, capsule, clear_glass, drag_area, menu, motion::Appears,
    over_photo, screen_in_use, set_size, wide,
};
use hub_widgets_ui::{Offer, has_offers, offer_no_more};

use super::{
    BESIDE, Finder, Group, Look, add,
    apps::{self, Grid},
    group_name,
};
use crate::{NAME, leaves};

/// The name under which its place is remembered.
const PLACE: &str = "start";
/// About the shape of the pictures that are made to be behind it.
const WIDE: f32 = 760.;
/// Between everything in it and its edge.
const EDGE: f32 = 12.;
/// The room for apps, and for what was found.
pub(super) const ROOM: Pixels = px(WIDE - 2. * (EDGE + BESIDE));
pub(super) const ICON: Pixels = px(52.);
/// Between the field and the apps.
const ABOVE_APPS: Pixels = px(6.);
/// How much of the picture nothing lies on, and how much of that is left if there are widgets to add.
const FREE: Pixels = px(216.);
const LESS_FREE: Pixels = px(64.);
/// No lower than this with what was found.
const FOUND: Pixels = px(500.);
/// Around the widgets to add, and between them. As far apart as on the desktop, three of the usual ones are just as wide
/// as the window.
const AROUND_WIDGETS: f32 = 13.;
const GAP: f32 = 18.;
/// The line above them, with the room below it.
const ABOVE_WIDGETS: Pixels = px(36.);

#[derive(Default)]
struct Start {
    open: Option<(AnyWindowHandle, WeakEntity<Finder>)>,
    is_coming: bool,
}

impl Global for Start {}

/// Opens it, or brings it to the front. Done when it is there.
pub fn open(cx: &mut App) -> Task<()> {
    /// It opens with what needs somebody and with their background, so it waits for that, though not for a hub that does
    /// not answer.
    const LONGEST: Duration = Duration::from_secs(2);

    let is_in = Account::is_in(cx);
    let start = cx.default_global::<Start>();
    let there = start.open.as_ref().filter(|(_, finder)| finder.upgrade().is_some());
    if let Some((window, _)) = there {
        show_window(*window, cx);
        return Task::ready(());
    }
    if !is_in || std::mem::replace(&mut start.is_coming, true) {
        return Task::ready(());
    }
    let (today, front, asked) = (Today::of(cx), Front::of(cx), Instant::now());
    let is_known = move |cx: &mut App| today.read(cx).has_day() && front.read(cx).page().is_some();
    cx.spawn(async move |cx| {
        while !cx.update(&is_known) && asked.elapsed() < LONGEST {
            cx.background_executor().timer(Duration::from_millis(30)).await;
        }
        let opening = cx.update(|cx| {
            // They may have left meanwhile.
            Account::is_in(cx).then(|| {
                let options = options(cx);
                gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Finder::staying(window, cx)))
            })
        });
        let opened = match opening {
            Some(opening) => opening.await.map(|(window, finder)| Some((window, finder.downgrade()))),
            None => Ok(None),
        };
        let open = opened.unwrap_or_else(|error| {
            tracing::error!(%error, "the start window could not be opened");
            None
        });
        cx.update(|cx| {
            cx.set_global(Start { open, is_coming: false });
            if !Account::is_in(cx) {
                close(cx);
            }
        });
    })
}

/// Closes it, because whoever it is for has left.
pub fn close(cx: &mut App) {
    if let Some((window, _)) = cx.default_global::<Start>().open.take() {
        cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
    }
}

/// Goes to its field if it is the window in front. Says whether it is.
pub(super) fn go_to_field(cx: &mut App) -> bool {
    let Some((window, finder)) = cx.default_global::<Start>().open.clone() else { return false };
    let is_in_front = cx.active_window() == Some(window);
    if is_in_front {
        // It may be busy with the key that asked for this.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| finder.update(cx, |finder, cx| finder.go_to_field(window, cx)));
        });
    }
    is_in_front
}

/// It is where it was last, or else a bit above the middle of the screen that somebody works on.
fn options(cx: &mut App) -> WindowOptions {
    let known = known_place(PLACE, cx).map(|place| place.get_bounds().origin);
    let screens = cx.displays();
    let there = known.and_then(|known| {
        let middle = known + point(px(WIDE / 2.), px(20.));
        screens.into_iter().find(|screen| screen.bounds().contains(&middle))
    });
    let screen = there.or_else(|| screen_in_use(cx));
    let room = screen.as_ref().map(|screen| screen.visible_bounds()).unwrap_or_default();
    let most = most_on(room);
    let (count, is_picture) = (apps::all(cx).len(), placed(&Front::of(cx), cx).is_some());
    let has_offers = has_offers(cx) && has_room_for_offers(most, cx);
    let whole = size(px(WIDE), height(count, has_offers, is_picture, cx).min(most));
    let left = room.size - whole;
    let usual = room.origin + point(left.width / 2., left.height * 0.4);
    let origin = known.unwrap_or(usual);
    // A smaller screen, or widgets to add, may leave less room below it than it had.
    let origin = point(origin.x, origin.y.min(room.bottom() - whole.height).max(room.top()));
    let bounds = WindowBounds::Windowed(Bounds { origin, size: whole });
    // It gets lower when there is less in it.
    let least = size(whole.width, px(200.));
    WindowOptions {
        is_resizable: false,
        display_id: screen.map(|screen| screen.id()),
        ..app_window_options(NAME.into(), app_id(), bounds, least)
    }
}

/// How high it is with so many apps, and some of the picture left to see.
fn height(apps: usize, has_offers: bool, is_picture: bool, cx: &App) -> Pixels {
    let metrics = &cx.style().metrics;
    let widgets = if has_offers { px(EDGE + AROUND_WIDGETS * 2.) + ABOVE_WIDGETS + Offer::height() } else { px(0.) };
    let free = match (is_picture, has_offers) {
        (true, false) => FREE,
        (true, true) => LESS_FREE,
        // There is nothing to see.
        (false, _) => px(EDGE),
    };
    let bottom = metrics.tool_height + px(EDGE);
    above_apps(cx) + Grid::of(apps, ROOM, ICON).height() + widgets + free + bottom
}

fn above_apps(cx: &App) -> Pixels {
    cx.style().metrics.title_bar_height + ABOVE_APPS
}

/// How high it can be on a screen that has this much room.
fn most_on(room: Bounds<Pixels>) -> Pixels {
    room.size.height - px(16.)
}

/// How high the window can get. It stays where somebody put it, and keeps what it has if that is far down.
fn most(window: &Window, cx: &App) -> Pixels {
    let now = window.viewport_size().height;
    window.display(cx).map_or(now, |screen| {
        let room = screen.visible_bounds();
        (room.bottom() - window.bounds().top()).max(now).min(most_on(room))
    })
}

/// On a screen that is too low, widgets to add would be cut off. Whoever wants some there finds them with the button.
fn has_room_for_offers(most: Pixels, cx: &mut App) -> bool {
    height(apps::all(cx).len(), true, false, cx) <= most
}

/// Says whether widgets that are as wide as these fit next to each other in this window.
pub(super) fn fit(window: &Window, cx: &mut App) -> impl Fn(&[Pixels]) -> bool + Copy + 'static + use<> {
    let screen = window.display(cx).map(|screen| screen.visible_bounds());
    let has_room = screen.is_none_or(|room| has_room_for_offers(most_on(room), cx));
    move |widths| {
        let gaps = px(GAP) * widths.len().saturating_sub(1) as f32;
        has_room && widths.iter().copied().sum::<Pixels>() + gaps <= px(WIDE - 2. * (EDGE + AROUND_WIDGETS))
    }
}

/// What there is to read lies on clear glass if there is a picture. A plain window is calm enough by itself.
fn pane(cx: &App) -> Div {
    let glass = cx.style().on_photo.then(|| clear_glass(TILE_RADIUS));
    div().relative().flex().flex_col().mx(px(EDGE)).rounded(TILE_RADIUS).children(glass)
}

/// Something at the bottom that is as wide as what it says.
fn chip(cx: &App) -> Div {
    let high = cx.style().metrics.tool_height;
    div().flex().min_w_0().items_center().h(high).rounded(high / 2.).on_glass(capsule(high / 2.))
}

impl Finder {
    fn staying(window: &mut Window, cx: &mut Context<Self>) -> Self {
        follow_start_window(window, cx).detach();
        remember_window(PLACE.into(), window, cx).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.leaves = leaves::all();
                this.go_to_field(window, cx);
            }
        })
        .detach();
        let backdrop = cx.new(|cx| Backdrop::new(window, cx));
        backdrop.update(cx, |backdrop, cx| backdrop.come_down(cx));
        let behind = cx.new(|cx| Behind::new(backdrop, window, cx));
        cx.observe(&behind, |_, _, cx| cx.notify()).detach();
        Self::new(None, Some(behind), window, cx)
    }

    /// Whoever comes back to it can type something else right away.
    fn go_to_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.words.update(cx, |words, cx| {
            words.focus(window, cx);
            words.select_all(window, cx);
        });
    }

    /// Escape empties the field first, and then closes the window.
    pub(super) fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_words(cx) {
            self.begin_again(window, cx);
        } else {
            window.remove_window();
        }
    }

    /// Shows the apps again, for whatever somebody looks for next.
    pub(super) fn begin_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.words.update(cx, |words, cx| words.set_value("", window, cx));
        self.look(cx);
    }

    /// The widgets that somebody may not know of yet.
    pub(super) fn offered(&self) -> Option<Group> {
        let hits = self.offers.iter().map(|offer| Hit::apart(Icon::Add, offer.name.clone(), "Widget", |_| {}));
        let widgets = Group::new("Add widgets to your desktop", hits.collect());
        (!self.offers.is_empty()).then_some(Group { look: Look::Widgets, ..widgets })
    }

    /// Somebody wants no widgets, or knows where to find them.
    fn hide_offers(&mut self, cx: &mut Context<Self>) {
        offer_no_more(cx);
        self.offers.clear();
        self.change(cx, Self::offer);
    }

    pub(super) fn whole_window(
        &mut self,
        behind: &Entity<Behind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (backdrop, is_picture) = (behind.read(cx).backdrop().clone(), behind.read(cx).is_picture());
        self.fit_window(is_picture, window, cx);
        // They aren't there while somebody searches, but the light in the picture doesn't change for that.
        let top = above_apps(cx);
        let names = Grid::of(self.app_count, ROOM, ICON).names().map(|name| name.start + top..name.end + top);
        backdrop.update(cx, |backdrop, cx| backdrop.has_words(names, window, cx));
        let page = match is_picture {
            true => over_photo(cx, |cx| self.page(behind, window, cx)).into_any_element(),
            false => self.page(behind, window, cx).into_any_element(),
        };
        let content = div().relative().size_full().child(backdrop).child(div().absolute().inset_0().child(page));
        framed(is_picture, content, window, cx)
    }

    /// Makes the window as high as what is in it, whenever that changes. What was found scrolls in the window as it is, unless
    /// that is a low one without a picture.
    fn fit_window(&mut self, is_picture: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.apps.is_empty() {
            self.app_count = self.apps.len();
        }
        let wanted = height(self.app_count, !self.offers.is_empty(), is_picture, cx);
        let least = if self.has_words(cx) { FOUND } else { px(0.) };
        let wanted = wanted.max(least).min(most(window, cx));
        if self.high.replace(wanted) != Some(wanted) && wanted != window.viewport_size().height {
            window.defer(cx, move |window, cx| set_size(size(window.viewport_size().width, wanted), window, cx));
        }
    }

    fn page(&self, behind: &Entity<Behind>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let whole = div()
            .id("start")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .right_click_menu({
                let behind = behind.clone();
                move |_, cx| background_menu(&behind, cx)
            })
            .child(drag_area())
            .child(self.head(window, cx));
        let whole = match self.has_words(cx) {
            true => whole.child(self.found(cx)),
            false => whole.child(self.apps_and_widgets(cx)).child(self.bottom(cx)),
        };
        self.with_keys(div().size_full().child(whole), cx)
    }

    /// The field in the middle, as on Home.
    fn head(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let field = chip(cx).w(wide(400.)).max_w(px(WIDE - 220.)).pl(px(14.)).pr(px(10.)).child(self.field(cx));
        let buttons = buttons_without_maximize(window, cx);
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(cx.style().metrics.title_bar_height)
            .child(field)
            .children(buttons.map(|buttons| div().absolute().top_0().right_0().h_full().child(buttons)))
    }

    /// The apps lie right on the picture, and widgets on a pane of their own. This only scrolls on a small screen.
    fn apps_and_widgets(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut first = 0;
        let mut lines = Vec::new();
        for group in self.groups(cx) {
            let above = match group.look {
                Look::Apps => ABOVE_APPS,
                Look::Widgets => px(EDGE),
                // What needs somebody is at the bottom, and the others are only there for somebody who types.
                Look::Lines | Look::Add | Look::Photos => continue,
            };
            for (at, line) in self.lines(&group, first, cx).into_iter().enumerate() {
                let line = div().flex_none().when(at == 0, |this| this.pt(above)).child(line);
                lines.push(self.unmarks(line.id(("line", lines.len())), cx));
            }
            first += group.hits.len();
        }
        div()
            .id("hits")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .scrolls()
            .track_scroll(&self.scroll)
            .children(lines)
    }

    /// Nothing stays lit when the pointer is somewhere else.
    fn unmarks(&self, line: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        line.on_hover(cx.listener(|this, is_over: &bool, _, cx| {
            if !is_over && !this.apps.is_empty() {
                (this.chosen, this.has_moved) = (0, false);
                cx.notify();
            }
        }))
    }

    /// The first of them is this one among everything there is to choose.
    pub(super) fn widgets_to_add(&self, first: usize, cx: &mut Context<Self>) -> AnyElement {
        let marked = self.marked();
        let offers = self.offers.iter().zip(first..).map(|(offer, index)| {
            let light = (marked == Some(index)).then(|| {
                let light = div().absolute().inset(px(-6.)).rounded(TILE_RADIUS + px(6.));
                light.bg(cx.style().colors.selected)
            });
            div().relative().flex_none().children(light).child(offer.draw(cx))
        });
        let offers: Vec<_> = offers.collect();
        let hide = Button::new("hide-offers", "Hide").kind(Kind::Subtle).small();
        let head = div()
            .relative()
            .flex()
            .flex_none()
            .justify_between()
            .h(ABOVE_WIDGETS)
            .pl(px(4.))
            // Its word ends where everything else does.
            .mr(px(-7.))
            .child(group_name("Add widgets to your desktop".into(), cx).pt(px(4.)))
            .child(hide.on_click(cx.listener(|this, _, _, cx| this.hide_offers(cx))));
        let offers = div().relative().flex().flex_none().gap(px(GAP)).children(offers);
        pane(cx).flex_none().p(px(AROUND_WIDGETS)).child(head).child(offers).into_any_element()
    }

    /// Who is here, what needs them, and what there is to do.
    fn bottom(&self, cx: &mut Context<Self>) -> Div {
        let groups = self.groups(cx);
        // It is the last one, see `offer`.
        let last = groups.iter().map(|group| group.hits.len()).sum::<usize>().saturating_sub(1);
        let middle = match self.said.clone() {
            Some(said) => {
                Some(chip(cx).px(px(14.)).child(add::saved(said, cx).relative()).appears("said").into_any_element())
            }
            None => self.attention.clone().map(|hit| self.needs_somebody(&hit, last, cx)),
        };
        let tools = Tools::new().tool(self.new_one()).tool(self.edit_widgets());
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(EDGE))
            .px(px(EDGE))
            .pb(px(EDGE))
            // What is between them is in the middle of the window, as far as it has room there.
            .child(div().flex().flex_1().child(chip(cx).flex_none().child(self.account(cx))))
            .children(middle)
            .child(div().flex().flex_1().justify_end().child(tools))
    }

    /// The first thing that goes wrong if nobody does anything.
    fn needs_somebody(&self, hit: &Hit, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_marked = self.marked() == Some(index);
        let says = if hit.text.is_empty() { hit.title.clone() } else { hit.text.clone() };
        let about = SharedString::from(format!("{}: {}", hit.title, hit.note));
        let line = chip(cx)
            .id("attention")
            .role(Role::Button)
            .aria_label(format!("{about}. {says}"))
            .gap(px(8.))
            .px(px(14.))
            .cursor_pointer()
            .children(is_marked.then(|| div().absolute().inset_0().rounded_full().bg(c.selected)))
            .child(hit.icon.size(px(16.)).relative().flex_none().text_color(c.accent_text))
            .child(div().relative().min_w_0().truncate().text_label(&style).child(says))
            .tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx));
        self.unmarks(self.answers(line, index, cx), cx).appears("attention-comes").into_any_element()
    }

    /// Everything new that somebody can make, in one menu. The icons say which app each of them is for, and so do words
    /// where two have the same name.
    fn new_one(&self) -> Menu {
        let hits = self.can_be_made.clone();
        let is_twice = |hit: &Hit| hits.iter().filter(|other| other.title == hit.title).count() > 1;
        let option = |hit: &Hit| {
            let option = Picked::from(hit.title.clone()).sign(hit.icon.into());
            if is_twice(hit) { option.keys(hit.note.clone()) } else { option }
        };
        let options = hits.iter().map(option).collect();
        let button = Button::new("new", "New").icon(Icon::Add).opens_menu();
        menu("new-menu", button, Anchor::BottomRight, options, move |index, window, cx| (hits[index].open)(window, cx))
    }

    /// What somebody searches for, on one pane.
    fn found(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let list = div()
            .id("hits")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(BESIDE))
            .scrolls()
            .track_scroll(&self.scroll)
            .children(self.list(cx));
        let whole = pane(cx).size_full().overflow_hidden().mx_0().child(self.filters(cx).relative()).child(list);
        div().flex_1().min_h_0().mt(ABOVE_APPS).mx(px(EDGE)).mb(px(EDGE)).child(whole).appears("found")
    }
}
