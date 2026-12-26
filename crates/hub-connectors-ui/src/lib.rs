//! Connectors: MCP servers that people let their assistant use, such as the one of GitHub or Notion.
//!
//! - [`CONNECTORS`] is the page in the settings with all of them. Whoever types or pastes something there sees at once what
//!   it leads to (`finder.rs`), and `add.rs` asks what is left to know.
//! - [`sign_in_again`] opens the sign-in from anywhere in the app. `sign_in.rs` opens the page of the service, waits until
//!   somebody has signed in there, and comes back by itself.
//! - `details.rs` has everything about one of them: each tool with what the assistant does before it uses it, who else has
//!   it, and its keys.
//! - [`Questions`] is what a server wants to know while it does something, as a form in the chat.

mod add;
mod blanks;
mod details;
mod finder;
mod look;
mod page;
mod questions;
mod sign_in;

use gpui_kit::prelude::*;
use hub_app::{Part, Section};
use hub_ui::Icon;

pub use details::open_details;
pub use look::sentence;
pub use questions::{Answered, Questions};
pub use sign_in::sign_in_again;

pub const CONNECTORS: Section = Section::new("connectors", "Connectors", Icon::Named("tools"), |window, cx| {
    cx.new(|cx| page::Page::new(window, cx)).into()
})
.about("Services your assistant can use, such as GitHub or Notion")
.setting()
.parts(&[Part::of("Add connector", Icon::Add), Part::of("MCP servers", Icon::Server).titled("Add connector")]);
