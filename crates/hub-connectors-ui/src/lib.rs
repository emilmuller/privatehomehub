//! Connectors: MCP servers that people let their assistant use, such as the one of Notion.
//!
//! - [`ConnectorList`] is all of them, on the page with everything that is connected. [`Finder`] is how somebody adds one
//!   there, or anything else: whoever types or pastes something sees at once what it leads to. `add.rs` asks what is left
//!   to know.
//! - [`sign_in_again`] opens the sign-in from anywhere in the app. `sign_in.rs` opens the page of the service, waits until
//!   somebody has signed in there, and comes back by itself.
//! - `details.rs` has everything about one of them: each tool with what the assistant does before it uses it, who else has
//!   it, and its keys.
//! - [`add_skill`] and [`review_skill`] are for skills and instructions that others wrote. `package.rs` shows every word of them first.
//! - [`Questions`] is what a server wants to know while it does something, as a form in the chat.

mod add;
mod blanks;
mod details;
mod finder;
mod list;
mod look;
mod package;
mod questions;
mod sign_in;
mod start;

pub use details::open_details;
pub use finder::{Chosen, Finder, Hit};
pub use list::ConnectorList;
pub use questions::{Answered, Questions};
pub use sign_in::sign_in_again;
pub use start::{add_skill, review_skill};
