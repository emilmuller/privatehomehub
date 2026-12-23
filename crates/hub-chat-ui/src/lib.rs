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
use hub_app::{Section, go_to_and};
use hub_ui::Icon;

use page::Assistant;

/// Stays as it is while people go to other places in the app, so that nothing is loaded twice.
pub const ASSISTANT: Section =
    Section::new("assistant", "Assistant", Icon::Sparkle, |window, cx| Assistant::of(window, cx).into())
        .starts(|cx| {
            hands::start(cx);
            // It hears of news for as long as somebody is signed in, whatever windows are open.
            Assistant::listening(cx);
        })
        .glance(|window, cx| cx.new(|cx| glance::Glance::new(window, cx)).into())
        .size(1000., 760.)
        .things(page::thing)
        .finds(list::find_everywhere)
        .creates("New conversation", |window, cx| {
            Assistant::of(window, cx).update(cx, |assistant, cx| assistant.start_new(window, cx));
        });

/// Asks the AI in a new conversation, from anywhere in the app, and shows it.
pub fn ask(words: String, cx: &mut App) {
    go_to_and(
        ASSISTANT.id,
        move |window, cx| Assistant::of(window, cx).update(cx, |assistant, cx| assistant.ask(words, cx)),
        cx,
    );
}
