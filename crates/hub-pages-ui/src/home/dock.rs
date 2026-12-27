//! The bar at the bottom of Home, with every page there is. It is one row, and always in the same place. It looks and moves
//! as the Dock of macOS, by what a Mac has shown us: icons grow around the pointer, the name of the one below it is above
//! them, an icon gets darker while somebody presses it, and jumps when something new is in it or its window opens.
//!
//! There is one arrangement, and people make it with their hands: whatever they drag makes room for itself on the way,
//! and stays there once they let go.

use std::{cell::Cell, collections::HashMap, rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, DragMoveEvent, FocusHandle, Glide, KeyDownEvent, MouseMoveEvent, Pixels, Point,
    ScrollHandle, SharedString, Task, Window, WindowId, canvas, div, point, px, size,
};
use hub_app::{arrange, is_arranged};
use hub_ui::{
    ActiveStyle, AppIcon, Launcher, OnGlass, Opened, Spring, Springs, Stand, StyledText, came_with_page, dock_glass,
    glass,
    motion::{Moving, USUAL_SPRING},
    open_menu_above, over_photo,
};

use super::{
    jump::{Jump, Why},
    wave::{Fit, UNDER_TILES, Wave},
};
use crate::{
    dock::{Entry, all, choices, moved, open_apart},
    leads,
    look::Magnification,
    sections::{all_places, on_places},
};

/// How far above and below the bar somebody can drag something without giving up.
const NEAR: Pixels = px(48.);

/// The icons grow when the pointer comes, and shrink when it leaves. Until then they follow it at once.
const GROWS: Glide = Glide::curve(120, SLOW_ENDS);
/// The name of an icon goes. It comes at once, because somebody wants to know it now.
const NAME_GOES: Glide = Glide::curve(300, SLOW_ENDS);
/// The dot below an icon comes with its window, and goes with it.
const DOT: Glide = Glide::curve(490, SLOW_ENDS);
/// Half a turn of a wheel, seen from the side.
const SLOW_ENDS: [f32; 4] = [0.37, 0., 0.63, 1.];

/// How far the arrow of a name reaches out of it, and how round that is.
const ARROW: f32 = 7.;
const NAME_ROUND: Pixels = px(14.);

pub(super) struct Dock {
    /// What the page says about it, see [`Self::stand`].
    stands: Stands,
    icons: HashMap<SharedString, Moves>,
    springs: Springs,
    /// Whether the pointer is over the bar, and which icon is below it.
    is_over: bool,
    under: Option<usize>,
    /// How far the icons around the pointer have grown, from 0 to 1.
    grown: Moving,
    carrying: Option<Carrying>,
    asked: Option<Asked>,
    /// Where the pointer was when a menu opened. The icons stay large there until it comes back to the bar.
    stays: Option<Pixels>,
    /// The icon whose name is there, and how much of that is still there once the pointer is gone.
    name: SharedString,
    named: Moving,
    row: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Paints the large icons before somebody needs them.
    prepares: Option<Task<()>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Stands {
    /// How wide it can be.
    pub room: Pixels,
    pub is_on_picture: bool,
}

/// How one of them moves.
struct Moves {
    left: Spring,
    light: Spring,
    jump: Jump,
    /// How much of its dot can be seen, which is there while a window shows it.
    dot: Moving,
    /// How many times something came in, as in [`Entry::news`].
    news: usize,
}

/// What somebody is dragging, and in whose place it is.
struct Carrying {
    key: SharedString,
    there: Option<SharedString>,
}

/// The icon whose menu is open.
struct Asked {
    key: SharedString,
    menu: Opened,
    /// Whether the pointer was over it, and it wasn't the keyboard that opened the menu.
    has_grown: bool,
}

/// One of them, as it is drawn now.
struct Drawn {
    entry: Entry,
    /// Where it would be if nothing had grown, and how much of it can be seen.
    left: f32,
    light: f32,
    dot: f32,
    stand: Stand,
}

impl Dock {
    pub fn new(cx: &mut Context<Self>) -> Self {
        on_places(cx, |_, cx| cx.notify());
        cx.observe_global::<Magnification>(|_, cx| cx.notify()).detach();
        Self {
            stands: Stands::default(),
            icons: HashMap::new(),
            springs: Springs::default(),
            is_over: false,
            under: None,
            grown: Moving::at_rest(0.),
            carrying: None,
            asked: None,
            stays: None,
            name: SharedString::default(),
            named: Moving::at_rest(0.),
            row: Rc::default(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            prepares: None,
        }
    }

    fn fit(room: Pixels, count: usize, cx: &App) -> Fit {
        Fit::new(room, count, *cx.global::<Magnification>() == Magnification::On)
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
        let count = all(cx).len();
        Self::fit(stands.room, count, cx).height()
    }

    /// The wave around the pointer right now. It goes along with it, also while it goes away.
    fn wave(&mut self, fit: Fit, window: &Window, cx: &App) -> Wave {
        // Nothing moves while a menu is open.
        self.asked.take_if(|asked| !asked.menu.is_open(window, cx));
        let grows = match &self.asked {
            Some(asked) => asked.has_grown,
            None => self.is_over && self.carrying.is_none(),
        };
        if self.asked.is_none() && self.is_over {
            self.stays = None;
        }
        self.grown.send(if grows { 1. } else { 0. }, GROWS, cx);
        fit.wave(self.pointer(window).as_f32(), self.grown.at(window, cx))
    }

    /// Where the icons grow, from the first one.
    fn pointer(&self, window: &Window) -> Pixels {
        self.stays.unwrap_or_else(|| window.mouse_position().x) - self.row.get().left()
    }

    /// Opens the menu of an icon above it.
    fn ask(&mut self, key: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let entries = all(cx);
        let Some(index) = entries.iter().position(|entry| entry.key == *key) else { return };
        let fit = Self::fit(self.stands.room, entries.len(), cx);
        let has_grown = self.is_over && !cx.reduce_motion();
        let fit = if has_grown { fit } else { fit.still() };
        let (middle, scale) = fit.wave(self.pointer(window).as_f32(), 1.).tile(fit.slot * index as f32);
        let (row, plate) = (self.row.get(), px(fit.plate * scale));
        let place = point(row.left() + px(middle) - plate / 2., row.bottom() - fit.under_menu());
        let (options, choices) = choices(key, cx);
        let pick = move |index: usize, _: &mut Window, cx: &mut App| choices[index].take(cx);
        let menu = open_menu_above(Bounds::new(place, size(plate, px(1.))), options, pick, window, cx);
        self.stays = Some(self.stays.unwrap_or_else(|| window.mouse_position().x));
        self.asked = Some(Asked { key: key.clone(), menu, has_grown });
        // Its name makes room for the menu.
        self.named = Moving::at_rest(0.);
        cx.notify();
    }

    /// Goes on to this moment, and tells how each of them is drawn.
    fn go_on(&mut self, entries: Vec<Entry>, fit: Fit, wave: Wave, window: &Window, cx: &App) -> Vec<Drawn> {
        // The first ones come with the page.
        let light = if self.icons.is_empty() && came_with_page() { 1. } else { 0. };
        self.springs.begin(cx);
        let mut drawn = Vec::with_capacity(entries.len());
        for (index, entry) in entries.into_iter().enumerate() {
            let to = fit.slot * index as f32;
            let (news, dot) = (entry.news, if entry.is_open { 1. } else { 0. });
            let moves = self.icons.entry(entry.key.clone()).or_insert_with(|| Moves {
                left: Spring::at(to),
                light: Spring::at(light),
                jump: Jump::default(),
                dot: Moving::at_rest(dot),
                news,
            });
            if moves.left.now().is_nan() {
                moves.left = Spring::at(to);
            }
            if news > std::mem::replace(&mut moves.news, news) {
                moves.jump.begin(Why::News);
            }
            if dot > moves.dot.target() {
                moves.jump.begin(Why::Opens);
            }
            moves.dot.send(dot, DOT, cx);
            let dot = moves.dot.at(window, cx);
            let left = self.springs.send(&mut moves.left, to, USUAL_SPRING, 0.2);
            let light = self.springs.send(&mut moves.light, 1., USUAL_SPRING, 0.004).clamp(0., 1.);
            let (middle, scale) = wave.tile(left);
            let up = moves.jump.height(window, cx) * fit.slot;
            let stand = Stand {
                size: size(px(fit.slot), fit.height()),
                plate: px(fit.plate),
                under: px(fit.under()),
                scale,
                most: fit.grows,
                moved: point(px(middle - left - fit.slot / 2.), px(-up)),
            };
            drawn.push(Drawn { entry, left, light, dot, stand });
        }
        // What is gone comes back as new.
        self.icons.retain(|key, _| drawn.iter().any(|icon| icon.entry.key == *key));
        self.springs.end(window);
        drawn
    }

    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.carrying.is_some() && !cx.has_active_drag() {
            self.carrying = None;
        }
        let mut entries = all(cx);
        let fit = Self::fit(self.stands.room, entries.len(), cx);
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
        let fit = if cx.reduce_motion() { fit.still() } else { fit };
        self.prepare(&entries, fit, window, cx);
        let wave = self.wave(fit, window, cx);
        let drawn = self.go_on(entries, fit, wave, window, cx);
        let name = self.name(&drawn, fit, wave, window, cx);
        let (from, to) = (px(wave.place(0.)), px(wave.place(fit.width().as_f32())) - fit.width());
        // The pointer keeps them large for as long as it's on one.
        let high = if self.is_over && self.carrying.is_none() { fit.highest() } else { fit.height() };
        let id = window.window_handle().window_id();
        let held = self.carrying.as_ref().map(|carrying| carrying.key.clone());
        let asked = self.asked.as_ref().map(|asked| asked.key.clone());
        let icons: Vec<_> = drawn
            .into_iter()
            .map(|Drawn { entry, left, light, dot, mut stand }| {
                let is_held = held.as_ref() == Some(&entry.key);
                let carried = Carried { entry: entry.clone(), plate: stand.plate, window: id, at: Point::default() };
                stand.size.height = high;
                let is_asked = asked.as_ref() == Some(&entry.key);
                let key = entry.key.clone();
                let ask = cx.listener(move |this, (): &(), window, cx| this.ask(&key, window, cx));
                let launcher = launcher(entry.clone(), stand).dot(dot).dark(is_asked);
                div()
                    .id(SharedString::from(format!("page-{}", entry.key)))
                    .absolute()
                    .bottom_0()
                    .left(px(left))
                    .when(light < 1., |this| this.opacity(light))
                    .when(is_held, |this| this.opacity(0.25))
                    .on_drag(carried, Carried::lift)
                    .child(launcher.on_menu(move |window, cx| ask(&(), window, cx)))
            })
            .collect();
        let at_row = self.row.clone();
        let find = canvas(move |bounds, _, _| at_row.set(bounds), |_, (), _, _| {});
        let row = div()
            .relative()
            .flex_none()
            .w(fit.width())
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
                .w(self.stands.room - fit.beside() * 2.)
                .overflow_x_scroll()
                .track_scroll(&self.scroll)
                .child(row)
                .into_any_element(),
            false => row.into_any_element(),
        };
        // Whatever is between two icons or above a small one belongs to the bar, so a click there isn't one beside it.
        let reach = div()
            .id("reach")
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(high)
            .occlude()
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let at = (event.position.x - this.row.get().left()).as_f32() / fit.slot;
                let under = (at >= 0.).then_some(at as usize);
                if !this.is_over || this.under != under || fit.grows > 1. {
                    (this.is_over, this.under) = (true, under);
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, is_over: &bool, _, cx| {
                if !is_over && this.is_over {
                    (this.is_over, this.under) = (false, None);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, _: &Carried, window, cx| this.put_down(window, cx)));
        let pane = div().absolute().top_0().bottom_0().left(from).right(-to);
        div()
            .id("bar")
            .relative()
            .h(fit.height())
            .px(fit.beside())
            .on_drag_move(cx.listener(Self::carry))
            .child(pane.child(dock_glass(fit.radius())))
            .child(reach)
            .child(row)
            .children(name)
            .into_any_element()
    }

    /// The name of the icon below the pointer, which points at it.
    fn name(
        &mut self,
        icons: &[Drawn],
        fit: Fit,
        wave: Wave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        const ROOM: Pixels = px(240.);
        let is_busy = self.carrying.is_some() || self.asked.is_some();
        let under = self.under.filter(|_| !is_busy).and_then(|index| icons.get(index));
        if let Some(icon) = under {
            (self.name, self.named) = (icon.entry.key.clone(), Moving::at_rest(1.));
        } else {
            self.named.send(0., NAME_GOES, cx);
        }
        let light = self.named.at(window, cx);
        let icon = icons.iter().find(|icon| light > 0. && icon.entry.key == self.name)?;
        let (middle, scale) = wave.tile(icon.left);
        // Words between two pixels aren't sharp.
        let unit = window.scale_factor();
        let middle = px(((middle + self.scroll.offset().x.as_f32()) * unit).round() / unit);
        // It is above the bar, and above an icon that is higher than that. It jumps with it.
        let tip = (fit.height() + px(1.)).max(px((fit.slot - 4.) * scale + UNDER_TILES)) - icon.stand.moved.y;
        let tip = px((tip.as_f32() * unit).round() / unit);
        let row = self.row.get();
        let points_at =
            Bounds::new(point(row.left() - self.scroll.offset().x + middle, row.bottom() - tip), size(px(0.), px(0.)));
        let style = cx.style();
        let name = div()
            .on_glass(glass(NAME_ROUND).thick(0.35).points_at(points_at))
            .px(px(14.5))
            .py(px(4.))
            .text_body(&style)
            .text_color(style.colors.text)
            .whitespace_nowrap()
            .child(div().relative().child(icon.entry.name.clone()));
        let name = div().w(ROOM).flex().justify_center().opacity(light).child(name);
        let place = div().absolute().left(fit.beside() + middle - ROOM / 2.).bottom(tip + px(ARROW));
        Some(place.child(name).into_any_element())
    }

    /// Paints the icons as large as they get, one after the other, while nobody waits for that.
    fn prepare(&mut self, entries: &[Entry], fit: Fit, window: &Window, cx: &mut Context<Self>) {
        const BETWEEN: Duration = Duration::from_millis(40);
        let largest = px(fit.plate * fit.grows);
        let mut icons: Vec<_> = entries.iter().map(|entry| entry.icon).collect();
        icons.retain(|icon| !AppIcon::is_ready(*icon, largest, window, cx));
        if fit.grows == 1. || icons.is_empty() || self.prepares.is_some() {
            return;
        }
        self.prepares = Some(cx.spawn_in(window, async move |this, cx| {
            for icon in icons {
                cx.background_executor().timer(BETWEEN).await;
                cx.update(|window, cx| AppIcon::prepare(icon, largest, window, cx)).ok();
            }
            this.update(cx, |this, _| this.prepares = None).ok();
        }));
    }

    /// Something from the bar is over it, or beside it, where it does not go anywhere.
    fn carry(&mut self, event: &DragMoveEvent<Carried>, _: &mut Window, cx: &mut Context<Self>) {
        let key = event.drag(cx).entry.key.clone();
        let (at, row) = (event.event.position, self.row.get());
        let is_near = (row.top() - NEAR..row.bottom() + NEAR).contains(&at.y);
        let entries = all(cx);
        let slot = Self::fit(self.stands.room, entries.len(), cx).slot;
        let index = ((at.x - row.left()).as_f32() / slot).floor().max(0.) as usize;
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

fn launcher(entry: Entry, stand: Stand) -> Launcher {
    let again = entry.clone();
    let id = SharedString::from(format!("open-{}", entry.key));
    Launcher::new(id, entry.icon, entry.name, stand, move |event, _, cx| {
        match event.modifiers().secondary(cx) && again.is_whole {
            true => open_apart(&again.key, cx),
            false => leads::open(&again.key, cx),
        }
    })
    .waiting(entry.waiting)
}

/// Something on its way to another place on the bar.
#[derive(Clone)]
struct Carried {
    entry: Entry,
    plate: Pixels,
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
        // The pointer holds it in its middle.
        let place = self.at - point(self.plate / 2., self.plate / 2.);
        let plate = AppIcon::new(self.entry.icon, self.plate);
        div().pl(place.x.max(px(0.))).pt(place.y.max(px(0.))).child(plate)
    }
}
