//! The screens for talking to the hub's AI.
//!
//! - [`talk`] turns what the hub sends into what people see. It draws nothing, so it can be tested without a window.
//! - `transcript` draws one conversation, `composer` is where people write, and `page` puts everything together.
//! - `list` is every conversation, and how to find, rename and delete one.
//! - `glance` is the field on Home.
//! - `hands` is how the AI works in folders on this computer.
//! - `news` is what the AI wants somebody to know, and `mind` shows what it does, knows and may do.
//! - `setup` is where the owner chooses the AI of the home.

mod composer;
mod glance;
mod hands;
mod list;
pub mod look;
mod mind;
pub mod motion;
mod news;
pub mod offers;
mod page;
mod setup;
pub mod talk;
mod transcript;

use gpui_kit::App;
use gpui_kit::prelude::*;
use hub_app::{Section, go_to, keep};
use hub_ui::Icon;

/// Stays open while people go to other places in the app, so that nothing is loaded twice.
pub const ASSISTANT: Section =
    Section::new("assistant", "Assistant", Icon::Sparkle, |_, cx| keep(cx, page::Assistant::new).into())
        .starts(|cx| {
            hands::start(cx);
            news::start(cx);
        })
        .glance(|window, cx| cx.new(|cx| glance::Glance::new(window, cx)).into());

/// Asks the AI in a new conversation, from anywhere in the app, and shows it.
pub fn ask(words: String, cx: &mut App) {
    keep(cx, page::Assistant::new).update(cx, |assistant, cx| assistant.ask(words, cx));
    go_to(ASSISTANT.id, cx);
}
