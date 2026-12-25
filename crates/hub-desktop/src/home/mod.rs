//! Where you start: what the hub chose for this person and this moment, and the menu.
//!
//! [`front`] knows what that is and keeps it still while somebody looks. [`things`] draws each of them, [`by_hand`] is
//! what somebody can change about them, [`bar`] the top of the window, and [`dock`] the menu at the bottom, which is the
//! only one that has a place of its own.
//! A photo is one of the things too: it can be behind all the others, a picture among them, or not there.
//!
//! Anybody in the room can look at it. So it shows nothing that somebody wrote, and of what is private only that there is
//! something.

mod bar;
mod by_hand;
mod dock;
pub mod front;
mod things;

use std::{cell::Cell, rc::Rc, time::Duration, time::Instant};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Pixels, Point, ScrollHandle, Task,
    Window, canvas, div, px,
};
use hub_app::{Account, Badges, keep_clear, on_arrangement, on_doing, on_windows_change};
use hub_chat_ui::AtHand;
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize};
use hub_day_ui::{Folded, Today, Whole};
use hub_files_ui::PhotoOfTheDay;
use hub_messages_ui::SharingPill;
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, Backdrop, RightClickMenu, Scrolls, Shape, flow, has_scene, high, mark, melt, motion::Fades,
    over_photo, smooth,
};

use crate::{
    desktop::Going,
    look,
    remember::{self, Person},
    updates,
};
use by_hand::Held;
use dock::Drawn;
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
const COLUMN: Pixels = px(300.);
const WIDEST: Pixels = px(420.);
/// How much room the welcome needs.
const HEADLINE: Pixels = px(560.);
/// Between the columns, and between what is in them.
const BETWEEN: Pixels = px(16.);
const BELOW: Pixels = px(8.);
/// How high the top of the window is, and the row of the menu.
const BAR: f32 = 48.;
const ROW: f32 = 86.;
/// What the menu has below and above it.
const UNDER: Pixels = px(16.);
const OVER: Pixels = px(12.);
/// What is behind the page begins to melt so far above the first words.
const ABOVE: Pixels = px(116.);

/// Longer than the sheet takes to go up or down.
const GLIDES: Duration = Duration::from_millis(260);
/// So long the first things wait for each other once it is known which ones there are, so that they come together and
/// nothing is pushed aside.
const TOGETHER: Duration = Duration::from_millis(2500);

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
    /// Whether what belongs behind the page is there.
    is_set: bool,
    /// The things wait for each other until then.
    patient_until: Option<Instant>,
    /// Whether they were all there since somebody came here.
    is_there: bool,
    /// The most things that there were in this turn and this much room, so that no column goes away while somebody looks.
    most: (usize, Pixels, usize),
    /// What is pulled up over the page.
    up: Option<Up>,
    /// What was there before that.
    was: Option<Up>,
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
    /// What somebody is dragging in the menu.
    carrying: Option<dock::Carrying>,
    row: Rc<Cell<dock::Row>>,
    row_focus: FocusHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Up {
    /// Everything that needs somebody.
    Notices,
    /// Everything there is to open that is not in the menu.
    More,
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
        on_arrangement(cx, |_, cx| cx.notify());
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
        // A button that is gone after a click takes the keyboard with it, and Escape would no longer let down what is up.
        cx.on_focus_lost(window, |this, window, cx| {
            if this.up.is_some() {
                window.focus(&this.focus, cx);
            }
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
            is_set: false,
            patient_until: None,
            is_there: false,
            most: Default::default(),
            up: None,
            was: None,
            glides: None,
            held_at: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            melts: Rc::default(),
            known: remember::people(),
            carrying: None,
            row: Rc::default(),
            row_focus: cx.focus_handle(),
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
        if self.patient_until.is_none() {
            self.patient_until = Some(Instant::now() + TOGETHER);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TOGETHER).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        let things = self.front.read(cx).things();
        let behind = things.iter().find(|placed| placed.size == HomeSize::Background).map(|placed| placed.thing.kind);
        let behind = match behind {
            // The last photo is gone, and the hub has not said yet what takes its place.
            Some(HomeKind::Photo) if self.photo.read(cx).is_empty() => Some(HomeKind::Theme),
            behind => behind,
        };
        look::set_scene_on_home(behind == Some(HomeKind::Theme), cx);
        let pixels = window.viewport_size().width.as_f32() * window.scale_factor();
        let photo = match behind {
            Some(HomeKind::Photo) => match self.photo.update(cx, |photo, cx| photo.scene(pixels, cx)) {
                Some(scene) => Some(scene),
                // It is on its way.
                None => return self.backdrop.update(cx, |backdrop, cx| backdrop.wait_for_photo(window, cx)),
            },
            _ => None,
        };
        self.is_set = true;
        self.is_on_picture = photo.is_some() || (behind == Some(HomeKind::Theme) && has_scene(cx));
        // How a photo lies in the window depends on where the page begins, so they come together.
        if photo.is_some() && !self.is_there {
            return self.backdrop.update(cx, |backdrop, cx| backdrop.wait_for_photo(window, cx));
        }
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
        self.was = std::mem::replace(&mut self.up, up);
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
        // Whoever opens the menu goes on from there.
        if up == Some(Up::Notices) {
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
        let count = |is: fn(&HomePlaced) -> bool| on_page.iter().filter(|(_, placed)| is(placed)).count();
        let has_day = count(is_headline) > 0;
        let turn = self.front.read(cx).turn();
        let count = count(|placed| placed.size != HomeSize::Large);
        self.most = match self.most {
            (before, room, most) if (before, room) == (turn, whole) => (turn, whole, most.max(count)),
            _ => (turn, whole, count),
        };
        let Columns { count: columns, width: column, day } = Columns::new(whole, self.most.2, has_day);
        let mut is_all = self.is_set && self.today.read(cx).has_day();
        let mut page = flow("things", whole)
            .gaps(BETWEEN, BELOW)
            .columns(columns, column)
            .turn(turn)
            .from_bottom(self.is_on_picture);
        for (index, placed) in on_page {
            let across = match placed.size {
                HomeSize::Large if is_headline(placed) => day,
                HomeSize::Large => columns,
                _ => 1,
            };
            let width = if across >= columns { whole } else { (column + BETWEEN) * across as f32 - BETWEEN };
            let Some(content) = self.draw_thing(placed, width, window, cx) else {
                // What a later hub knows about never comes.
                is_all &= placed.thing.kind == HomeKind::Other;
                continue;
            };
            let content = self.by_hand(placed, index, width, content, window, cx);
            let shape = if placed.size == HomeSize::Small { Shape::Line } else { Shape::Card };
            page = page.thing(across, shape, things::name(&placed.thing), content);
        }
        let was_there = self.is_there;
        self.is_there |= self.patient_until.is_some_and(|until| is_all || Instant::now() >= until);
        if self.is_there && !was_there {
            mark("Home has its first page");
            cx.defer_in(window, Self::set_the_scene);
        }
        self.is_there.then(|| page.into_any_element())
    }
}

/// The welcome is as wide as its words, and something else can stand beside it.
fn is_headline(placed: &HomePlaced) -> bool {
    placed.thing.kind == HomeKind::Day && placed.size == HomeSize::Large
}

#[derive(Debug, PartialEq)]
struct Columns {
    count: usize,
    /// How wide each one is.
    width: Pixels,
    /// How many of them the welcome takes.
    day: usize,
}

impl Columns {
    /// `things` is how many are for them, without the welcome.
    fn new(room: Pixels, things: usize, has_day: bool) -> Self {
        let of = |width: Pixels| ((room + BETWEEN) / (width + BETWEEN)).floor() as usize;
        // They get wider before there are more than four.
        let fit = of(COLUMN).min(4).max(of(WIDEST)).max(1);
        // If there is enough for all of them, they take all of the room.
        let width = |count: usize| {
            let wide = ((room + BETWEEN) / count as f32 - BETWEEN).floor();
            if count == fit { wide } else { wide.min(WIDEST) }
        };
        let day = |count: usize| {
            let takes = ((HEADLINE + BETWEEN) / (width(count) + BETWEEN)).ceil() as usize;
            if has_day { takes.clamp(1, count) } else { 0 }
        };
        let count = match fit.min((things + day(fit)).max(1)) {
            // One alone below the others looks lost.
            count if count > 2 && !has_day && things == count + 1 => count - 1,
            count => count,
        };
        Self { count, width: width(count), day: day(count) }
    }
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
    /// Whether everything here is written in white, because there is a picture behind it.
    pub fn is_on_picture(&self) -> bool {
        self.is_on_picture
    }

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
        // The page keeps this much free for the menu, whatever that does, and goes on below it if it is longer. Where the
        // menu is as wide as the page, it ends behind it, so that no half of a line looks out below.
        let row = high(ROW) + OVER + UNDER;
        let Drawn { menu, is_covered, grows } =
            self.dock(room + INNER * 2., whole.height - high(BAR) - row, window, cx);
        let ends = if is_covered { row / 2. } else { px(0.) };
        keep_clear(row + grows, window, cx);
        let menu = div().absolute().bottom(UNDER).left_0().right_0().flex().justify_center().child(menu);
        let is_on_picture = self.is_on_picture;
        let shelf = div()
            .relative()
            .flex_none()
            .px(edge - INNER)
            .when(is_on_picture, |this| this.child(self.melting()))
            .child(smooth("notices").folded(self.up != Some(Up::Notices)).child(notices))
            // From the first moment on they are where they stay.
            .children(things.map(|things| {
                smooth("things").from_bottom(is_on_picture).folded(self.up == Some(Up::Notices)).child(things)
            }));
        // Some of the picture is always to be seen. Without one, the page stands a little above the middle.
        let above = match (is_on_picture, is_narrow) {
            (true, true) => px(150.),
            (true, false) => px(24.),
            (false, _) => px(8.),
        };
        let above = div()
            .id("above")
            .flex_none()
            .min_h(above)
            .flex_grow(1.)
            // A click beside what is up lets it down.
            .when(self.up.is_some(), |this| {
                this.on_click(cx.listener(|this, _, window, cx| this.pull(None, window, cx)))
            });
        let below = (!is_on_picture).then(|| div().flex_grow(1.6));
        let page = div()
            .id("page")
            .flex_1()
            .min_h_0()
            .scrolls()
            .track_scroll(&self.scroll)
            .child(div().flex().flex_col().min_h_full().pb(row - ends).child(above).child(shelf).children(below));
        // A click beside the menu lets it down, and does nothing else.
        let is_behind = self.up == Some(Up::More);
        let beside = is_behind.then(|| {
            let close = cx.listener(|this, _, window, cx| this.pull(None, window, cx));
            div().id("beside").absolute().inset_0().occlude().on_click(close)
        });
        let page = div().relative().flex().flex_col().flex_1().min_h_0().mb(ends).child(page).children(beside);
        let dark = if cx.style().dark { 0.3 } else { 0.07 };
        let shade = div().absolute().inset_0().bg(gpui_kit::black().opacity(dark)).shown("shade", is_behind);
        let lets_go = cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if this.up.is_some() && event.keystroke.key == "escape" {
                this.pull(None, window, cx);
                cx.stop_propagation();
            }
        });
        let hands = self.hands();
        div()
            .id("home")
            .track_focus(&self.focus)
            .on_key_down(lets_go)
            // Whoever moves the pointer is looking.
            .on_mouse_move(cx.listener(|this, _, _, cx| this.front.update(cx, |front, _| front.touch())))
            .right_click_menu(move |window, cx| by_hand::page_menu(&hands, window, cx))
            .on_drop(cx.listener(|this, held: &Held, _, cx| this.drop_it(held, cx)))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .text_color(cx.style().colors.text)
            .when(is_on_picture && self.is_there, |this| this.child(melt(self.melts.clone(), window, cx)))
            .child(div().relative().flex_none().child(self.bar(window, cx)))
            .child(page)
            .child(shade)
            .child(menu)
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
        let count = |room: f32, things: usize| Columns::new(px(room), things, false).count;
        assert_eq!(count(1260., 1), 1);
        assert_eq!(count(1260., 3), 3);
        assert_eq!(count(1260., 4), 4);
        assert_eq!(count(1000., 4), 2, "not three and one");
        assert_eq!(count(1260., 5), 3, "not four and one");
        assert_eq!(count(500., 5), 1);
        // One thing in a wide window is not as wide as that.
        assert_eq!(Columns::new(px(1200.), 1, false).width, WIDEST);
        assert_eq!(Columns::new(px(500.), 1, false).width, px(500.));
        // Those that fill it end where it ends.
        assert_eq!(Columns::new(px(1800.), 4, false), Columns { count: 4, width: px(438.), day: 0 });
        assert_eq!(count(2440., 7), 5);
    }

    #[test]
    fn something_stands_beside_the_welcome_if_there_is_room() {
        let columns = |room: f32| Columns::new(px(room), 4, true);
        assert_eq!((columns(1800.).count, columns(1800.).day), (4, 2));
        assert_eq!((columns(1184.).count, columns(1184.).day), (3, 2));
        assert_eq!((columns(900.).count, columns(900.).day), (2, 2));
        assert_eq!((columns(400.).count, columns(400.).day), (1, 1));
        // A page with little on it does not have empty columns.
        assert_eq!(Columns::new(px(1800.), 1, true).count, 3);
    }
}
