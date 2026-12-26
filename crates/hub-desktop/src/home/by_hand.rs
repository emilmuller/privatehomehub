//! What a click with the right button offers on Home: why something is there, what can be done with it, and never to see it
//! again. Where things stand and how large they are is up to the hub.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Entity, Stateful, Window, div};
use hub_app::HomeBackground;
use hub_client::protocol::{
    background::Background,
    front::{HomeKind, HomePlaced, HomeSize},
};
use hub_day_ui::Front;
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{Icon, Picked, RightClickMenu};
use hub_views::home::why_and_who;

use super::{Home, things::name};
use crate::{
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
    photo: Entity<PhotoOfTheDay>,
    behind: Entity<PhotoOfTheDay>,
}

impl Home {
    pub(super) fn hands(&self) -> Hands {
        Hands { front: self.front.clone(), photo: self.photo.clone(), behind: self.behind.clone() }
    }

    /// Puts what there is to do with a thing in a menu.
    pub(super) fn by_hand(&self, placed: &HomePlaced, content: AnyElement) -> Stateful<Div> {
        let (hands, placed) = (self.hands(), placed.clone());
        div()
            .id(name(&placed.thing))
            .size_full()
            .right_click_menu(move |_, cx| {
                let mut offers = about(&hands, &placed, cx);
                offers.push(customize());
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
    let mut offers = Offers::new();
    let is_behind = placed.size == HomeSize::Background;
    let is_scene = matches!(HomeBackground::get(cx), Background::Scene(_));
    let photo = match placed.thing.kind {
        _ if is_behind => (!is_scene).then_some(&hands.behind),
        HomeKind::Photo => Some(&hands.photo),
        _ => None,
    };
    if let Some(photo) = photo {
        let (options, act) = PhotoOfTheDay::offers(photo, cx);
        let act = Rc::new(act);
        let run = |index: usize| {
            let act = act.clone();
            does(move |_, cx| act(index, cx))
        };
        offers.extend(options.into_iter().enumerate().map(|(index, option)| (option, run(index))));
    }
    if is_behind {
        let open = does(|_, cx| desk::open_settings(sections::section(BACKGROUND.id), cx));
        let option = Picked::from("Change background…").icon(BACKGROUND.icon);
        offers.push((if offers.is_empty() { option } else { option.divided() }, open));
    }
    let (front, thing) = (hands.front.clone(), placed.thing.clone());
    let hide = does(move |_, cx| front.update(cx, |front, cx| front.want(thing.clone(), Some(false), cx)));
    let option = Picked::from("Hide from Home").icon(Icon::Named("eye-off"));
    offers.push((if offers.is_empty() { option } else { option.divided() }, hide));
    let first = &mut offers[0].0;
    *first = first.clone().heading(why_and_who(placed));
    offers
}

pub(super) fn customize() -> (Picked, Run) {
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
    cx: &App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + 'static + use<>) {
    let things = hands.front.read(cx).things();
    let behind = things.iter().find(|placed| placed.size == HomeSize::Background);
    let mut offers = behind.map(|behind| about(hands, behind, cx)).unwrap_or_default();
    offers.push(customize());
    offers.push(full_screen(window));
    split(offers)
}
