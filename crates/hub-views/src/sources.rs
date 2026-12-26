//! Other systems that the hub stays connected to and imports from.

use hub_protocol::sources::{Source, SourceState};
use hub_words::{Region, capital, many};
use jiff::ZonedDateTime;

/// How far it is, or what is wrong with it.
pub fn how_it_is(source: &Source, now: &ZonedDateTime, region: &Region) -> String {
    let count = |count: u64| many(count as usize, "photo or video", "photos and videos");
    let here = format!("{} imported", count(source.here));
    let failed = match source.failed {
        0 => String::new(),
        failed => format!(". {} failed and will be retried", count(failed)),
    };
    match &source.state {
        _ if source.paused => format!("Paused. {here}"),
        SourceState::Trouble { why } => {
            // Some of them are questions.
            let why = capital(why);
            let end = if why.ends_with(['.', '?', '!']) { "" } else { "." };
            format!("{why}{end} The hub will try again. {here}")
        }
        SourceState::Working if source.waiting > 0 => {
            format!("{here}, {} remaining", many(source.waiting as usize, "more", "more"))
        }
        SourceState::Working => format!("{here}. Checking for photos…"),
        SourceState::Done => match source.looked_at.filter(|_| source.stay_connected) {
            Some(then) => format!("{here}{failed}. Last checked {}", region.ago(then, now)),
            None => format!("{here}{failed}"),
        },
    }
}
