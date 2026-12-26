//! The bar at the bottom of Home, with every page there is. It is one row, and always in the same place. The name of a page
//! is above its icon while the pointer is there, an icon gives way to a click, and hops when something new is in it.
//!
//! There is one arrangement, and people make it with their hands: whatever they drag makes room for itself on the way,
//! and stays there once they let go.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, DragMoveEvent, FocusHandle, KeyDownEvent, Pixels, Point, ScrollHandle,
    SharedString, SpringConfig, Window, WindowId, canvas, div, point, px, size,
};
use hub_app::{arrange, go_to, go_to_and, hide_page, is_arranged, on_arrangement, open_window};
use hub_ui::{
    ActiveStyle, AppIcon, Icon, Launcher, Picked, Pose, Spring, Springs, StyledText, motion::GLIDE, open_menu,
    over_photo,
};

use super::ground;
use crate::{
    desk,
    dock::{Entry, all, moved},
    pages::CUSTOMIZE,
    sections::{SETTINGS, all_places, thing},
};

/// Around all of them, and between two.
const AROUND: Pixels = px(14.);
const BETWEEN: Pixels = px(13.);
/// How large the icons are where there is room, and the smallest that people still hit.
const LARGEST: Pixels = px(48.);
const SMALLEST: Pixels = px(34.);
/// How far above and below the bar somebody can drag something without giving up.
const NEAR: Pixels = px(48.);

/// For a name that goes.
const GOES: SpringConfig = SpringConfig::new(620., 48., 1.);
/// It bounces twice, and that is it.
const HOPS: SpringConfig = SpringConfig::new(420., 14., 1.);
const HOP: f32 = 330.;
const COMES: SpringConfig = SpringConfig::new(260., 25., 1.);
/// Between one icon and the next when the bar comes.
const WAVE: f32 = 0.022;
const BELOW: f32 = 26.;

pub(super) struct Dock {
    /// What the page says about it, see [`Self::stand`].
    stands: Stands,
    icons: HashMap<SharedString, Moves>,
    springs: Springs,
    /// Which one is under the pointer.
    under: Option<usize>,
    carrying: Option<Carrying>,
    /// Its name, and how much of that is still there once the pointer is gone.
    name: (usize, SharedString),
    named: Spring,
    row: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Stands {
    /// How wide it can be.
    pub room: Pixels,
    pub is_on_picture: bool,
    /// Whether the page goes on below it.
    pub is_over_page: bool,
}

/// How one of them moves.
struct Moves {
    left: Spring,
    lift: Spring,
    light: Spring,
    waits: f32,
    /// How many new things were in it.
    waiting: usize,
}

/// What somebody is dragging, and in whose place it is.
struct Carrying {
    key: SharedString,
    there: Option<SharedString>,
}

/// How everything fits into the room there is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fit {
    /// How wide each of them is, with what is between two.
    slot: Pixels,
    icon: Pixels,
    /// Whether some of them are only there after scrolling.
    scrolls: bool,
}

impl Fit {
    fn new(room: Pixels, count: usize) -> Self {
        // Half of what is between two is beside the first and the last one.
        let slot = ((room - (AROUND * 2. - BETWEEN)) / count.max(1) as f32).floor();
        let icon = (slot - BETWEEN).clamp(SMALLEST, LARGEST);
        Self { slot: icon + BETWEEN, icon, scrolls: slot < SMALLEST + BETWEEN }
    }

    fn height(self) -> Pixels {
        self.icon + AROUND * 2.
    }

    /// Its corners go around those of the icons.
    fn radius(self) -> Pixels {
        (self.icon * AppIcon::ROUND + AROUND).round()
    }
}

impl Dock {
    pub fn new(cx: &mut Context<Self>) -> Self {
        on_arrangement(cx, |_, cx| cx.notify());
        Self {
            stands: Stands::default(),
            icons: HashMap::new(),
            springs: Springs::default(),
            under: None,
            carrying: None,
            name: Default::default(),
            named: Spring::at(0.),
            row: Rc::default(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Says how much room there is, and tells how high the bar is then.
    pub fn stand(&mut self, stands: Stands, cx: &mut Context<Self>) -> Pixels {
        if self.stands != stands {
            // In another size everything is somewhere else at once.
            if self.stands.room != stands.room {
                self.icons.values_mut().for_each(|icon| icon.left = Spring::at(f32::NAN));
            }
            self.stands = stands;
            cx.notify();
        }
        Fit::new(stands.room, all(cx).len()).height()
    }

    /// Goes on to this moment, and tells how each of them is drawn.
    fn go_on(&mut self, entries: &[Entry], fit: Fit, window: &Window, cx: &App) -> Vec<(Pose, Pixels, f32)> {
        let is_first = self.icons.is_empty();
        let springs = &mut self.springs;
        springs.begin(cx);
        let slot = fit.slot.as_f32();
        let mut poses = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let to = slot * index as f32;
            let moves = self.icons.entry(entry.key.clone()).or_insert_with(|| Moves {
                left: Spring::at(to),
                lift: Spring::at(0.),
                light: Spring::at(0.),
                waits: if is_first { WAVE * index as f32 } else { 0. },
                waiting: entry.waiting,
            });
            if moves.left.now().is_nan() {
                moves.left = Spring::at(to);
            }
            if entry.waiting > std::mem::replace(&mut moves.waiting, entry.waiting) {
                moves.lift.push(HOP);
            }
            // An icon between two pixels is not sharp.
            let left = springs.send(&mut moves.left, to.round(), GLIDE, 0.2);
            let lift = springs.send(&mut moves.lift, 0., HOPS, 0.3);
            moves.waits = if springs.is_still() { 0. } else { (moves.waits - springs.since()).max(0.) };
            let light = if moves.waits > 0. {
                springs.go_on();
                0.
            } else {
                springs.send(&mut moves.light, 1., COMES, 0.004).clamp(0., 1.)
            };
            let lift = px(lift.max(0.) - BELOW * (1. - light));
            let pose = Pose { size: size(fit.slot, fit.height()), plate: fit.icon, lift };
            poses.push((pose, px(left), light));
        }
        // What is gone comes back as new.
        self.icons.retain(|key, _| entries.iter().any(|entry| entry.key == *key));
        let under = self.under.filter(|_| self.carrying.is_none());
        let under = under.and_then(|index| Some((index, entries.get(index)?.name.clone())));
        if let Some(name) = under {
            // There at once, because somebody wants to know it now.
            (self.name, self.named) = (name, Spring::at(1.));
        } else {
            springs.send(&mut self.named, 0., GOES, 0.01);
        }
        springs.end(window);
        poses
    }

    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.carrying.is_some() && !cx.has_active_drag() {
            self.carrying = None;
        }
        let mut entries = all(cx);
        let fit = Fit::new(self.stands.room, entries.len());
        // What somebody chose is not known for a moment, and then nothing should change its place.
        if !is_arranged(cx) {
            return div().h(fit.height()).into_any_element();
        }
        if let Some(Carrying { key, there: Some(there) }) = &self.carrying {
            let find = |key: &SharedString| entries.iter().position(|entry| entry.key == *key);
            if let Some((from, to)) = find(key).zip(find(there)) {
                let it = entries.remove(from);
                entries.insert(to, it);
            }
        }
        let whole = fit.slot * entries.len() as f32;
        let poses = self.go_on(&entries, fit, window, cx);
        let id = window.window_handle().window_id();
        let held = self.carrying.as_ref().map(|carrying| carrying.key.clone());
        let icons: Vec<_> = entries
            .into_iter()
            .zip(poses)
            .map(|(entry, (pose, left, light))| {
                let is_held = held.as_ref() == Some(&entry.key);
                let carried = Carried { entry: entry.clone(), pose, window: id, at: Point::default() };
                div()
                    .id(SharedString::from(format!("page-{}", entry.key)))
                    .absolute()
                    .bottom_0()
                    .left(left)
                    .when(light < 1., |this| this.opacity(light))
                    .when(is_held, |this| this.opacity(0.25))
                    .on_drag(carried, Carried::lift)
                    .child(launcher(entry, pose))
            })
            .collect();
        let at_row = self.row.clone();
        let find = canvas(move |bounds, _, _| at_row.set(bounds), |_, (), _, _| {});
        let row = div()
            .relative()
            .flex_none()
            .w(whole)
            .h(fit.height())
            .track_focus(&self.focus)
            .on_key_down(|event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "right" => window.focus_next(cx),
                    "left" => window.focus_prev(cx),
                    _ => return,
                }
                cx.stop_propagation();
            })
            .child(find.absolute().inset_0())
            .children(icons);
        let row = match fit.scrolls {
            true => div()
                .id("row")
                .w(self.stands.room - (AROUND * 2. - BETWEEN))
                .overflow_x_scroll()
                .track_scroll(&self.scroll)
                .child(row)
                .into_any_element(),
            false => row.into_any_element(),
        };
        let light = self.named.now().clamp(0., 1.);
        let named = (light > 0.).then(|| {
            const ROOM: Pixels = px(240.);
            let ((index, name), radius) = (self.name.clone(), px(9.));
            let middle = fit.slot * (index as f32 + 0.5) + self.scroll.offset().x + (AROUND - BETWEEN / 2.);
            let style = cx.style();
            let words = div().relative().text_caption(&style).text_color(style.colors.text).child(name);
            let words = div().relative().px(px(11.)).py(px(5.)).child(ground(radius, true, cx)).child(words);
            let words = div().w(ROOM).flex().justify_center().opacity(light).child(words);
            div().absolute().left(middle - ROOM / 2.).bottom(fit.height() + px(10.)).child(words)
        });
        div()
            .id("bar")
            .relative()
            .h(fit.height())
            .px(AROUND - BETWEEN / 2.)
            // A click between two of them is not one beside the bar.
            .occlude()
            .on_mouse_move(cx.listener(move |this, event: &gpui_kit::MouseMoveEvent, _, cx| {
                let at = (event.position.x - this.row.get().left()) / fit.slot;
                this.point_at((at >= 0.).then_some(at as usize), cx);
            }))
            .on_hover(cx.listener(|this, is_over: &bool, _, cx| {
                if !is_over {
                    this.point_at(None, cx);
                }
            }))
            .on_drag_move(cx.listener(Self::carry))
            .on_drop(cx.listener(|this, _: &Carried, window, cx| this.put_down(window, cx)))
            .child(ground(fit.radius(), self.stands.is_over_page, cx))
            .child(row)
            .children(named)
            .into_any_element()
    }

    fn point_at(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.under != index {
            self.under = index;
            cx.notify();
        }
    }

    /// Something from the bar is over it, or beside it, where it does not go anywhere.
    fn carry(&mut self, event: &DragMoveEvent<Carried>, _: &mut Window, cx: &mut Context<Self>) {
        let key = event.drag(cx).entry.key.clone();
        let (at, row) = (event.event.position, self.row.get());
        let is_near = (row.top() - NEAR..row.bottom() + NEAR).contains(&at.y);
        let entries = all(cx);
        let slot = Fit::new(self.stands.room, entries.len()).slot;
        let index = ((at.x - row.left()) / slot).floor().max(0.) as usize;
        let there = is_near.then(|| entries.get(index.min(entries.len().saturating_sub(1)))).flatten();
        let there = there.map(|entry| entry.key.clone());
        if self.carrying.as_ref().is_none_or(|carrying| carrying.there != there) {
            self.carrying = Some(Carrying { key, there });
            cx.notify();
        }
    }

    fn put_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What had the keyboard is somewhere else now.
        window.blur(cx);
        let Some(Carrying { key, there }) = self.carrying.take() else { return };
        if let Some(there) = there.filter(|there| *there != key) {
            arrange(moved(&all_places(cx), &key, &there), cx);
        }
        cx.notify();
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.stands.is_on_picture {
            true => over_photo(cx, |cx| self.draw(window, cx)).into_any_element(),
            false => self.draw(window, cx),
        }
    }
}

fn launcher(entry: Entry, pose: Pose) -> Launcher {
    let (key, again) = (entry.key.clone(), entry.clone());
    let id = SharedString::from(format!("open-{key}"));
    Launcher::new(id, entry.icon, entry.name, pose, move |event, _, cx| {
        match event.modifiers().secondary(cx) && again.is_whole {
            true => open_apart(&again.key, cx),
            false => desk::open(&again.key, cx),
        }
    })
    .open(entry.is_open)
    .waiting(entry.waiting)
    .on_menu(move |at, window, cx| {
        let (options, pick) = choices(&key, cx);
        open_menu(at, options, pick, window, cx);
    })
}

/// What a click with the right button offers.
fn choices(key: &SharedString, cx: &mut App) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    #[derive(Clone, Copy)]
    enum Act {
        Open,
        Apart,
        Make(&'static str, hub_app::Create),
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
    if key != SETTINGS {
        all.push((Picked::from("Hide").icon(Icon::Named("eye-off")).divided(), Act::Hide));
        all.push((Picked::from("Customize").icon(CUSTOMIZE.icon), Act::Customize));
    }
    let name = entry.map(|entry| entry.name).unwrap_or_default();
    let (options, acts): (Vec<_>, Vec<_>) = all.into_iter().unzip();
    let key = key.clone();
    let pick = move |index: usize, _: &mut Window, cx: &mut App| match acts[index] {
        Act::Open => desk::open(&key, cx),
        Act::Apart => open_apart(&key, cx),
        Act::Make(section, create) => go_to_and(section, move |window, cx| (create.make)(window, cx), cx),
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

/// Something on its way to another place on the bar.
#[derive(Clone)]
struct Carried {
    entry: Entry,
    /// How it was drawn when that began.
    pose: Pose,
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.window != window.window_handle().window_id() {
            return div();
        }
        // The pointer holds it in its middle.
        let place = self.at - point(self.pose.plate / 2., self.pose.plate / 2.);
        let plate = AppIcon::new(self.entry.icon, self.pose.plate);
        div().pl(place.x.max(px(0.))).pt(place.y.max(px(0.))).child(plate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_a_place_on_the_bar() {
        // The window as it comes, with everything that a home has from the first day.
        let usual = Fit::new(px(1044.), 15);
        assert_eq!((usual.icon, usual.scrolls), (LARGEST, false));
        let slim = Fit::new(px(760.), 15);
        assert!(!slim.scrolls && slim.icon < LARGEST && slim.slot * 15. <= px(752.), "{slim:?}");
        assert!(Fit::new(px(390.), 15).scrolls);
    }
}
