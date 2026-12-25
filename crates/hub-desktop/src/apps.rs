//! Draws what there is to open on Home: the dock with what somebody pinned, and "All apps" with everything there is.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, Context, Div, KeyDownEvent, MouseButton, Pixels, SharedString, SpringAnimation,
    Window, div, px,
};
use hub_app::{arrangement, go_to, go_to_and, hide_page, is_arranged, open_window};
use hub_ui::{
    ActiveStyle, Button, Icon, Launcher, Picked, RightClickMenu, Tile, badge, front, head,
    motion::{GLIDE, TOUCH},
    open_menu, pane, two_lines,
};

use crate::{
    desk,
    dock::{Entry, all, pin, pinned, place},
    pages::CUSTOMIZE,
    sections::{SETTINGS, thing},
};

/// The least and the most that something in the dock is wide.
const LEAST: Pixels = px(63.);
const MOST: Pixels = px(96.);
/// Between two of them.
const GAP: Pixels = px(2.);
/// Around them.
const AROUND: Pixels = px(6.);
/// With the line between what is pinned and what is only open.
const LINE: Pixels = px(13.);
/// The least that something in "All apps" is wide, so that the words under its name fit.
const TILE: Pixels = px(330.);

/// What a tile has around its words.
const INNER: Pixels = px(12.);

type Then = Rc<dyn Fn(&mut Window, &mut App)>;

/// What is pinned, whatever else has a window, and the way to all the others. In how many rows they are comes with it.
///
/// `toggle` shows and hides "All apps", and `is_up` is whether they are there.
pub fn dock(room: Pixels, is_up: bool, toggle: Then, cx: &mut App) -> (Div, f32) {
    let is_here = is_arranged(cx);
    let pinned = pinned(cx);
    let is_in = |entry: &Entry| pinned.iter().any(|other| other.key == entry.key);
    let others: Vec<Entry> = all(cx).into_iter().filter(|entry| !is_in(entry)).collect();
    let (open, others): (Vec<_>, Vec<_>) = others.into_iter().partition(|entry| entry.is_whole && entry.is_open);
    // Nothing new is out of sight.
    let waiting = others.iter().map(|entry| entry.waiting).sum();

    let count = (pinned.len() + open.len() + 1) as f32;
    let room = room - AROUND * 2. - if open.is_empty() { px(0.) } else { LINE };
    // In one row if they fit, and otherwise in as few full rows as it takes.
    let fit = ((room + GAP) / (LEAST + GAP)).floor().max(1.);
    let rows = (count / fit).ceil();
    let columns = (count / rows).ceil();
    let width = ((room + GAP) / columns - GAP).floor().min(MOST);
    let has_line = rows == 1. && !open.is_empty() && !pinned.is_empty();
    let whole = (width + GAP) * columns - GAP + if has_line { LINE } else { px(0.) };
    // Everything glides to its new place when something comes, goes or is dragged. Another size of the window counts at
    // once, and what is new fades in.
    let glides = Glides { whole, width, columns: columns as usize, line: has_line.then_some(pinned.len()), room };

    let line = has_line.then(|| {
        let color = cx.style().colors.text.opacity(0.16);
        div().flex_none().w(LINE - GAP).flex().justify_center().child(div().w(px(1.)).my(px(14.)).bg(color))
    });
    let after = pinned.len();
    let first = pinned.into_iter().enumerate().map(|(at, entry)| {
        let (key, name) = (entry.key.clone(), SharedString::from(format!("pinned-{}", entry.key)));
        let radius = cx.style().metrics.card_radius;
        let light = cx.style().colors.subtle_hover;
        let it = div()
            .id(name)
            .rounded(radius)
            .on_drag(Carried(entry.clone()), |carried, _, _, cx| cx.new(|_| carried.clone()))
            .drag_over::<Carried>(move |this, _, _, _| this.bg(light))
            .on_drop(move |carried: &Carried, _, cx| {
                cx.stop_propagation();
                let from = carried.0.key.clone();
                place(&from, &key, cx);
            })
            .child(launcher(entry.clone(), true, width));
        glides.put(at, &entry.key, it)
    });
    let first: Vec<_> = first.collect();
    let last = after + open.len();
    let then = open.into_iter().zip(after..).map(|(entry, at)| {
        let key = entry.key.clone();
        glides.put(at, &key, launcher(entry, false, width))
    });
    let every = Launcher::new("all-apps", Icon::Named("apps"), "All apps", move |_, window, cx| toggle(window, cx))
        .waiting(waiting)
        .held(is_up)
        .width(width);
    let every = glides.put(last, "all-apps", every);
    let goes = move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
        let (is_on, steps) = match event.keystroke.key.as_str() {
            "right" => (true, 1),
            "left" => (false, 1),
            "down" if rows > 1. => (true, columns as usize),
            "up" if rows > 1. => (false, columns as usize),
            _ => return,
        };
        cx.stop_propagation();
        (0..steps).for_each(|_| if is_on { window.focus_next(cx) } else { window.focus_prev(cx) });
    };
    let all = div()
        .relative()
        .flex()
        .flex_wrap()
        .gap(GAP)
        .w(whole)
        // What somebody chose is not known for a moment, and then nothing should change its place.
        .when(!is_here, |this| this.invisible())
        .children(first)
        .children(line)
        .children(then)
        .child(every);
    let sheet = div()
        .relative()
        .p(AROUND)
        .on_key_down(goes)
        // Beside the others it goes to the end.
        .on_drop(|carried: &Carried, _, cx| pin(&carried.0.key, true, cx))
        .child(glides.sheet(pane(cx.style().metrics.card_radius + AROUND)))
        .child(all);
    (div().flex().justify_center().child(sheet), rows)
}

/// Where everything in the dock belongs. Places count from the middle of the dock, which never moves.
struct Glides {
    whole: Pixels,
    width: Pixels,
    columns: usize,
    /// Before which one the line is.
    line: Option<usize>,
    room: Pixels,
}

impl Glides {
    /// The same for as long as nobody changes the window.
    fn id(&self, name: &str) -> SharedString {
        format!("{name}-{}", self.room.as_f32()).into()
    }

    /// Lets something get to its place, which is `at` in the row.
    fn put(&self, at: usize, key: &str, it: impl IntoElement) -> AnyElement {
        let line = if self.line.is_some_and(|line| at >= line) { LINE } else { px(0.) };
        let to = (self.width + GAP) * (at % self.columns) as f32 + line - self.whole / 2.;
        let there = div().relative().child(it).with_spring(
            self.id("glides"),
            SpringAnimation::new(GLIDE).to(to),
            move |this, now| this.left(now - to),
        );
        div()
            .flex_none()
            .child(there)
            .with_spring(
                SharedString::from(format!("comes-{key}")),
                SpringAnimation::new(TOUCH).to(1.).from(0.),
                |this, light: f32| this.opacity(light.clamp(0., 1.)),
            )
            .into_any_element()
    }

    /// What they are on, which gets wider and narrower with them.
    fn sheet(&self, sheet: impl IntoElement) -> AnyElement {
        let to = self.whole + AROUND * 2.;
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .child(sheet)
            .with_spring(self.id("sheet"), SpringAnimation::new(GLIDE).to(to), move |this, now| {
                this.left((to - now) / 2.).w(now)
            })
            .into_any_element()
    }
}

fn launcher(entry: Entry, is_pinned: bool, width: Pixels) -> Launcher {
    let (key, again) = (entry.key.clone(), entry.clone());
    let id = SharedString::from(format!("open-{key}"));
    Launcher::new(id, entry.icon, entry.name, move |event, _, cx| {
        match event.modifiers().secondary(cx) && again.is_whole {
            true => open_apart(&again.key, cx),
            false => desk::open(&again.key, cx),
        }
    })
    .open(entry.is_open)
    .waiting(entry.waiting)
    .width(width)
    .on_menu(move |at, window, cx| {
        let (options, pick) = choices(&key, is_pinned, cx);
        open_menu(at, options, pick, window, cx);
    })
}

/// Everything there is, each with what it is for. `fold` puts it away.
pub fn all_apps(room: Pixels, fold: Then, cx: &mut App) -> Div {
    // What lights up under the pointer goes beyond the words, which begin where everything else does.
    let whole = room + INNER * 2.;
    let columns = ((whole + GAP) / (TILE + GAP)).floor().clamp(1., 4.);
    let width = ((whole + GAP) / columns - GAP).floor();
    let all = all(cx);
    let tiles = all.into_iter().map(|entry| {
        let is_pinned = arrangement(cx).is_pinned(&entry.key);
        tile(entry, is_pinned, fold.clone(), cx).w(width)
    });
    let tiles: Vec<_> = tiles.collect();
    let away = fold.clone();
    let away =
        Button::icon_only("fold-apps", Icon::ChevronDown, "Collapse").on_click(move |_, window, cx| away(window, cx));
    let head = head("All apps", "Pinned apps stay on Home", away, cx);
    div()
        .flex()
        .flex_col()
        .w(room)
        // A click between two of them is not one on the photo, which puts this away.
        .occlude()
        .child(head)
        .child(div().flex().flex_wrap().gap(GAP).pt(px(8.)).ml(-INNER).w(whole).children(tiles))
}

fn tile(entry: Entry, is_pinned: bool, fold: Then, cx: &App) -> gpui_kit::Stateful<Div> {
    let style = cx.style();
    let key = entry.key.clone();
    let group = SharedString::from(format!("app-{key}"));
    let button = {
        let key = key.clone();
        let name = if is_pinned { "Unpin from Home" } else { "Pin to Home" };
        Button::icon_only(SharedString::from(format!("pin-{key}")), Icon::Named("pin"), name).small().on_click(
            move |_, _, cx| {
                cx.stop_propagation();
                pin(&key, !is_pinned, cx);
            },
        )
    };
    let button = div()
        .flex_none()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // Quieter where nothing is pinned yet, so that the two are not taken for each other.
        .when(!is_pinned, |this| this.opacity(0.6).invisible().group_hover(group.clone(), |this| this.visible()))
        .child(button);
    let words =
        two_lines(front(entry.icon.size(px(32.)).painted()), entry.name.clone(), entry.about.clone(), false, cx)
            .when(entry.waiting > 0, |this| this.child(badge(entry.waiting, &style)))
            .child(button);
    let label = format!("{}. {}", entry.name, entry.about);
    let open = {
        let (key, is_whole) = (key.clone(), entry.is_whole);
        move |event: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
            match event.modifiers().secondary(cx) && is_whole {
                true => open_apart(&key, cx),
                false => desk::open(&key, cx),
            }
            fold(window, cx);
        }
    };
    div()
        .id(group.clone())
        .group(group)
        .flex_none()
        .on_drag(Carried(entry), |carried, _, _, cx| cx.new(|_| carried.clone()))
        .right_click_menu(move |_, cx| choices(&key, is_pinned, cx))
        .child(Tile::new("open", label, open).child(words))
}

/// What a click with the right button offers.
fn choices(
    key: &SharedString,
    is_pinned: bool,
    cx: &mut App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    #[derive(Clone, Copy)]
    enum Act {
        Open,
        Apart,
        Make(&'static str, hub_app::Create),
        Pin,
        Hide,
        Customize,
    }
    let entry = all(cx).into_iter().find(|entry| entry.key == *key);
    let icon = entry.as_ref().map_or(Icon::Window, |entry| entry.icon);
    let mut all = vec![(Picked::from("Open").icon(icon), Act::Open)];
    // One window has all of the settings.
    if entry.as_ref().is_some_and(|entry| entry.is_whole) && key != SETTINGS {
        all.push((Picked::from("Open in new window").icon(Icon::Window), Act::Apart));
    }
    if let Some((section, create)) = entry.as_ref().and_then(|entry| entry.create) {
        all.push((Picked::from(create.name).icon(Icon::Add).divided(), Act::Make(section, create)));
    }
    let name = if is_pinned { "Unpin from Home" } else { "Pin to Home" };
    all.push((Picked::from(name).icon(Icon::Named("pin")).divided(), Act::Pin));
    if key != SETTINGS {
        all.push((Picked::from("Hide").icon(Icon::Named("eye-off")), Act::Hide));
        all.push((Picked::from("Customize").icon(CUSTOMIZE.icon), Act::Customize));
    }
    let name = entry.map(|entry| entry.name).unwrap_or_default();
    let (options, acts): (Vec<_>, Vec<_>) = all.into_iter().unzip();
    let key = key.clone();
    let pick = move |index: usize, _: &mut Window, cx: &mut App| match acts[index] {
        Act::Open => desk::open(&key, cx),
        Act::Apart => open_apart(&key, cx),
        Act::Make(section, create) => go_to_and(section, move |window, cx| (create.make)(window, cx), cx),
        Act::Pin => pin(&key, !is_pinned, cx),
        Act::Hide => hide_page(key.clone(), name.clone(), cx),
        Act::Customize => go_to(CUSTOMIZE.id, cx),
    };
    (options, pick)
}

/// In a window of its own, even if another one shows it already.
fn open_apart(key: &str, cx: &mut App) {
    if let Some(thing) = thing(key, cx) {
        open_window(thing, cx);
    }
}

/// Something on its way to another place in the dock.
#[derive(Clone)]
struct Carried(Entry);

impl Render for Carried {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().opacity(0.9).child(self.0.icon.size(px(32.)).painted())
    }
}
