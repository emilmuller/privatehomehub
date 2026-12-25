//! The menu at the bottom of Home. What somebody pinned stands in one row, which is always in the same place, and
//! everything else is behind "More". For that the menu grows upward, over the page and not into it.
//!
//! There is one arrangement, and people make it with their hands: whatever they drag from one part to the other makes
//! room for itself on the way, and stays there once they let go.

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, Div, DragMoveEvent, KeyDownEvent, MouseButton, Pixels,
    Point, SharedString, SpringAnimation, Window, WindowId, canvas, div, point, px, size,
};
use hub_app::{arrange, arrangement, go_to, go_to_and, hide_page, is_arranged, open_window};
use hub_ui::{
    ActiveStyle, Button, Icon, Launcher, Picked, RightClickMenu, Tile, badge, front, high,
    motion::{Fades, GLIDE, PAGE, Rise, TOUCH},
    open_menu, pane, raised, smooth, two_lines, wide,
};

use super::{Home, Up};
use crate::{
    desk,
    dock::{Entry, To, all, go, moved, pinning, pins, split},
    pages::CUSTOMIZE,
    sections::{SETTINGS, thing},
};

/// Between two of them, and around all of them.
const GAP: Pixels = px(2.);
const AROUND: Pixels = px(6.);
/// The most that something behind "More" is wide.
const WIDEST: Pixels = px(340.);
/// So many of those stand below each other before there is one more column.
const LONG: usize = 5;
/// The row has a line above it while the rest is there.
const PARTED: Pixels = px(13.);

/// What somebody is dragging in the menu, and what is pinned while they do.
pub(super) struct Carrying {
    key: SharedString,
    pins: Vec<String>,
}

/// The menu, and what the page has to know about it.
pub(super) struct Drawn {
    pub menu: AnyElement,
    /// Whether it is as wide as the page.
    pub is_covered: bool,
    /// How much higher it is than its row.
    pub grows: Pixels,
}

/// Where the row is, to know what the pointer is over.
#[derive(Clone, Copy, Default)]
pub(super) struct Row {
    bounds: Bounds<Pixels>,
    /// How far it is from one to the next.
    step: Pixels,
}

impl Home {
    /// `room` is how wide it can be, and `tallest` how high.
    pub(super) fn dock(&mut self, room: Pixels, tallest: Pixels, window: &Window, cx: &mut Context<Self>) -> Drawn {
        if self.carrying.is_some() && !cx.has_active_drag() {
            self.carrying = None;
        }
        let is_up = self.up == Some(Up::More);
        let carrying = self.carrying.as_ref();
        let pins = carrying.map_or_else(|| pins(&arrangement(cx)), |carrying| carrying.pins.clone());
        let held = carrying.map(|carrying| carrying.key.clone());
        let (mut row, others) = split(all(cx), &pins);
        // It is one row in every window, so what has no room there comes first behind "More".
        let inner = room - AROUND * 2.;
        let fit = ((inner + GAP) / (wide(72.) + GAP)).floor().max(2.) as usize;
        let mut rest = row.split_off(row.len().min(fit - 1));
        let has_no_room = rest.len();
        rest.extend(others);

        let count = row.len() + 1;
        let width = ((inner + GAP) / count as f32 - GAP).floor().min(wide(96.));
        let whole = (width + GAP) * count as f32 - GAP;
        // Those behind "More" say what they are for, and need more room.
        let columns = {
            let fit = ((inner + GAP) / (wide(270.) + GAP)).floor().max(1.) as usize;
            rest.len().div_ceil(LONG).max(2).min(fit)
        };
        let open = ((WIDEST + GAP) * columns as f32 - GAP).min(inner).max(whole);
        let glides = Glides { room, is_there: is_arranged(cx) };

        // Nothing new is out of sight.
        let waiting = rest.iter().map(|entry| entry.waiting).sum();
        let toggle = cx.listener(|this, _, window, cx| {
            this.pull((this.up != Some(Up::More)).then_some(Up::More), window, cx);
        });
        let more = Launcher::new("more", Icon::Named("more-pages"), "More", toggle)
            .picture(sign(is_up))
            .waiting(waiting)
            .held(is_up)
            .width(width);
        let window_id = window.window_handle().window_id();
        let place = |at: usize| (width + GAP) * at as f32 - whole / 2.;
        let pinned = row.into_iter().enumerate().map(|(at, entry)| {
            let is_held = held.as_ref() == Some(&entry.key);
            let id = SharedString::from(format!("pinned-{}", entry.key));
            let key = entry.key.clone();
            let carried = Carried { entry: entry.clone(), from: Some(width), window: window_id, at: Point::default() };
            let it = div()
                .id(id)
                .when(is_held, |this| this.opacity(0.3))
                .on_drag(carried, Carried::lift)
                .child(launcher(entry, width));
            glides.put(&key, place(at), it)
        });
        let pinned: Vec<_> = pinned.collect();
        let more = glides.put("more", place(count - 1), more);

        let at_row = self.row.clone();
        let find = canvas(move |bounds, _, _| at_row.set(Row { bounds, step: width + GAP }), |_, (), _, _| {});
        let row = div()
            .relative()
            .flex()
            .flex_none()
            .gap(GAP)
            .w(whole)
            .track_focus(&self.row_focus)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "right" => window.focus_next(cx),
                    "left" => window.focus_prev(cx),
                    "up" if this.up != Some(Up::More) => this.pull(Some(Up::More), window, cx),
                    // To the last one of those above.
                    "up" => (0..count).for_each(|_| {
                        if this.row_focus.contains_focused(window, cx) {
                            window.focus_prev(cx);
                        }
                    }),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(find.absolute().inset_0())
            .children(pinned)
            .child(more);

        // They are read down one column and then the next, so when one comes or goes, the others only move up or down.
        let tile = size(((open + GAP) / columns as f32 - GAP).floor(), high(56.));
        let long = rest.len().div_ceil(columns);
        let tiles = rest.into_iter().enumerate().map(|(at, entry)| {
            let is_held = held.as_ref() == Some(&entry.key);
            let (column, line) = (at / long, at % long);
            // In another column it is another one, and fades in there instead of crossing all the others.
            let id = SharedString::from(format!("more-{}-{column}", entry.key));
            let place = point((tile.width + GAP) * column as f32, (tile.height + GAP) * line as f32);
            let it = self.tile(entry, at < has_no_room, window_id, cx).size_full();
            let it = div().size_full().when(is_held, |this| this.opacity(0.3)).child(it);
            // From the top, because that is what comes into view first.
            let rises = SharedString::from(format!("{id}-rises"));
            glides.stand(&id, place, open, div().size_full().child(it).rise(rises, line)).w(tile.width).h(tile.height)
        });
        let whole_grid = (tile.height + GAP) * long as f32 - GAP;
        let tiles = div().relative().flex_none().w(open).h(whole_grid).children(tiles);
        let line = div().flex_none().h(px(1.)).w_full().my(AROUND).bg(cx.style().colors.divider);
        let above = tallest - PARTED;
        let rest = div()
            .id("rest")
            .flex()
            .flex_col()
            .items_center()
            // The ring around the one that has the keyboard is not cut off.
            .w(open + AROUND * 2.)
            .p(AROUND)
            .m(-AROUND)
            .max_h(above.max(px(120.)) + AROUND * 2.)
            .overflow_y_scroll()
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let (is_on, steps) = match event.keystroke.key.as_str() {
                    "down" => (true, 1),
                    "up" => (false, 1),
                    "right" => (true, long),
                    "left" => (false, long),
                    _ => return,
                };
                cx.stop_propagation();
                (0..steps).for_each(|_| if is_on { window.focus_next(cx) } else { window.focus_prev(cx) });
            })
            .child(tiles);
        let rest = div().flex().flex_col().items_center().w_full().child(rest).child(line);

        let radius = cx.style().metrics.card_radius + AROUND;
        // It is there before anything shines through what grows, and goes once that is gone.
        let was_up = self.was == Some(Up::More);
        let thick = || div().absolute().inset_0().child(raised(radius));
        // A page that is longer than the window goes on below the menu.
        let is_over_page = self.scroll.max_offset().y > px(0.);
        let is_thick = is_up || is_over_page || (was_up && self.glides.is_some());
        let thick = match (is_thick, was_up) {
            (true, _) => Some(thick().into_any_element()),
            (false, true) => {
                let goes = Animation::new(PAGE);
                Some(thick().with_animation("goes", goes, |this, t| this.opacity(1. - t)).into_any_element())
            }
            (false, false) => None,
        };
        let sheet = div()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .p(AROUND)
            // What somebody chose is not known for a moment, and then nothing should change its place.
            .when(!glides.is_there, |this| this.invisible())
            // A click between two of them is not one beside the menu, which lets it down.
            .occlude()
            .on_drag_move(cx.listener(Self::carry))
            .on_drop(cx.listener(|this, _: &Carried, window, cx| this.put_down(window, cx)))
            .child(pane(radius))
            .children(thick)
            .child(smooth("rest").folded(!is_up).child(rest))
            .child(row);
        let to = if is_up { open } else { whole } + AROUND * 2.;
        let spring = SpringAnimation::new(GLIDE).to(to);
        let sheet = glides.keyed("sheet", sheet.with_spring("width", spring, |this, now| this.w(now)));
        let grows = if is_up { (whole_grid + PARTED).min(tallest) } else { px(0.) };
        Drawn { menu: sheet, is_covered: whole + px(24.) >= inner, grows }
    }

    /// Something from the menu is over it, or beside it, where it does not go anywhere.
    fn carry(&mut self, event: &DragMoveEvent<Carried>, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.drag(cx).entry.key.clone();
        let mut now = arrangement(cx).clone();
        let before = pins(&now);
        if let Some(Carrying { key, pins }) = &self.carrying {
            now.then(pinning(&now, key, pins));
        }
        let at = event.event.position;
        let Row { bounds, step } = self.row.get();
        let pins = if !event.bounds.contains(&at) {
            before
        } else if at.y < bounds.top() {
            moved(&now, &key, To::More)
        } else {
            // Not what is drawn there: that is still on its way to another place.
            let index = ((at.x - bounds.left()) / step).floor().max(0.) as usize;
            let (row, _) = split(all(cx), &pins(&now));
            // The last place in the row is that of "More".
            let count = (bounds.size.width / step).round() as usize - 1;
            match row.get(index).filter(|_| index < count) {
                Some(there) => moved(&now, &key, To::Where(&there.key)),
                None if row.is_empty() => moved(&now, &key, To::Home),
                None => {
                    // So everybody sees where it goes.
                    self.pull(Some(Up::More), window, cx);
                    moved(&now, &key, To::More)
                }
            }
        };
        if self.carrying.as_ref().is_none_or(|carrying| carrying.pins != pins) {
            self.carrying = Some(Carrying { key, pins });
            cx.notify();
        }
    }

    fn put_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What had the keyboard is somewhere else now.
        window.focus(&self.focus, cx);
        if let Some(Carrying { key, pins }) = self.carrying.take() {
            let changes = pinning(&arrangement(cx).clone(), &key, &pins);
            arrange(changes, cx);
            cx.notify();
        }
    }

    /// Something behind "More", with what it is for. `is_pinned` says that it only has no room in the row.
    fn tile(&self, entry: Entry, is_pinned: bool, window: WindowId, cx: &mut Context<Self>) -> gpui_kit::Stateful<Div> {
        let style = cx.style();
        let key = entry.key.clone();
        let group = SharedString::from(format!("page-{key}"));
        let pin = {
            let (key, id) = (key.clone(), SharedString::from(format!("pin-{key}")));
            let (name, to) = if is_pinned { ("Unpin from Home", To::More) } else { ("Pin to Home", To::Home) };
            let pin = Button::icon_only(id, Icon::Named("pin"), name).small().on_click(move |_, _, cx| {
                cx.stop_propagation();
                go(&key, to, cx);
            });
            // At the end of its name, which is short, so that the words below have all of the room.
            div()
                .absolute()
                .top(px(5.))
                .right(px(6.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .invisible()
                .group_hover(group.clone(), |this| this.visible())
                .child(pin)
        };
        let new = (entry.waiting > 0)
            .then(|| div().absolute().top(-px(3.)).left(px(22.)).child(badge(entry.waiting, &style)));
        let picture = front(entry.icon.size(px(32.)).painted()).relative().children(new);
        let words = two_lines(picture, entry.name.clone(), entry.about.clone(), false, cx);
        let label = format!("{}. {}", entry.name, entry.about);
        let open = {
            let (key, is_whole) = (key.clone(), entry.is_whole);
            cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                match event.modifiers().secondary(cx) && is_whole {
                    true => open_apart(&key, cx),
                    false => desk::open(&key, cx),
                }
                this.pull(None, window, cx);
            })
        };
        div()
            .id(group.clone())
            .group(group)
            .flex_none()
            .on_drag(Carried { entry, from: None, window, at: Point::default() }, Carried::lift)
            .right_click_menu(move |_, cx| choices(&key, is_pinned, cx))
            .relative()
            .child(Tile::new("open", label, open).child(words))
            .child(pin)
    }
}

/// Lets everything in the menu get to its place when something comes, goes or is dragged. Another size of the window
/// counts at once.
struct Glides {
    room: Pixels,
    is_there: bool,
}

impl Glides {
    /// Is another one in a window of another size.
    fn keyed(&self, name: &str, it: impl IntoElement) -> AnyElement {
        div()
            .id(SharedString::from(format!("{name}-{}-{}", self.room.as_f32(), self.is_there)))
            .child(it)
            .into_any_element()
    }

    /// In a row. `to` is how far its place is from a point that never moves.
    fn put(&self, key: &str, to: Pixels, it: impl IntoElement) -> Div {
        let glide = SpringAnimation::new(GLIDE).to(to);
        let there = div().relative().child(it).with_spring("place", glide, move |this, now| this.left(now - to));
        div().flex_none().child(self.keyed(key, Self::comes(there)))
    }

    /// Below others, at `place` from the upper corner of all of them, which are `whole` wide.
    fn stand(&self, key: &str, place: Point<Pixels>, whole: Pixels, it: impl IntoElement) -> Div {
        let Point { x, y } = point(place.x - whole / 2., place.y);
        let down = SpringAnimation::new(GLIDE).to(y);
        let there = div().relative().child(it).with_spring("line", down, move |this, now| this.top(now - y));
        let across = SpringAnimation::new(GLIDE).to(x);
        let there = div().relative().child(there).with_spring("column", across, move |this, now| this.left(now - x));
        div().absolute().left(place.x).top(place.y).child(self.keyed(key, Self::comes(there)))
    }

    /// What is new fades in.
    fn comes(it: impl IntoElement) -> impl IntoElement {
        let comes = SpringAnimation::new(TOUCH).to(1.).from(0.);
        div().size_full().child(it).with_spring("comes", comes, |this, light: f32| this.opacity(light.clamp(0., 1.)))
    }
}

/// What stands for "More": three dots, and an arrow down while the rest is there.
fn sign(is_up: bool) -> impl IntoElement {
    let part = |name: &'static str, id: &'static str, is_there: bool| {
        div().absolute().inset_0().child(Icon::Named(name).size(px(32.)).painted()).shown(id, is_there)
    };
    div().relative().flex_none().size(px(32.)).child(part("more-pages", "dots", !is_up)).child(part(
        "fewer-pages",
        "arrow",
        is_up,
    ))
}

fn launcher(entry: Entry, width: Pixels) -> Launcher {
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
        let (options, pick) = choices(&key, true, cx);
        open_menu(at, options, pick, window, cx);
    })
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
        Act::Pin => go(&key, if is_pinned { To::More } else { To::Home }, cx),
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

/// Something on its way to another place in the menu.
#[derive(Clone)]
struct Carried {
    entry: Entry,
    /// How wide it was in the row, if it comes from there.
    from: Option<Pixels>,
    /// Where that began. Every window draws what is dragged, but it belongs in this one.
    window: WindowId,
    /// Where the pointer took hold of it.
    at: Point<Pixels>,
}

impl Carried {
    fn lift(&self, at: Point<Pixels>, _: &mut Window, cx: &mut App) -> gpui_kit::Entity<Self> {
        let carried = Self { at, ..self.clone() };
        cx.new(|_| carried)
    }
}

impl Render for Carried {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.window != window.window_handle().window_id() {
            return div();
        }
        const ICON: Pixels = px(32.);
        // Out of the row it stays right where it was. Of a tile only the icon goes along, under the pointer.
        let place = match self.from {
            Some(width) => point((width - ICON) / 2., px(10.)),
            None => self.at - point(ICON / 2., ICON / 2.),
        };
        div().pl(place.x.max(px(0.))).pt(place.y.max(px(0.))).child(self.entry.icon.size(ICON).painted())
    }
}
