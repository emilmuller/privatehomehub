//! What somebody can change about Home by hand: how large something is, where it stands, whether it is there at all.
//! Whatever they say counts more than what the hub would choose, until they leave it to the hub again.

use std::{cell::Cell, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, DragMoveEvent, Entity, Pixels, Point, SharedString, Size, Stateful, WeakEntity,
    Window, WindowId, div, px,
};
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize, HomeThing, Wish};
use hub_day_ui::Today;
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{ActiveStyle, Button, Icon, Picked, RightClickMenu, TILE_RADIUS, menu, over_photo};

use super::{
    Home,
    front::{Front, why_and_who},
    ground,
    things::name,
};
use crate::{desk, pages::HOME_SCREEN, sections};

/// A tile on its way to another place.
#[derive(Clone)]
pub(super) struct Held {
    placed: HomePlaced,
    room: Size<Pixels>,
    home: WeakEntity<Home>,
    /// Where the pointer took hold of it.
    at: Rc<Cell<Point<Pixels>>>,
    /// Where that began. Every window draws what is dragged, but it belongs on this page.
    window: WindowId,
}

impl Render for Held {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.window != window.window_handle().window_id() {
            return div().into_any_element();
        }
        let Some(home) = self.home.upgrade() else { return div().into_any_element() };
        let Self { placed, room, .. } = self.clone();
        let is_on_picture = home.read(cx).is_on_picture;
        let mut draw = |cx: &mut App| {
            let content = home.update(cx, |home, cx| home.draw_thing(&placed, room, window, cx));
            let whole = div().relative().w(room.width).h(room.height).text_color(cx.style().colors.text);
            whole.font_family(cx.style().text_font.clone()).child(ground(TILE_RADIUS, true, cx)).children(content)
        };
        match is_on_picture {
            true => over_photo(cx, |cx| draw(cx)).into_any_element(),
            false => draw(cx).into_any_element(),
        }
    }
}

/// The pointer has to go so far before what it holds changes places again. What is below it is something else after every
/// change, and would send it back.
const ENOUGH: f32 = 26.;

type Run = Rc<dyn Fn(&mut Window, &mut App)>;
/// What a menu offers, and what each of it does.
type Offers = Vec<(Picked, Run)>;

/// What the menus of Home need, which are also made while it is drawn.
#[derive(Clone)]
pub(super) struct Hands {
    front: Entity<Front>,
    photo: Entity<PhotoOfTheDay>,
    today: Entity<Today>,
}

impl Home {
    pub(super) fn hands(&self) -> Hands {
        Hands { front: self.front.clone(), photo: self.photo.clone(), today: self.today.clone() }
    }

    /// Lets somebody take hold of a thing, and puts what there is to do with it in a menu. `index` is where it stands, and `room` how
    /// large it is, if it can stand somewhere else.
    pub(super) fn by_hand(
        &self,
        placed: &HomePlaced,
        index: usize,
        room: Option<Size<Pixels>>,
        content: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = name(&placed.thing);
        let is_held = self.front.read(cx).carried().is_some_and(|(thing, _)| thing == placed.thing);
        let window = window.window_handle().window_id();
        let held = room.map(|room| {
            let (placed, home) = (placed.clone(), cx.weak_entity());
            Held { placed, room, home, at: self.held_by.clone(), window }
        });
        let moves = cx.listener(move |this, event: &DragMoveEvent<Held>, _, cx| {
            let at = event.event.position;
            if event.bounds.contains(&at) {
                let thing = event.drag(cx).placed.thing.clone();
                this.hold_over(thing, index, at, cx);
            }
        });
        let options = {
            let (hands, placed) = (self.hands(), placed.clone());
            move |cx: &mut App| thing_menu(&hands, &placed, cx)
        };
        div()
            .id(id.clone())
            .group(id.clone())
            .relative()
            .when_some(held, |this, held| {
                this.on_drag(held, |held, at, _, cx| {
                    held.at.set(at);
                    cx.new(|_| held.clone())
                })
            })
            .on_drag_move(moves)
            .right_click_menu({
                let options = options.clone();
                move |_, cx| options(cx)
            })
            // It is where the pointer is, and only its place is left.
            .when(!is_held, |this| this.child(content).child(self.corner(&id, placed, options, cx)))
    }

    /// Whoever does not think of the right button finds the same at the corner, once the pointer is there. A notice can
    /// be dismissed there.
    fn corner<Run: Fn(usize, &mut Window, &mut App) + 'static>(
        &self,
        id: &SharedString,
        placed: &HomePlaced,
        options: impl Fn(&mut App) -> (Vec<Picked>, Run),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const SIZE: Pixels = px(28.);
        let part = |part: &str| SharedString::from(format!("{part}-{id}"));
        let dismiss = (placed.thing.kind == HomeKind::Notice)
            .then(|| hub_day_ui::notice_choices(&self.today, &placed.thing.id, cx))
            .flatten();
        let button = match dismiss {
            Some((_, choose)) => Button::icon_only(part("dismiss"), Icon::Close, "Dismiss")
                .small()
                .on_click(move |_, window, cx| choose(0, window, cx))
                .into_any_element(),
            None => {
                let button = Button::icon_only(part("more-button"), Icon::More, "More").small();
                let (options, run) = options(cx);
                menu(part("more"), button, gpui_kit::Anchor::TopRight, options, run).into_any_element()
            }
        };
        div()
            .absolute()
            .top(px(-8.))
            .right(px(-8.))
            .size(SIZE)
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .invisible()
            .group_hover(id.clone(), |this| this.visible())
            .child(ground(SIZE / 2., true, cx))
            .child(div().relative().child(button))
            .into_any_element()
    }

    fn hold_over(&mut self, thing: HomeThing, index: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let things = self.front.read(cx).things();
        if things.get(index).is_none_or(|placed| placed.thing == thing) {
            return;
        }
        let is_near = |last: Point<Pixels>| (at - last).magnitude() < f64::from(ENOUGH);
        if self.held_at.is_some_and(is_near) {
            return;
        }
        self.held_at = Some(at);
        self.front.update(cx, |front, cx| front.carry(Some((thing, index)), cx));
    }

    pub(super) fn drop_it(&mut self, held: &Held, window: &Window, cx: &mut Context<Self>) {
        self.held_at = None;
        self.lands = Some((name(&held.placed.thing), window.mouse_position() - held.at.get()));
        self.front.update(cx, |front, cx| {
            let Some((thing, place)) = front.carried().filter(|(thing, _)| *thing == held.placed.thing) else { return };
            front.carry(None, cx);
            front.want(thing, |wish| wish.place = Some(place as u32), cx);
        });
    }

    /// Puts something back that somebody let go of outside of the window.
    pub(super) fn let_go(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() && self.held_at.take().is_some() {
            if let Some((thing, _)) = self.front.read(cx).carried() {
                self.lands = Some((name(&thing), window.mouse_position() - self.held_by.get()));
            }
            let front = self.front.clone();
            cx.defer(move |cx| front.update(cx, |front, cx| front.carry(None, cx)));
        }
    }
}

fn does(run: impl Fn(&mut Window, &mut App) + 'static) -> Run {
    Rc::new(run)
}

fn split(offers: Offers) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static) {
    let (options, runs): (Vec<_>, Vec<_>) = offers.into_iter().unzip();
    (options, move |index: usize, window: &mut Window, cx: &mut App| runs[index](window, cx))
}

fn size_name(size: HomeSize) -> &'static str {
    match size {
        HomeSize::Small => "Small",
        HomeSize::Medium => "Medium",
        HomeSize::Large => "Large",
        HomeSize::Background => "Background",
    }
}

/// Everything there is to do with one thing, and why it is there.
fn thing_menu(
    hands: &Hands,
    placed: &HomePlaced,
    cx: &mut App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    let mut offers = of_its_own(hands, placed, cx);
    // A notice is there until somebody does something about it, so there is nothing to choose.
    if placed.thing.kind != HomeKind::Notice {
        offers.extend(wishes(hands, placed));
    }
    if let Some((first, _)) = offers.first_mut() {
        *first = first.clone().heading(why_and_who(placed));
    }
    offers.push(customize());
    split(offers)
}

/// What only this kind of thing has.
fn of_its_own(hands: &Hands, placed: &HomePlaced, cx: &mut App) -> Offers {
    match placed.thing.kind {
        HomeKind::Photo => {
            let (options, act) = PhotoOfTheDay::offers(&hands.photo, cx);
            let act = Rc::new(act);
            let run = |index: usize| {
                let act = act.clone();
                does(move |_, cx| act(index, cx))
            };
            options.into_iter().enumerate().map(|(index, option)| (option, run(index))).collect()
        }
        HomeKind::Notice => {
            let Some((options, choose)) = hub_day_ui::notice_choices(&hands.today, &placed.thing.id, cx) else {
                return vec![];
            };
            let run = |index: usize| {
                let choose = choose.clone();
                does(move |window, cx| choose(index, window, cx))
            };
            options.into_iter().enumerate().map(|(index, option)| (option, run(index))).collect()
        }
        _ => vec![],
    }
}

fn wishes(hands: &Hands, placed: &HomePlaced) -> Offers {
    let want = |change: fn(&mut Wish)| {
        let (front, thing) = (hands.front.clone(), placed.thing.clone());
        does(move |_, cx| {
            front.update(cx, |front, cx| front.want(thing.clone(), change, cx));
        })
    };
    let mut offers = Offers::new();
    if placed.sizes.len() > 1 {
        let sizes = [HomeSize::Small, HomeSize::Medium, HomeSize::Large, HomeSize::Background];
        for (index, size) in sizes.iter().filter(|size| placed.sizes.contains(size)).enumerate() {
            let option = Picked::from(size_name(*size)).chosen(*size == placed.size);
            let option = if index == 0 { option.divided().heading("Size") } else { option };
            let run = match size {
                HomeSize::Small => want(|wish| wish.size = Some(HomeSize::Small)),
                HomeSize::Medium => want(|wish| wish.size = Some(HomeSize::Medium)),
                HomeSize::Large => want(|wish| wish.size = Some(HomeSize::Large)),
                HomeSize::Background => want(|wish| wish.size = Some(HomeSize::Background)),
            };
            offers.push((option, run));
        }
    }
    let is_kept = placed.wish.show == Some(true);
    let keep = Picked::from("Always show on Home").icon(Icon::Named("pin")).chosen(is_kept).divided();
    offers.push((keep, if is_kept { want(|wish| wish.show = None) } else { want(|wish| wish.show = Some(true)) }));
    offers.push((
        Picked::from("Hide from Home").icon(Icon::Named("eye-off")),
        want(|wish| *wish = Wish { show: Some(false), ..Default::default() }),
    ));
    if !placed.wish.is_empty() {
        let reset = Picked::from("Choose automatically").icon(Icon::Assistant);
        offers.push((reset, want(|wish| *wish = Default::default())));
    }
    offers
}

fn customize() -> (Picked, Run) {
    let open = does(|_, cx| desk::open_settings(sections::section(HOME_SCREEN.id), cx));
    (Picked::from("Customize Home…").icon(Icon::Settings).divided(), open)
}

/// For a screen on the wall. The display stays on as long as Home fills it.
fn full_screen(window: &Window) -> (Picked, Run) {
    let (name, icon, keys) = match window.is_fullscreen() {
        true => ("Exit full screen", "fullscreen-exit", "Esc"),
        false => ("Full screen", "fullscreen", "F11"),
    };
    let run = does(|window, _| window.toggle_fullscreen());
    (Picked::from(name).icon(Icon::Named(icon)).keys(keys), run)
}

/// What a click beside everything offers: what there is to do with what is behind it all, and with the whole page.
pub(super) fn page_menu(
    hands: &Hands,
    window: &Window,
    cx: &mut App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    let page = hands.front.read(cx).page().cloned().unwrap_or_default();
    let mut offers = Offers::new();
    if let Some(behind) = page.things.iter().find(|placed| placed.size == HomeSize::Background) {
        offers.extend(of_its_own(hands, behind, cx));
        offers.extend(wishes(hands, behind));
        if let Some((first, _)) = offers.first_mut() {
            *first = first.clone().heading(why_and_who(behind));
        }
    }
    offers.push(customize());
    offers.push(full_screen(window));
    split(offers)
}
