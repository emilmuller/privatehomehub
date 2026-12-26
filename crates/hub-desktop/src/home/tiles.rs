//! How wide each widget on Home is. All of them are as high as each other, so that they stand in a row.

use gpui_kit::px;
use hub_client::protocol::front::{HomePlaced, HomeSize};
use hub_ui::Wide;

/// A number, or a picture and a few words.
const SMALL: Wide = Wide { least: px(150.), share: 0.62, most: px(240.) };
/// A list, or the next hours.
const MEDIUM: Wide = Wide { least: px(240.), share: 1., most: px(420.) };
/// More beside each other, or rows with buttons.
const LARGE: Wide = Wide { least: px(340.), share: 1.5, most: px(640.) };

pub(super) fn width(placed: &HomePlaced) -> Wide {
    match placed.size {
        HomeSize::Small => SMALL,
        HomeSize::Large => LARGE,
        HomeSize::Medium | HomeSize::Background => MEDIUM,
    }
}
