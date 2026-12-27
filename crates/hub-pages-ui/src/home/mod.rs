//! Where you start: what the hub chose for this person and this moment, and every page there is.
//!
//! It is made like the desktop of a Mac: a whole and sharp picture, with panes of clear glass on it. From top to bottom there
//! are the greeting with the day in a sentence, one row of panes, and the [`dock`] with every page.
//!
//! The panes are the widgets of `hub-widgets-ui`, the same as on a desktop that has room for them. [`Front`] knows what the
//! hub chose, and keeps it still while somebody looks. [`tiles`] is how wide they are, [`things`] draws them, and
//! [`by_hand`] is what somebody can do with them. [`bar`] is the top of the window.
//!
//! Anybody in the room can look at it. So it shows nothing that somebody wrote, and nothing private.

mod bar;
mod by_hand;
mod dock;
mod things;
mod tiles;

pub use by_hand::background_menu;

use std::{collections::HashMap, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BoxShadow, ClickEvent, Context, Entity, FocusHandle, KeyDownEvent, Pixels, Pose, ScrollHandle,
    Size, Window, black, div, posed, px, size,
};
use hub_app::{Account, Badges, keep_clear, on_doing, on_windows_change};
use hub_chat_ui::AtHand;
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize};
use hub_day_ui::{Closed, Today, Whole};
use hub_messages_ui::SharingPill;
use hub_tasks::Instant;
use hub_ui::{
    ActiveStyle, Backdrop, RightClickMenu, Scrolls, TILE_RADIUS, clear_glass, high, leads_back, mark,
    motion::{Appears, SIDEBAR},
    over_photo, paper, raised, shelf, stand,
};

use crate::{
    behind::Behind,
    device::{Leaves, UpdateIsHere, device},
    sections::on_places,
};
use dock::{Dock, Stands};
use hub_day_ui::Front;
use hub_views::home::panes;
use hub_widgets_ui::{Face, HIGH_ON_HOME, Kind};

/// Between the panes and the edges, in a narrow window that has no room to give away, and in a wide one with plenty.
const EDGE: Pixels = px(24.);
const CLOSE: Pixels = px(14.);
/// Narrower than this, it is a window at the edge of the screen.
const NARROW: Pixels = px(620.);
/// The page and the bar get as wide as this. In a wider window they stand in the middle.
const WIDEST: Pixels = px(1480.);
/// Between two panes.
const GAP: Pixels = px(16.);
/// How high the top of the window is, and the greeting with some of the picture above it.
const BAR: f32 = 48.;
const HEADLINE: f32 = 200.;
/// What the bar has below and above it.
const UNDER: Pixels = px(12.);
const OVER: Pixels = px(16.);
/// How wide the notifications are.
const NOTICES: Pixels = px(420.);

/// So long the first things wait for each other once it is known which ones there are, so that they come together and
/// nothing is pushed aside.
const TOGETHER: Duration = Duration::from_millis(2500);

pub struct Home {
    front: Entity<Front>,
    behind: Entity<Behind>,
    today: Entity<Today>,
    /// The widgets that are on the page.
    faces: HashMap<Kind, Entity<Face>>,
    at_hand: Entity<AtHand>,
    /// That others see where this person is right now, which should never be a surprise.
    sharing: Entity<SharingPill>,
    whole: Entity<Whole>,
    dock: Entity<Dock>,
    /// The things wait for each other until then.
    patient_until: Option<Instant>,
    /// Whether they were all there since somebody came here.
    is_there: bool,
    /// Whether everything that needs somebody is over the page.
    has_notices: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// How to sign out, and what else there is to do about who is here.
    leaves: Leaves,
}

impl Home {
    pub fn new(backdrop: Entity<Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        on_doing(cx);
        cx.observe_global::<UpdateIsHere>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Badges>(|_, cx| cx.notify()).detach();
        on_windows_change(cx, |_, cx| cx.notify()).detach();
        hub_house_ui::follow_house(cx);
        on_places(cx, |_, cx| cx.notify());
        let front = Front::of(cx);
        cx.observe(&front, |this, _, cx| this.begin(cx)).detach();
        let behind = cx.new(|cx| Behind::new(backdrop, window, cx));
        cx.observe(&behind, |_, _, cx| cx.notify()).detach();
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
            front,
            behind,
            today,
            faces: HashMap::new(),
            at_hand: cx.new(AtHand::new),
            sharing: cx.new(SharingPill::new),
            whole,
            dock: cx.new(Dock::new),
            patient_until: None,
            is_there: false,
            has_notices: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            leaves: (device().leaves)(),
        };
        home.begin(cx);
        home
    }

    /// From the moment that the page is known, the things on it wait for each other.
    fn begin(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.front.read(cx).page().is_some() && self.patient_until.is_none() {
            self.patient_until = Some(Instant::now() + TOGETHER);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TOGETHER).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }

    /// Opens or closes everything that needs somebody, over the page.
    fn show_notices(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_notices == is_open {
            return;
        }
        self.has_notices = is_open;
        if is_open {
            window.focus(&self.focus, cx);
        } else {
            self.whole.update(cx, |whole, cx| whole.show_private(false, cx));
        }
        cx.notify();
    }

    /// Whether everything here is written in white, because there is a picture behind it.
    pub fn is_on_picture(&self, cx: &App) -> bool {
        self.behind.read(cx).is_picture()
    }

    /// Everything that was chosen, in the room that there is for it. In a narrow window it can be longer than that.
    fn things(&mut self, room: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let placed = self.front.read(cx).things();
        let on_page = placed.into_iter().filter(|placed| placed.size != HomeSize::Background);
        let (there, missing): (Vec<_>, Vec<_>) = on_page.partition(|placed| self.has(&placed.thing, cx));
        // What a later hub knows about never comes.
        let is_all = missing.iter().all(|placed| placed.thing.kind == HomeKind::Other);
        let is_all = is_all && self.behind.read(cx).is_set() && self.today.read(cx).has_day();
        let was_there = self.is_there;
        self.is_there |= self.patient_until.is_some_and(|until| is_all || Instant::now() >= until);
        if !self.is_there {
            return None;
        }
        if !was_there {
            mark("Home has its first page");
        }
        let (headline, there): (Vec<HomePlaced>, Vec<_>) =
            there.into_iter().partition(|placed| placed.thing.kind == HomeKind::Day);
        let danger = there.iter().find_map(|placed| Some((placed, self.danger(placed, cx)?)));
        let danger = danger.map(|(placed, content)| {
            let content = self.by_hand(placed, content).h_auto();
            div().pb(GAP).child(content).appears("danger")
        });
        let there: Vec<HomePlaced> = there.into_iter().filter(|placed| !self.is_dangerous(placed, cx)).collect();
        let notices = there.iter().filter(|placed| placed.thing.kind == HomeKind::Notice).count();
        let panes = panes(there);
        let wide: Vec<_> = panes.iter().map(|placed| tiles::width(placed, notices)).collect();
        let mut places = stand(&wide, room.width, high(HIGH_ON_HOME), GAP);
        if room.width >= NARROW {
            // A row that would only be there after scrolling is left out. The most important things come first.
            let rows = ((room.height - high(HEADLINE) + GAP) / (high(HIGH_ON_HOME) + GAP)).floor().max(1.);
            places.retain(|place| place.top() < (high(HIGH_ON_HOME) + GAP) * rows - px(1.));
        }
        let is_on_picture = self.is_on_picture(cx);
        let mut row = shelf("things").from_bottom(is_on_picture).leaves(|cx| ground(TILE_RADIUS, false, cx));
        let kinds: Vec<Kind> = panes.iter().filter_map(|placed| Kind::of_thing(&placed.thing)).collect();
        self.faces.retain(|kind, _| kinds.contains(kind));
        for ((placed, kind), place) in panes.iter().zip(kinds).zip(places) {
            let face = self.face(kind, place.size, cx);
            let content = self.by_hand(placed, face.into_any_element()).into_any_element();
            row = row.pane(things::name(&placed.thing), place, ground(TILE_RADIUS, false, cx), content);
        }
        let headline = headline.first().map(|placed| {
            let content = self.headline(placed.size, window.viewport_size().width, cx);
            let content = self.by_hand(placed, content).size_auto();
            let content = div().relative().min_w_0().children(is_on_picture.then(dusk)).child(content);
            div().flex().w(room.width).pl(px(4.)).pb(px(18.)).child(content).appears("headline")
        });
        Some(div().flex().flex_col().children(headline).children(danger).child(row).into_any_element())
    }

    /// Everything that needs somebody, at the upper right, where the bell is.
    fn notices(&self, room: Size<Pixels>, edge: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_notices {
            return None;
        }
        const INSIDE: Pixels = px(16.);
        let width = NOTICES.min(room.width);
        self.whole.aside(cx, |all, cx| all.set_width(width - INSIDE * 2., cx));
        // A click beside them closes them, and does nothing else.
        let close = cx.listener(|this, _, window, cx| this.show_notices(false, window, cx));
        let beside = div().id("beside").absolute().inset_0().occlude().on_click(close);
        let all = div().id("all-notices").relative().max_h(room.height).rounded(TILE_RADIUS).p(INSIDE);
        let all = all.scrolls().child(self.whole.clone());
        let panel = div()
            .absolute()
            .top(high(BAR))
            .right(edge)
            .w(width)
            .occlude()
            .rounded(TILE_RADIUS)
            .child(ground(TILE_RADIUS, true, cx))
            .child(all);
        // They come in from the side, and go back there.
        let away = Pose::AWAY.moved(width + edge, px(0.));
        let panel = posed("notices", panel).comes(away, SIDEBAR).goes(away, SIDEBAR);
        Some(div().absolute().inset_0().child(beside).child(panel).into_any_element())
    }

    fn draw(&mut self, edge: Pixels, dock: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let whole = window.viewport_size();
        let is_on_picture = self.is_on_picture(cx);
        // The page goes on behind the bar if it is longer than the window.
        let room = size(whole.width - edge * 2., whole.height - high(BAR) - dock);
        let things = self.things(room, window, cx);
        // Some of the picture is always to be seen. Without one, the page stands a little above the middle.
        let above = div().flex_none().min_h(px(if is_on_picture { 40. } else { 8. })).flex_grow(1.);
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
        if self.has_notices {
            let close = cx.listener(|this, _: &ClickEvent, window, cx| this.show_notices(false, window, cx));
            leads_back("notices", close, window, cx);
        }
        let hands = self.hands();
        div()
            .id("home")
            .track_focus(&self.focus)
            .on_key_down(lets_go)
            // Whoever moves the pointer is looking.
            .on_mouse_move(cx.listener(|this, _, _, cx| this.front.update(cx, |front, _| front.touch())))
            .right_click_menu(move |window, cx| by_hand::page_menu(&hands, window, cx))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .text_color(cx.style().colors.text)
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
        let is_on_picture = self.is_on_picture(cx);
        let is_over_page = self.scroll.max_offset().y + self.scroll.offset().y > px(2.);
        let stands = Stands { room: width - edge * 2., is_on_picture, is_over_page };
        let dock = self.dock.aside(cx, |dock, cx| dock.stand(stands, cx)) + UNDER + OVER;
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

/// What a pane, the bar and everything else on Home lies on: clear glass where there is a picture to see through it, and
/// paper otherwise. It is `thick` for what comes up over the words of the page.
fn ground(radius: Pixels, is_thick: bool, cx: &App) -> AnyElement {
    match cx.style().on_photo {
        _ if is_thick => raised(radius).into_any_element(),
        true => clear_glass(radius).into_any_element(),
        false => paper(radius).into_any_element(),
    }
}

/// The picture is a little darker behind the greeting, for those with small lights or branches there. It has no edge that
/// anybody could see.
fn dusk() -> impl IntoElement {
    let dark = BoxShadow::new(px(0.), px(0.), black().opacity(0.48)).blur_radius(px(70.));
    // Its middle reaches beyond the words, because it gets lighter toward its edge.
    div().absolute().top(px(-16.)).bottom(px(-8.)).left(px(-64.)).right(px(-24.)).rounded(px(60.)).shadow(vec![dark])
}
