//! The screens for talking to the hub's AI.
//!
//! - [`talk`] turns what the hub sends into what people see. It draws nothing, so it can be tested without a window.
//! - `transcript` draws one conversation, `composer` is where people write, and `page` puts everything together.
//! - `glance` is the field on Home.
//! - `setup` is where the owner chooses the AI of the home.

mod composer;
mod glance;
pub mod look;
pub mod motion;
pub mod offers;
mod page;
mod setup;
pub mod talk;
mod transcript;

use gpui_kit::prelude::*;
use hub_app::{Section, keep};
use hub_ui::Icon;

/// Stays open while people go to other places in the app, so that nothing is loaded twice.
pub const ASSISTANT: Section =
    Section::new("assistant", "Assistant", Icon::Sparkle, |_, cx| keep(cx, page::Assistant::new).into())
        .glance(|window, cx| cx.new(|cx| glance::Glance::new(window, cx)).into());
