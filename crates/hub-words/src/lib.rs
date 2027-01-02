//! One way to say what every part of the hub says: lists, amounts, sizes, distances and when something was. The hub, the
//! assistant and the apps on every system use it, so the same thing never reads differently in two places.
//!
//! It knows nothing about the hub or about screens, and it asks nobody. Who reads it, where they are and what time it is
//! comes from whoever calls: a [`Region`], a time zone and a now. A browser runs this too, so there is no `Instant`, no
//! thread, no file and no tokio in it.

mod amounts;
mod file_kinds;
mod lists;
mod region;
mod says;
mod search;
mod times;

pub use amounts::{count, dollars, length, many, money, plain, playback_time, size};
pub use file_kinds::{can_open, ending, is_markdown, is_program, is_text};
pub use lists::{and, capital, cut, listed, listed_in_short, or, sentence, shortened};
pub use region::{Region, clock};
pub use says::{About, Line, Reveals, Says, line, together};
pub use search::search_key;
pub use times::{Moment, Urgency, day_name, due, planned_day, read_time};
