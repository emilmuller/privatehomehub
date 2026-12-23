//! The screens for chats between people.
//!
//! - `chats` keeps up with the hub, wherever in the app people are.
//! - What the lines of a chat are is worked out in `hub_messenger::rows`, for all kinds of apps.
//! - `conversation` draws one chat, `bubble` what its messages are written on, `composer` where people write.
//! - `page` puts everything together, with `details` on the right and `start` for new chats.
//! - `glance` is what Home shows.

mod bubble;
mod chats;
mod composer;
mod conversation;
mod details;
mod emoji;
mod faces;
mod glance;
mod page;
mod photo;
mod pictures;
mod start;

/// The lines of a chat, which phones show as well.
use hub_client::messenger::{rows, words};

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
