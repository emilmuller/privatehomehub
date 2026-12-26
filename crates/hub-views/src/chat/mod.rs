//! A chat between people, as each of them sees it.
//!
//! [`rows`] turns it into the lines on the screen. [`last_words`] and [`in_short`] say what was written last, for a list
//! of chats. [`silence`] says who can't be reached, and [`assistants`] and [`requests`] who else reads along.

mod assistants;
mod people;
mod rows;

pub use assistants::{
    Assistant, BETWEEN_HOMES, Request, Whose, all_called, asked, assistants, assistants_to_choose, called, label,
    readers, requests,
};
pub use people::{Writer, cut_off, first_name, names_in, others, silence};
pub use rows::{
    QUICK, Row, SAME_BREATH, Said, call_in_words, find, in_short, is_only_emoji, is_same_day, last_words, rows,
    same_memos, writer_of,
};
