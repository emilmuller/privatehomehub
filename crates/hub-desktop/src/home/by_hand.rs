//! What a click with the right button offers on Home: why something is there, what can be done with it, how large it is, and
//! never to see it again. Where things stand is up to the hub.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Entity, Stateful, Window, div};
use hub_client::protocol::front::{HomePlaced, HomeSize, Wish};
use hub_day_ui::Front;
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{Icon, Picked, RightClickMenu};
use hub_views::home::why_and_who;
use hub_widgets_ui::{Face, Kind, show_gallery};

use super::{Home, things::name};
use crate::{
    behind::{self, Behind},
    desk,
    pages::{BACKGROUND, HOME_SCREEN},
    sections,
};

type Run = Rc<dyn Fn(&mut Window, &mut App)>;
/// What a menu offers, and what each of it does.
type Offers = Vec<(Picked, Run)>;

/// What the menus of Home need, which are also made while it is drawn.
#[derive(Clone)]
pub(super) struct Hands {
    front: Entity<Front>,
    behind: Entity<Behind>,
    /// The widget that somebody clicked.
    face: Option<Entity<Face>>,
}

impl Home {
    pub(super) fn hands(&self) -> Hands {
        Hands { front: self.front.clone(), behind: self.behind.clone(), face: None }
    }

    /// Puts what there is to do with a thing in a menu.
    pub(super) fn by_hand(&self, placed: &HomePlaced, content: AnyElement) -> Stateful<Div> {
        let face = Kind::of_thing(&placed.thing).and_then(|kind| self.faces.get(&kind).cloned());
        let (hands, placed) = (Hands { face, ..self.hands() }, placed.clone());
        div()
            .id(name(&placed.thing))
            .size_full()
            .right_click_menu(move |_, cx| {
                let mut offers = about(&hands, &placed, cx);
                offers.extend(customize());
                split(offers)
            })
            .child(content)
    }
}

fn does(run: impl Fn(&mut Window, &mut App) + 'static) -> Run {
    Rc::new(run)
}

fn split(offers: Offers) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static) {
    let (options, runs): (Vec<_>, Vec<_>) = offers.into_iter().unzip();
    (options, move |index: usize, window: &mut Window, cx: &mut App| runs[index](window, cx))
}

/// Why it is there, everything there is to do with it, and how to get rid of it.
fn about(hands: &Hands, placed: &HomePlaced, cx: &App) -> Offers {
    let offers = match placed.size {
        HomeSize::Background => of_background(&hands.behind, cx),
        _ => of_widget(hands, placed, cx),
    };
    with_hide(offers, &hands.front, placed)
}

fn with_hide(mut offers: Offers, front: &Entity<Front>, placed: &HomePlaced) -> Offers {
    let (front, thing) = (front.clone(), placed.thing.clone());
    let name = if placed.size == HomeSize::Background { "Hide background" } else { "Hide from Home" };
    let hide = does(move |_, cx| front.update(cx, |front, cx| front.hide(thing.clone(), cx)));
    let option = Picked::from(name).icon(Icon::Named("eye-off"));
    offers.push((if offers.is_empty() { option } else { option.divided() }, hide));
    let first = &mut offers[0].0;
    *first = first.clone().heading(why_and_who(placed));
    offers
}

/// What a list of options does that comes with one function for all of them.
fn each(options: Vec<Picked>, act: Rc<dyn Fn(usize, &mut App)>) -> Offers {
    let run = |index: usize| {
        let act = act.clone();
        does(move |_, cx| act(index, cx))
    };
    options.into_iter().enumerate().map(|(index, option)| (option, run(index))).collect()
}

/// What there is to do with it, and how large it can be.
fn of_widget(hands: &Hands, placed: &HomePlaced, cx: &App) -> Offers {
    let offers = hands.face.as_ref().map(|face| face.read(cx).offers(cx));
    let mut offers = offers.map(|(options, act)| each(options, act)).unwrap_or_default();
    let kind = Kind::of_thing(&placed.thing).filter(|kind| kind.thing().is_some());
    let extents = kind.map(|kind| kind.extents()).filter(|extents| extents.len() > 1).unwrap_or_default();
    let is_first = offers.is_empty();
    for (index, extent) in extents.iter().enumerate() {
        let size = extent.on_home();
        let (front, thing) = (hands.front.clone(), placed.thing.clone());
        let resize = does(move |_, cx| {
            front.update(cx, |front, cx| {
                let wish = Wish { size: Some(size), ..front.wish(&thing) };
                front.want(thing.clone(), wish, cx);
            });
        });
        let option = Picked::from(extent.name()).chosen(size == placed.size);
        offers.push((if index == 0 && !is_first { option.divided() } else { option }, resize));
    }
    offers
}

fn of_background(behind: &Entity<Behind>, cx: &App) -> Offers {
    let photo = behind.read(cx).photo(cx).map(|photo| PhotoOfTheDay::offers(photo, cx));
    let mut offers = photo.map(|(options, act)| each(options, Rc::new(act))).unwrap_or_default();
    let open = does(|_, cx| desk::open_settings(sections::section(BACKGROUND.id), cx));
    let option = Picked::from("Change background…").icon(BACKGROUND.icon);
    offers.push((if offers.is_empty() { option } else { option.divided() }, open));
    offers
}

/// What a click beside everything offers in the start window: what there is to do with what is behind it.
pub fn background_menu(
    behind: &Entity<Behind>,
    cx: &mut App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    let (front, offers) = (Front::of(cx), of_background(behind, cx));
    split(match behind::placed(&front, cx) {
        Some(placed) => with_hide(offers, &front, &placed),
        None => offers,
    })
}

pub(super) fn customize() -> [(Picked, Run); 2] {
    let edit = does(|_, cx| show_gallery(cx));
    let open = does(|_, cx| desk::open_settings(sections::section(HOME_SCREEN.id), cx));
    [
        (Picked::from("Edit widgets…").icon(Icon::Edit).divided(), edit),
        (Picked::from("Customize Home…").icon(Icon::Settings), open),
    ]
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
    cx: &App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    let mut offers = behind::placed(&hands.front, cx).map(|placed| about(hands, &placed, cx)).unwrap_or_default();
    offers.extend(customize());
    offers.push(full_screen(window));
    split(offers)
}
