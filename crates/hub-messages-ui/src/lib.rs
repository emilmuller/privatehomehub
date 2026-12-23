//! The screens for chats between people.
//!
//! - `chats` keeps up with the hub, wherever in the app people are.
//! - [`rows`] turns a chat into the lines people see. It draws nothing, so it can be tested without a window.
//! - `conversation` draws one chat, `bubble` what its messages are written on, `composer` where people write.
//! - `page` puts everything together, with `details` on the right and `start` for new chats.
//! - `glance` is what Home shows.

mod bubble;
mod chats;
mod composer;
mod conversation;
mod details;
mod faces;
mod glance;
mod page;
mod photo;
mod pictures;
pub mod rows;
mod start;

pub use page::{can_write_to, write_to};

use gpui_kit::prelude::*;
use hub_app::Section;
use hub_ui::Icon;

/// Stays open while people go to other places in the app, so that half a sentence is still there later.
pub const MESSAGES: Section =
    Section::new("messages", "Messages", Icon::Named("messages"), |window, cx| page::Messages::of(window, cx).into())
        .size(980., 720.)
        .things(page::thing)
        .finds(page::find_everywhere)
        .creates("New chat", |window, cx| {
            page::Messages::of(window, cx).update(cx, |page, cx| page.start(Vec::new(), window, cx));
        })
        .glance(|_, cx| cx.new(glance::Glance::new).into())
        .starts(|cx| drop(chats::Chats::of(cx)));
