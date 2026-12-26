//! How wide each pane on Home is.

use gpui_kit::{SharedString, px};
use hub_client::protocol::front::HomeSize;
use hub_ui::Wide;
use hub_views::home::Pane;

use super::things::name;

/// A number, or a picture and a few words.
const SMALL: Wide = Wide { least: px(150.), share: 0.62, most: px(240.) };
/// A list, or the next hours.
const MEDIUM: Wide = Wide { least: px(240.), share: 1., most: px(420.) };
/// More beside each other, or rows with buttons.
const LARGE: Wide = Wide { least: px(340.), share: 1.5, most: px(640.) };

/// The same for as long as it is on the page.
pub(super) fn key(pane: &Pane) -> SharedString {
    match pane {
        Pane::ToDo(_) => "to-do".into(),
        Pane::One(placed) => name(&placed.thing),
    }
}

/// A list that is as narrow as a number would only show how its words begin.
pub(super) fn width(pane: &Pane, is_list: bool) -> Wide {
    match pane {
        Pane::ToDo(all) if all.len() > 1 => LARGE,
        Pane::ToDo(_) => MEDIUM,
        Pane::One(placed) => match placed.size {
            HomeSize::Small if is_list => MEDIUM,
            HomeSize::Small => SMALL,
            HomeSize::Large => LARGE,
            HomeSize::Medium | HomeSize::Background => MEDIUM,
        },
    }
}
