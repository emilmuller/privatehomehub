//! What the calendar needs from calls.

pub use hub_calls_ui::{MeetingLink, can_join, change_meeting, meet, meeting_link, plan_meeting};

/// Whether somebody can add a meeting to an event.
pub fn can_plan() -> bool {
    true
}
