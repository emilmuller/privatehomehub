//! Mail, as everybody reads it: what the lines of a list say, who wrote and got a mail, where it is, and what becomes of it
//! when somebody does something. [`invitation`] is about an invitation in a mail.

mod changes;
mod drafts;
mod filter;
mod history;
pub mod invitation;
mod lines;
mod link;
pub mod links;
pub mod page;
mod people;
mod places;

pub use changes::{and_tasks, change_line, does, done, erases, labeled, leaves, next_of};
pub use drafts::{open_drafts, scheduled};
pub use filter::Filter;
pub use history::{Entry, What, history, in_words};
pub use lines::{about_to_do, checked, named, overview, sent, subject, warning, with_closing};
pub use link::Email;
pub use people::{all_with, between, first_name, guests, is_mine, parties, people, receivers};
pub use places::{KINDS, nothing, place_name, service, stays};
