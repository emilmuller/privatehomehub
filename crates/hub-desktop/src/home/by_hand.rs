//! What somebody can change about Home by hand: how large something is, where it stands, whether it is there at all.
//! Whatever they say counts more than what the hub would choose, until they leave it to the hub again.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, DragMoveEvent, Pixels, Point, SharedString, WeakEntity, Window, div, px,
};
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize, HomeThing};
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{ActiveStyle, Button, Icon, Picked, RightClickMenu, StyledText, menu};

use super::{Home, front::why, things::name};
use crate::{desk, pages::HOME_SCREEN, sections};

/// Something on its way to another place.
#[derive(Clone)]
pub(super) struct Held {
    thing: HomeThing,
    name: SharedString,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .px(px(12.))
            .py(px(6.))
            .rounded(style.metrics.control_radius)
            .bg(c.flyout)
            .border_1()
            .border_color(c.flyout_border)
            .text_body(&style)
            .text_color(c.text)
            .child(self.name.clone())
    }
}

/// The pointer has to go so far before what it holds changes places again. What is below it is something else after every
/// change, and would send it back.
const ENOUGH: f32 = 26.;

type Run = Rc<dyn Fn(&mut Window, &mut App)>;
/// What a menu offers, and what each of it does.
type Offers = Vec<(Picked, Run)>;

impl Home {
    /// Lets somebody take hold of a thing, and puts what there is to do with it in a menu. `index` is where it stands.
    pub(super) fn by_hand(
        &self,
        placed: &HomePlaced,
        index: usize,
        width: Pixels,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = name(&placed.thing);
        let is_held = self.front.read(cx).carried().is_some_and(|(thing, _)| thing == placed.thing);
        let held = Held { thing: placed.thing.clone(), name: placed.name.clone().into() };
        let moves = cx.listener(move |this, event: &DragMoveEvent<Held>, _, cx| {
            let at = event.event.position;
            if event.bounds.contains(&at) {
                let thing = event.drag(cx).thing.clone();
                this.hold_over(thing, index, at, cx);
            }
        });
        let home = cx.weak_entity();
        let options = {
            let (home, placed) = (home.clone(), placed.clone());
            move |cx: &mut App| thing_menu(&home, &placed, cx)
        };
        // Whoever does not think of the right button finds the same here. A notice has a cross in this corner.
        let has_more = placed.thing.kind != HomeKind::Notice || placed.size == HomeSize::Small;
        let more = has_more.then(|| {
            let part = |part: &str| SharedString::from(format!("{part}-{id}"));
            let button = Button::icon_only(part("more-button"), Icon::More, "More").small();
            let (options, run) = options(cx);
            let more = menu(part("more"), button, gpui_kit::Anchor::TopRight, options, run);
            div()
                .absolute()
                .top(px(6.))
                .right(px(6.))
                .invisible()
                .group_hover(id.clone(), |this| this.visible())
                .child(more)
        });
        div()
            .id(id.clone())
            .group(id)
            .relative()
            .w(width)
            .when(is_held, |this| this.opacity(0.45))
            .on_drag(held, |held, _, _, cx| cx.new(|_| held.clone()))
            .on_drag_move(moves)
            .right_click_menu(move |_, cx| options(cx))
            .child(content)
            .children(more)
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

    pub(super) fn drop_it(&mut self, held: &Held, cx: &mut Context<Self>) {
        self.held_at = None;
        self.front.update(cx, |front, cx| {
            let Some((thing, place)) = front.carried().filter(|(thing, _)| *thing == held.thing) else { return };
            front.carry(None, cx);
            front.want(thing, |wish| wish.place = Some(place as u32), cx);
        });
    }

    /// Puts something back that somebody let go of outside of the window.
    pub(super) fn let_go(&mut self, cx: &mut Context<Self>) {
        if !cx.has_active_drag() && self.held_at.take().is_some() {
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
    home: &WeakEntity<Home>,
    placed: &HomePlaced,
    cx: &mut App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    let mut offers = of_its_own(home, placed, cx);
    // A notice is there until somebody does something about it, so there is nothing to choose.
    if placed.thing.kind != HomeKind::Notice {
        offers.extend(wishes(home, placed));
    }
    if let Some((first, _)) = offers.first_mut() {
        *first = first.clone().heading(why(placed));
    }
    offers.push(customize());
    split(offers)
}

/// What only this kind of thing has.
fn of_its_own(home: &WeakEntity<Home>, placed: &HomePlaced, cx: &mut App) -> Offers {
    let Some(this) = home.upgrade() else { return vec![] };
    match placed.thing.kind {
        HomeKind::Photo => {
            let (options, act) = PhotoOfTheDay::offers(&this.read(cx).photo, cx);
            let act = Rc::new(act);
            let run = |index: usize| {
                let act = act.clone();
                does(move |window, cx| act(index, window.mouse_position(), window, cx))
            };
            options.into_iter().enumerate().map(|(index, option)| (option, run(index))).collect()
        }
        HomeKind::Notice => {
            let Some((options, choose)) = hub_day_ui::notice_choices(&this.read(cx).today, &placed.thing.id, cx) else {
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

fn wishes(home: &WeakEntity<Home>, placed: &HomePlaced) -> Offers {
    let want = |change: fn(&mut hub_client::protocol::front::Wish)| {
        let (home, thing) = (home.clone(), placed.thing.clone());
        does(move |_, cx| {
            let Some(home) = home.upgrade() else { return };
            let front = home.read(cx).front.clone();
            front.update(cx, |front, cx| front.want(thing.clone(), change, cx));
        })
    };
    let mut offers = Offers::new();
    if placed.sizes.len() > 1 {
        for (index, size) in placed.sizes.iter().enumerate() {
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
        want(|wish| *wish = hub_client::protocol::front::Wish { show: Some(false), ..Default::default() }),
    ));
    if !placed.wish.is_empty() {
        let reset = Picked::from("Choose automatically").icon(Icon::Sparkle);
        offers.push((reset, want(|wish| *wish = Default::default())));
    }
    offers
}

fn customize() -> (Picked, Run) {
    let open = does(|_, cx| desk::open_settings(sections::section(HOME_SCREEN.id), cx));
    (Picked::from("Customize Home…").icon(Icon::Settings).divided(), open)
}

/// What a click beside everything offers: what there is to do with what is behind it all, and what else could be here.
pub(super) fn page_menu(
    home: &WeakEntity<Home>,
    cx: &mut App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    let front = home.upgrade().map(|home| home.read(cx).front.clone());
    let page = front.as_ref().and_then(|front| front.read(cx).page().cloned()).unwrap_or_default();
    let mut offers = Offers::new();
    if let Some(behind) = page.things.iter().find(|placed| placed.size == HomeSize::Background) {
        offers.extend(of_its_own(home, behind, cx));
        offers.extend(wishes(home, behind));
        if let Some((first, _)) = offers.first_mut() {
            *first = first.clone().heading(why(behind));
        }
    }
    let others = page.others.iter().filter(|other| !other.passing);
    for (index, other) in others.enumerate() {
        let (front, thing) = (front.clone(), other.thing.clone());
        let option = Picked::from(other.name.clone());
        let option = if index == 0 { option.heading("Add to Home").divided() } else { option };
        offers.push((
            option,
            does(move |_, cx| {
                let Some(front) = &front else { return };
                front.update(cx, |front, cx| front.want(thing.clone(), |wish| wish.show = Some(true), cx));
            }),
        ));
    }
    offers.push(customize());
    split(offers)
}
