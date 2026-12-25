//! Where you start: what the hub chose for this person and this moment, and every page there is.
//!
//! [`front`] knows what the hub chose, and keeps it still while somebody looks. [`tiles`] finds a place for each thing,
//! [`things`] draws them, and [`by_hand`] is what somebody can change about them. [`bar`] is the top of the window, and
//! [`dock`] the row with every page at the bottom, which is the only thing that has a place of its own.
//! A photo is one of the things too: it can be behind all the others, a tile among them, or not there.
//!
//! Anybody in the room can look at it. So it shows nothing that somebody wrote, and of what is private only that there is
//! something.

mod bar;
mod by_hand;
mod dock;
pub mod front;
mod things;
mod tiles;

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, BoxShadow, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle, KeyDownEvent,
    Pixels, Point, ScrollHandle, SharedString, Size, SpringAnimation, Task, Window, black, div, linear_color_stop,
    linear_gradient, px, size,
};
use hub_app::{Account, Badges, keep_clear, on_arrangement, on_doing, on_windows_change};
use hub_chat_ui::AtHand;
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize};
use hub_day_ui::{Closed, Today, Whole};
use hub_files_ui::PhotoOfTheDay;
use hub_messages_ui::SharingPill;
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, Backdrop, Grid, RightClickMenu, Scrolls, TILE_RADIUS, glass, has_scene, high, mark, mosaic,
    motion::{ARRIVE, GLIDE, Rise},
    over_photo, paper, raised,
};

use crate::{
    desktop::Going,
    look,
    remember::{self, Person},
    updates,
};
use by_hand::Held;
use dock::{Dock, Stands};
use front::Front;
use tiles::{CLOSES, Laid, Spread};

/// Between the tiles and the edges, in a narrow window that has no room to give away, and in a wide one with plenty.
const EDGE: Pixels = px(28.);
const CLOSE: Pixels = px(14.);
/// Narrower than this, it is a window at the edge of the screen.
const NARROW: Pixels = px(620.);
/// The page and the bar get as wide as this. In a wider window they stand in the middle.
const WIDEST: Pixels = px(1240.);
/// So many tiles are side by side at most.
const COLUMNS: usize = 4;
/// Between two tiles.
const GAP: Pixels = px(12.);
/// The least that a tile is wide, and in a narrow window.
const COLUMN: Pixels = px(226.);
const SLIM: Pixels = px(165.);
/// How high a tile is, and how many rows there are where they fit.
const LOWEST: f32 = 100.;
const HIGHEST: f32 = 128.;
const ROWS: f32 = 3.;
/// How high the top of the window is, and what is above the tiles.
const BAR: f32 = 48.;
const HEADLINE: f32 = 150.;
/// What the bar has below and above it.
const UNDER: Pixels = px(16.);
const OVER: Pixels = px(14.);
/// How wide the notifications are.
const NOTICES: Pixels = px(420.);

/// Longer than the notifications take to go away.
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
    dock: Entity<Dock>,
    /// Whether something dark is behind the page, so that its words are light.
    is_on_picture: bool,
    /// Whether what belongs behind the page is there.
    is_set: bool,
    /// The things wait for each other until then.
    patient_until: Option<Instant>,
    /// Whether they were all there since somebody came here.
    is_there: bool,
    /// Where the tiles are.
    laid: Laid,
    /// Whether everything that needs somebody is over the page.
    has_notices: bool,
    /// While that goes away.
    glides: Option<Task<()>>,
    /// Until the tiles close the hole that another one has left.
    closes: Option<Task<()>>,
    spread: Spread,
    /// Where in the tile the pointer took hold of it.
    held_by: Rc<Cell<Point<Pixels>>>,
    /// A tile that somebody has just let go of, and where.
    lands: Option<(SharedString, Point<Pixels>)>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Everybody who uses this computer.
    known: Vec<Person>,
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
        cx.subscribe_in(&whole, window, |this, _, Closed, window, cx| this.show_notices(false, window, cx)).detach();
        // A button that is gone after a click takes the keyboard with it, and Escape would no longer close them.
        cx.on_focus_lost(window, |this, window, cx| {
            if this.has_notices {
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
            dock: cx.new(Dock::new),
            is_on_picture: has_scene(cx),
            is_set: false,
            patient_until: None,
            is_there: false,
            laid: Laid::default(),
            has_notices: false,
            glides: None,
            closes: None,
            spread: Spread::default(),
            held_by: Rc::default(),
            lands: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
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
        let is_on_picture = self.is_on_picture;
        self.backdrop.update(cx, |backdrop, cx| match is_on_picture {
            true => backdrop.show(photo, window, cx),
            false => backdrop.clear(cx),
        });
    }

    /// Opens or closes everything that needs somebody, over the page.
    fn show_notices(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_notices == is_open {
            return;
        }
        self.has_notices = is_open;
        self.glides = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GLIDES).await;
            let _ = this.update(cx, |this, cx| {
                this.glides = None;
                if !this.has_notices {
                    this.whole.update(cx, |whole, cx| whole.show_private(false, cx));
                }
                cx.notify();
            });
        }));
        if is_open {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Whether everything here is written in white, because there is a picture behind it.
    pub fn is_on_picture(&self) -> bool {
        self.is_on_picture
    }

    /// Everything that was chosen. `room` is how much there is for it, of which the tiles take as many rows as they need.
    fn things(&mut self, room: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let placed = self.front.read(cx).things();
        let on_page = placed.iter().enumerate().filter(|(_, placed)| placed.size != HomeSize::Background);
        let (there, missing): (Vec<_>, Vec<_>) = on_page.partition(|(_, placed)| self.has(&placed.thing, cx));
        // What a later hub knows about never comes.
        let is_all = missing.iter().all(|(_, placed)| placed.thing.kind == HomeKind::Other);
        let is_all = is_all && self.is_set && self.today.read(cx).has_day();
        let was_there = self.is_there;
        self.is_there |= self.patient_until.is_some_and(|until| is_all || Instant::now() >= until);
        if !self.is_there {
            return None;
        }
        if !was_there {
            mark("Home has its first page");
        }
        let (headline, tiles): (Vec<(usize, &HomePlaced)>, Vec<_>) =
            there.into_iter().partition(|(_, placed)| placed.thing.kind == HomeKind::Day);
        let columns = columns(room.width, window);
        let height = room.height - high(HEADLINE) + GAP;
        let grid = grid(size(room.width, height), columns);
        let rows = (height / (grid.cell.height + GAP)).floor().max(2.) as usize;
        let shapes = tiles.iter().map(|(_, placed)| (things::name(&placed.thing), self.shapes(placed, cx)));
        let filled = self.laid.lay((columns, rows), shapes.collect());
        if !self.laid.has_hole() {
            self.closes = None;
        } else if self.closes.is_none() {
            self.closes = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(CLOSES).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            }));
        }
        self.spread.grid = Some(grid);
        self.spread.places = tiles.iter().map(|(index, _)| *index).collect();
        let mut page = mosaic("things", grid, &filled).from_bottom(self.is_on_picture);
        page = page.lands(self.lands.take(), |cx| ground(TILE_RADIUS, true, cx)).tells_origin(&self.spread.origin);
        page = page.leaves(|cx| ground(TILE_RADIUS, false, cx));
        for ((_, placed), cell) in tiles.into_iter().zip(&filled.cells) {
            let room = grid.size(cell.across, cell.down);
            let content = self.draw_thing(placed, room, window, cx).unwrap_or_else(|| div().into_any_element());
            let content = self.by_hand(placed, Some(room), content, window, cx);
            page = page.tile(things::name(&placed.thing), *cell, self.ground_of(placed, cx), content.size_full());
        }
        let headline = headline.into_iter().next().map(|(_, placed)| {
            let corner = self.corner(placed, cx);
            let content = self.headline(placed.size, corner, window.viewport_size().width, cx);
            let content = self.by_hand(placed, None, content, window, cx);
            let content = div().relative().min_w_0().children(self.is_on_picture.then(dusk)).child(content);
            div().flex().w(room.width).pl(px(4.)).pb(px(18.)).child(content).rise_for(ARRIVE, 14., "headline", 0)
        });
        Some(div().flex().flex_col().children(headline).child(page).into_any_element())
    }

    /// Everything that needs somebody, at the upper right, where the bell is.
    fn notices(&self, room: Size<Pixels>, edge: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_notices && self.glides.is_none() {
            return None;
        }
        const INSIDE: Pixels = px(16.);
        let width = NOTICES.min(room.width);
        self.whole.update(cx, |all, _| all.set_width(width - INSIDE * 2.));
        // A click beside them closes them, and does nothing else.
        let close = cx.listener(|this, _, window, cx| this.show_notices(false, window, cx));
        let beside = self.has_notices.then(|| div().id("beside").absolute().inset_0().occlude().on_click(close));
        let all = div().id("all-notices").relative().max_h(room.height).rounded(TILE_RADIUS).p(INSIDE);
        let all = all.scrolls().child(self.whole.clone());
        let is_open = if self.has_notices { 1. } else { 0. };
        let panel = div()
            .absolute()
            .top(high(BAR))
            .right(edge)
            .w(width)
            .occlude()
            .rounded(TILE_RADIUS)
            .child(ground(TILE_RADIUS, true, cx))
            .child(all)
            .with_spring("notices", SpringAnimation::new(GLIDE).to(is_open).from(0.), |this, t| {
                this.opacity(t.clamp(0., 1.)).mt(px(-14. * (1. - t)))
            });
        Some(div().absolute().inset_0().children(beside).child(panel).into_any_element())
    }

    fn draw(&mut self, edge: Pixels, dock: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let whole = window.viewport_size();
        let is_on_picture = self.is_on_picture;
        self.let_go(window, cx);
        // The page goes on behind the bar if it is longer than the window.
        let room = size(whole.width - edge * 2., whole.height - high(BAR) - dock);
        let things = self.things(room, window, cx);
        // Some of the picture is always to be seen. Without one, the page stands a little above the middle.
        let above = div().flex_none().min_h(px(if is_on_picture { 24. } else { 8. })).flex_grow(1.);
        let below = (!is_on_picture).then(|| div().flex_grow(1.6));
        let shelf = div().flex_none().px(edge).children(things);
        let page = div().flex().flex_col().min_h_full().pb(dock).child(above).child(shelf).children(below);
        let page = div().id("page").flex_1().min_h_0().scrolls().track_scroll(&self.scroll).child(page);
        let lets_go = cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if this.has_notices && event.keystroke.key == "escape" {
                this.show_notices(false, window, cx);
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
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Held>, _, cx| {
                let held = event.drag(cx);
                let (thing, middle) = (held.thing(), held.middle(event.event.position));
                this.hold_over(thing, middle, cx);
            }))
            .on_drop(cx.listener(|this, held: &Held, window, cx| this.drop_it(held, window, cx)))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .text_color(cx.style().colors.text)
            .when(is_on_picture, |this| this.child(shade()))
            .child(div().relative().flex_none().child(self.bar(window, cx)))
            .child(page)
            .children(self.notices(size(room.width, room.height - GAP), edge, cx))
            .into_any_element()
    }
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = window.viewport_size().width;
        let edge = if width < NARROW { CLOSE } else { EDGE };
        let edge = edge.max(((width - hub_ui::wide(WIDEST.as_f32())) / 2.).floor());
        let is_on_picture = self.is_on_picture;
        let is_over_page = self.scroll.max_offset().y + self.scroll.offset().y > px(2.);
        let stands = Stands { room: width - edge * 2., is_on_picture, is_over_page };
        let dock = self.dock.update(cx, |dock, cx| dock.stand(stands, cx)) + UNDER + OVER;
        keep_clear(dock, window, cx);
        let page = match is_on_picture {
            // It is dark behind all of it, whether the app is light or dark.
            true => over_photo(cx, |cx| self.draw(edge, dock, window, cx)).into_any_element(),
            false => self.draw(edge, dock, window, cx),
        };
        let dock = div().absolute().bottom(UNDER).left_0().right_0().flex().justify_center().child(self.dock.clone());
        div().relative().size_full().child(page).child(dock)
    }
}

/// What a tile, the bar and everything else on Home lies on: glass where there is a picture to see through it, and paper
/// otherwise. It is `thick` where words can be behind it.
fn ground(radius: Pixels, is_thick: bool, cx: &App) -> AnyElement {
    match cx.style().on_photo {
        _ if is_thick => raised(radius).into_any_element(),
        true => glass(radius).into_any_element(),
        false => paper(radius).into_any_element(),
    }
}

/// The picture gets a little darker where words stand on it, at the top and from the greeting on down.
fn shade() -> impl IntoElement {
    let dark = |to: f32, from: f32, until: f32| {
        linear_gradient(to, linear_color_stop(black().opacity(0.), from), linear_color_stop(black().opacity(until), 1.))
    };
    let top = div().absolute().top_0().left_0().right_0().h(px(150.)).bg(dark(0., 0., 0.34));
    div().absolute().inset_0().child(top).child(div().absolute().inset_0().bg(dark(180., 0.2, 0.42)))
}

/// And a little more right behind the greeting, for pictures with small lights or branches there. It has no edge that
/// anybody could see.
fn dusk() -> impl IntoElement {
    let dark = BoxShadow::new(px(0.), px(0.), black().opacity(0.34)).blur_radius(px(56.));
    div().absolute().top(px(20.)).bottom(px(4.)).left(px(-20.)).right(px(8.)).rounded(px(40.)).shadow(vec![dark])
}

/// How many tiles fit beside each other.
fn columns(room: Pixels, window: &Window) -> usize {
    let least = if window.viewport_size().width < NARROW { SLIM } else { COLUMN };
    (((room + GAP) / (hub_ui::wide(least.as_f32()) + GAP)).floor() as usize).clamp(1, COLUMNS)
}

fn grid(room: Size<Pixels>, columns: usize) -> Grid {
    let width = ((room.width + GAP) / columns as f32 - GAP).floor();
    let height = high((width.as_f32() * 0.42).clamp(LOWEST, HIGHEST));
    // A little lower, if one more row is there without scrolling then.
    let height = height.min((room.height / ROWS - GAP).floor()).max(high(LOWEST));
    Grid { cell: size(width, height), gap: GAP }
}
