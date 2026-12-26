//! How wide each widget on Home is. All of them are as high as each other, so that they stand in a row.

use gpui_kit::px;
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize};
use hub_ui::Wide;

/// A number, or a picture and a few words.
const SMALL: Wide = Wide { least: px(150.), share: 0.62, most: px(240.) };
/// A list, or the next hours.
const MEDIUM: Wide = Wide { least: px(240.), share: 1., most: px(420.) };
/// More beside each other, or rows with buttons.
const LARGE: Wide = Wide { least: px(340.), share: 1.5, most: px(640.) };

/// `notices` is how many of the things need attention. They share one widget, whose rows have buttons.
pub(super) fn width(placed: &HomePlaced, notices: usize) -> Wide {
    match placed.size {
        _ if placed.thing.kind == HomeKind::Notice => {
            if notices > 1 {
                LARGE
            } else {
                MEDIUM
            }
        }
        HomeSize::Small => SMALL,
        HomeSize::Large => LARGE,
        HomeSize::Medium | HomeSize::Background => MEDIUM,
    }
}
