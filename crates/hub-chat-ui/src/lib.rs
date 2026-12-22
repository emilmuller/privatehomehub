//! The screens for talking to the hub's AI.
//!
//! - [`talk`] turns what the hub sends into what people see. It draws nothing, so it can be tested without a window.
//! - `transcript` draws one conversation, `composer` is where people write, and `page` puts everything together.
//! - `setup` is where the owner chooses the AI of the home.

mod composer;
mod look;
mod motion;
mod page;
mod setup;
pub mod talk;
mod transcript;

use hub_app::{Section, keep};
use hub_ui::Icon;

/// Stays open while people go to other places in the app, so that nothing is loaded twice.
pub const ASSISTANT: Section =
    Section::new("assistant", "Assistant", Icon::Sparkle, |_, cx| keep(cx, page::Assistant::new).into());
