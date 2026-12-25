//! Where you start: what the hub chose for this person and this moment, and the dock.
//!
//! [`front`] knows what that is and keeps it still while somebody looks. [`things`] draws each of them, [`by_hand`] is
//! what somebody can change about them, and [`bar`] the top of the window. Nothing has a place of its own but the dock.
//! A photo is one of the things too: it can be behind all the others, a picture among them, or not there.
//!
//! Anybody in the room can look at it. So it shows nothing that somebody wrote, and of what is private only that there is
//! something.

mod bar;
mod by_hand;
pub mod front;
mod things;

use std::{cell::Cell, rc::Rc, time::Duration, time::Instant};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Pixels, Point, ScrollHandle, Task,
    Window, canvas, div, px,
};
use hub_app::{Account, Badges, on_doing, on_windows_change};
use hub_chat_ui::AtHand;
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize};
use hub_day_ui::{Folded, Today, Whole};
use hub_files_ui::PhotoOfTheDay;
use hub_messages_ui::SharingPill;
use hub_screens_ui::Screens;
use hub_ui::{ActiveStyle, Backdrop, RightClickMenu, flow, has_scene, melt, over_photo, smooth};

use crate::{
    apps,
    desktop::Going,
    dock::Dock,
    remember::{self, Person},
    updates,
};
use by_hand::Held;
use front::Front;

/// Between the words and the edges, in a narrow window that has no room to give away, and in a wide one with plenty.
const EDGE: Pixels = px(40.);
const CLOSE: Pixels = px(20.);
const FAR: Pixels = px(72.);
/// What a thing has around its words, to light up under the pointer.
const INNER: Pixels = px(12.);
/// Narrower than this, everything stands in one column, for a window at the edge of the screen.
const NARROW: Pixels = px(620.);
const SLIM: Pixels = px(960.);
const WIDE: Pixels = px(1500.);
/// The least and the most that a column is wide.
const COLUMN: Pixels = px(280.);
const WIDEST: Pixels = px(420.);
/// Between the columns, and between what is in them.
const BETWEEN: Pixels = px(16.);
const BELOW: Pixels = px(8.);
/// How high one row of the dock is.
const ROW: Pixels = px(74.);
/// What is behind the page begins to melt so far above the first words.
const ABOVE: Pixels = px(116.);

/// Longer than the sheet takes to go up or down.
const GLIDES: Duration = Duration::from_millis(260);
/// So long the first things wait for each other, so that they come together and nothing is pushed aside.
const TOGETHER: Duration = Duration::from_millis(600);

pub struct Home {
    backdrop: Entity<Backdrop>,
    front: Entity<Front>,
    photo: Entity<PhotoOfTheDay>,
    today: Entity<Today>,
    screens: Entity<Screens>,
    at_hand: Entity<AtHand>,
    /// That others see where this person is right now, which should never be a surprise.
    sharing: Entity<SharingPill>,
    whole: Entity<Whole>,
    /// Whether something dark is behind the page, so that its words are light.
    is_on_picture: bool,
    /// When somebody came here, and whether everything was there since.
    opened: Instant,
    is_there: bool,
    /// What is pulled up over the page.
    up: Option<Up>,
    /// While it goes up or down.
    glides: Option<Task<()>>,
    /// Where the pointer was when what it holds got its last place.
    held_at: Option<Point<Pixels>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// How far down the window the picture begins to melt.
    melts: Rc<Cell<Pixels>>,
    /// Everybody who uses this computer.
    known: Vec<Person>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Up {
    /// Everything that needs somebody.
    Notices,
    /// Everything there is to open.
    Apps,
}

impl EventEmitter<Going> for Home {}

impl Home {
    pub fn new(backdrop: Entity<Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        on_doing(cx);
        updates::on_news(cx);
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Badges>(|_, cx| cx.notify()).detach();
        on_windows_change(cx, |_, cx| cx.notify()).detach();
        hub_house_ui::follow_house(cx);
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        let dock = Dock::of(cx);
        cx.observe(&dock, |_, _, cx| cx.notify()).detach();
        let front = Front::of(cx);
        cx.observe_in(&front, window, |this, _, window, cx| this.set_the_scene(window, cx)).detach();
        let photo = cx.new(PhotoOfTheDay::new);
        cx.observe_in(&photo, window, |this, _, window, cx| this.set_the_scene(window, cx)).detach();
        // A larger window can show more of it.
        cx.observe_window_bounds(window, Self::set_the_scene).detach();
        let today = Today::of(cx);
        cx.observe(&today, |_, _, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            let is_open = window.is_window_active();
            this.front.update(cx, |front, cx| front.is_open(is_open, cx));
            this.today.update(cx, Today::improve);
        })
        .detach();
        front.update(cx, |front, cx| front.is_open(window.is_window_active(), cx));
        cx.on_release(|this, cx| this.front.update(cx, |front, cx| front.is_open(false, cx))).detach();
        let whole = cx.new(Whole::new);
        cx.subscribe_in(&whole, window, |this, _, Folded, window, cx| this.pull(None, window, cx)).detach();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOGETHER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        let mut home = Self {
            backdrop,
            front,
            photo,
            today,
            screens,
            at_hand: cx.new(AtHand::new),
            sharing: cx.new(SharingPill::new),
            whole,
            is_on_picture: has_scene(cx),
            opened: Instant::now(),
            is_there: false,
            up: None,
            glides: None,
            held_at: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            melts: Rc::default(),
            known: remember::people(),
        };
        home.set_the_scene(window, cx);
        home
    }

    /// Puts behind the page what belongs there: a photo, the scene of the theme, or nothing. Until that is known, what is
    /// there stays.
    fn set_the_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.front.read(cx).page().is_none() {
            return;
        }
        let things = self.front.read(cx).things();
        let behind = things.iter().find(|placed| placed.size == HomeSize::Background).map(|placed| placed.thing.kind);
        let pixels = window.viewport_size().width.as_f32() * window.scale_factor();
        let photo = match behind {
            Some(HomeKind::Photo) => match self.photo.update(cx, |photo, cx| photo.scene(pixels, cx)) {
                Some(scene) => Some(scene),
                // It is on its way.
                None if !self.photo.read(cx).is_empty() => return,
                None => None,
            },
            _ => None,
        };
        self.is_on_picture = photo.is_some() || (behind == Some(HomeKind::Theme) && has_scene(cx));
        let is_on_picture = self.is_on_picture;
        self.backdrop.update(cx, |backdrop, cx| match is_on_picture {
            true => backdrop.show(photo, window, cx),
            false => backdrop.clear(cx),
        });
    }

    /// Pulls something up over the page, or lets it down again.
    fn pull(&mut self, up: Option<Up>, window: &mut Window, cx: &mut Context<Self>) {
        if self.up == up {
            return;
        }
        self.up = up;
        self.glides = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GLIDES).await;
            let _ = this.update(cx, |this, cx| {
                this.glides = None;
                if this.up != Some(Up::Notices) {
                    this.whole.update(cx, |whole, cx| whole.show_private(false, cx));
                }
                cx.notify();
            });
        }));
        if up.is_some() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Everything that was chosen, in as many columns as fit. `room` is how much there is between the edges.
    fn things(&mut self, room: Pixels, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let placed = self.front.read(cx).things();
        let on_page: Vec<(usize, &HomePlaced)> =
            placed.iter().enumerate().filter(|(_, placed)| placed.size != HomeSize::Background).collect();
        // What lights up under the pointer goes beyond the words, which begin where everything else does.
        let whole = room + INNER * 2.;
        let side_by_side = on_page.iter().filter(|(_, placed)| placed.size != HomeSize::Large).count();
        let (columns, column) = columns(whole, side_by_side);
        let mut is_all = true;
        let mut page = flow("things", whole)
            .gaps(BETWEEN, BELOW)
            .columns(columns, column)
            .from_bottom(self.is_on_picture);
        for (index, placed) in on_page {
            let is_wide = placed.size == HomeSize::Large;
            let width = if is_wide { whole } else { column };
            let Some(content) = self.draw_thing(placed, width, window, cx) else {
                is_all = false;
                continue;
            };
            let content = self.by_hand(placed, index, width, content, cx);
            let name = things::name(&placed.thing);
            page = if is_wide { page.wide(name, content) } else { page.thing(name, content) };
        }
        self.is_there |= self.front.read(cx).page().is_some() && (is_all || self.opened.elapsed() >= TOGETHER);
        self.is_there.then(|| page.into_any_element())
    }
}

/// How many columns there are, and how wide each one is. `count` is how many things are for them.
fn columns(room: Pixels, count: usize) -> (usize, Pixels) {
    let fit = (((room + BETWEEN) / (COLUMN + BETWEEN)).floor() as usize).clamp(1, 4);
    let columns = match fit.min(count.max(1)) {
        // One alone below the others looks lost.
        fit if fit > 2 && count == fit + 1 => fit - 1,
        fit => fit,
    };
    let width = (room + BETWEEN) / columns as f32 - BETWEEN;
    // Where there is one because of a narrow window, it takes all of it.
    (columns, if fit == 1 { width } else { width.min(WIDEST) }.floor())
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.is_on_picture {
            // It is dark behind all of it, whether the app is light or dark.
            true => over_photo(cx, |cx| self.draw(window, cx)).into_any_element(),
            false => self.draw(window, cx).into_any_element(),
        }
    }
}

impl Home {
    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let whole = window.viewport_size();
        let is_narrow = whole.width < NARROW;
        let edge = match whole.width {
            width if width < NARROW => CLOSE,
            width if width < WIDE => EDGE,
            _ => FAR,
        };
        let room = whole.width - edge * 2.;
        self.let_go(cx);
        let things = self.things(room, window, cx);
        self.whole.update(cx, |all, _| all.set_width(room));
        let notices = div().px(INNER).pt(px(18.)).child(self.whole.clone());
        let home = cx.weak_entity();
        let pulls = move |turn: fn(Option<Up>) -> Option<Up>| -> Rc<dyn Fn(&mut Window, &mut App)> {
            let home = home.clone();
            Rc::new(move |window, cx| {
                let _ = home.update(cx, |home, cx| home.pull(turn(home.up), window, cx));
            })
        };
        let apps = apps::all_apps(room, pulls(|_| None), cx);
        let apps = div().px(INNER).pt(px(18.)).child(apps);
        let toggle = pulls(|up| (up != Some(Up::Apps)).then_some(Up::Apps));
        let (dock, rows) = apps::dock(room + INNER * 2., self.up == Some(Up::Apps), toggle, cx);
        // It stays where it is while the page moves, like the taskbar, unless that leaves too little of the page.
        let is_fixed = !is_narrow && rows * ROW < whole.height * 0.3;
        let dock = div().flex_none().px(edge - INNER).pt(px(12.)).pb(px(16.)).child(dock);
        let (fixed, moving) = if is_fixed { (Some(dock), None) } else { (None, Some(dock.mt_auto())) };
        let is_on_picture = self.is_on_picture;
        let shelf = div()
            .relative()
            .flex_none()
            .px(edge - INNER)
            .when(is_on_picture, |this| this.child(self.melting()))
            .child(smooth("notices").folded(self.up != Some(Up::Notices)).child(notices))
            .child(smooth("apps").folded(self.up != Some(Up::Apps)).child(apps))
            .child(smooth("things").folded(self.up.is_some()).children(things));
        // Some of the picture is always to be seen. Without one, the page begins close to the top.
        let above = match (is_on_picture, is_narrow) {
            (true, true) => px(150.),
            (true, false) => px(24.),
            (false, _) => (whole.height * 0.1).clamp(px(8.), px(110.)),
        };
        let above = div()
            .id("above")
            .flex_none()
            .min_h(above)
            .when(is_on_picture, |this| this.flex_1())
            // A click beside what is up lets it down.
            .when(self.up.is_some(), |this| {
                this.on_click(cx.listener(|this, _, window, cx| this.pull(None, window, cx)))
            });
        let page = div()
            .id("page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(div().flex().flex_col().min_h_full().child(above).child(shelf).children(moving));
        let lets_go = cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if this.up.is_some() && event.keystroke.key == "escape" {
                this.pull(None, window, cx);
            }
        });
        let home = cx.weak_entity();
        div()
            .id("home")
            .track_focus(&self.focus)
            .on_key_down(lets_go)
            // Whoever moves the pointer is looking.
            .on_mouse_move(cx.listener(|this, _, _, cx| this.front.update(cx, |front, _| front.touch())))
            .right_click_menu(move |_, cx| by_hand::page_menu(&home, cx))
            .on_drop(cx.listener(|this, held: &Held, _, cx| this.drop_it(held, cx)))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .text_color(cx.style().colors.text)
            .when(is_on_picture, |this| this.child(melt(self.melts.clone(), window, cx)))
            .child(div().relative().flex_none().child(self.bar(window, cx)))
            .child(page)
            .children(fixed)
    }

    /// Finds out where the picture begins to melt, which goes by where the first words are.
    fn melting(&self) -> impl IntoElement + use<> {
        let (melts, scroll) = (self.melts.clone(), self.scroll.clone());
        // The picture stays as it is while something slides over it.
        let backdrop = (self.up.is_none() && self.glides.is_none() && self.is_there).then(|| self.backdrop.clone());
        let find = move |bounds: gpui_kit::Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            melts.set(bounds.top() - ABOVE);
            let Some(backdrop) = backdrop else { return };
            let down = bounds.top() - ABOVE - scroll.offset().y;
            window.defer(cx, move |window, cx| {
                backdrop.update(cx, |backdrop, cx| backdrop.melt_from(Some(down), window, cx));
            });
        };
        canvas(find, |_, (), _, _| {}).absolute().inset_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_as_many_columns_as_things_that_fill_them() {
        let count = |room: f32, things: usize| columns(px(room), things).0;
        assert_eq!(count(1200., 1), 1);
        assert_eq!(count(1200., 3), 3);
        assert_eq!(count(1200., 4), 4);
        assert_eq!(count(900., 4), 2, "not three and one");
        assert_eq!(count(1200., 5), 3, "not four and one");
        assert_eq!(count(500., 5), 1);
        // One thing in a wide window is not as wide as that.
        assert_eq!(columns(px(1200.), 1).1, WIDEST);
        assert_eq!(columns(px(500.), 1).1, px(500.));
    }
}
