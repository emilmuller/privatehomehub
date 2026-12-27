//! Files, emails, pages and web addresses that are attached to something, wherever that is shown.
//!
//! [`AttachmentList`] shows them and lets people add, open and remove them. It is the same for everything in the hub: an
//! event, a task or a contact says what it is, and who can see it. A form that is saved as a whole keeps one as well, see
//! [`AttachmentList::for_form`].

mod changes;
mod element;
mod list;
mod rows;

pub use changes::{Back, Save, save_to};
pub use element::{element, in_form};
pub use list::{AttachmentList, Then};
