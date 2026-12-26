//! What somebody is writing, and what waits until it goes out.

use std::collections::BTreeSet;

use hub_protocol::mail::{Draft, DraftState};
use jiff::{Timestamp, ToSpan};
use uuid::Uuid;

/// What goes out later, the first one first. `late` are those that the hub tries to send again and again.
pub fn scheduled<'a>(drafts: &'a [Draft], late: &BTreeSet<Uuid>, now: Timestamp) -> Vec<(Timestamp, &'a Draft)> {
    // The others are only given a moment to change one's mind.
    let soon = now + 30.seconds();
    let all = drafts.iter().filter_map(|draft| match draft.state {
        DraftState::Waiting { until, ref problem } if until > soon || problem.is_some() => Some((until, draft)),
        // It does not leave the list for the moment in which the hub tries it.
        DraftState::Sending if late.contains(&draft.id) => Some((soon, draft)),
        _ => None,
    });
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(|(until, _)| *until);
    all
}

/// What somebody has begun and not sent.
pub fn open_drafts(drafts: &[Draft]) -> impl Iterator<Item = &Draft> {
    let is_open = |draft: &&Draft| matches!(draft.state, DraftState::Writing | DraftState::Failed { .. });
    drafts.iter().filter(is_open).filter(|draft| says_something(draft))
}

/// Whether somebody wrote anything in it. The receivers and the subject of an answer are there by themselves.
fn says_something(draft: &Draft) -> bool {
    let content = &draft.content;
    let is_begun = draft.thread.is_none() && !(content.to.is_empty() && content.subject.trim().is_empty());
    is_begun || !content.text.trim().is_empty() || !draft.files.is_empty() || content.is_for_calendars()
}
