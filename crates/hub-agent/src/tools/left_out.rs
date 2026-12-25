//! What belongs on no page. Whoever keeps a wiki says so of each thing that no line rests on, with a reason that can be
//! checked. In words of its own, a model also says that it has written something when it has not.

use std::collections::HashSet;

use hub_wiki::WikiError;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Work, page::WritePage};
use crate::{
    books::{Body, Entry, Talk},
    tidy,
};

#[derive(Deserialize, JsonSchema)]
pub struct LeaveOutInput {
    /// The ids of the memos and documents.
    ids: Vec<Uuid>,
    /// Why they belong on no page.
    reason: Reason,
    /// For said_already: the name of the page that says the same.
    #[serde(default)]
    page: Option<String>,
    /// For said_already: the number of the line there, as read_page shows it.
    #[serde(default)]
    line: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Reason {
    /// Small talk, or only true for a few days. If memos contradict each other, both belong on a page, one line against the
    /// other.
    Passing,
    /// A line of a page says the same already.
    SaidAlready,
    /// The calendar, a list or a detail about a person has it, and there is nothing to add.
    KeptElsewhere,
    /// A document that nobody will want to be led to.
    OfNoUse,
}

/// Whether a page with this source was refused and it has not been on another one since. Some models then drop what they
/// wanted to write. They hear about it once.
fn was_refused(path: &[Entry], id: Uuid) -> bool {
    let id = id.to_string();
    let calls =
        path.iter().filter_map(|entry| if let Body::Ai { reply, .. } = &entry.body { Some(reply) } else { None });
    let calls = calls.flat_map(|reply| reply.calls()).filter(|call| call.input.to_string().contains(&id));
    let about: HashSet<&str> = calls.map(|call| call.id.as_str()).collect();
    let last = path.iter().rev().find_map(|entry| match &entry.body {
        Body::Result { call, name, failed, .. } if about.contains(call.as_str()) => match name.as_str() {
            WritePage::NAME => Some(*failed),
            LeaveOut::NAME => Some(false),
            _ => None,
        },
        _ => None,
    });
    last.unwrap_or(false)
}

pub struct LeaveOut;

impl Job for LeaveOut {
    type Input = LeaveOutInput;
    const NAME: &'static str = "leave_out";
    const ABOUT: &'static str = "Says that memos or documents belong on no page of this wiki. If they belong on a page \
        that is not there yet, make it with write_page instead.";
    const CHANGES: bool = true;

    fn title(_: &Self::Input) -> String {
        "Leaving something out of the wiki".into()
    }

    fn is_offered(talk: &Talk) -> bool {
        tidy::is_tidying(talk)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        if input.reason == Reason::SaidAlready {
            let (Some(page), Some(line)) = (&input.page, input.line) else {
                return Err(Failure("Say in page and line where it stands. If no line says it, write one".into()));
            };
            let shelf = account.own_shelf(work.is_private()).await?;
            let known = match shelf.wiki.page_called(page, shelf.sight).await {
                Ok(known) => known,
                Err(WikiError::NotFound) => {
                    return Err(Failure(format!("There is no page called “{page}”. Make it with write_page")));
                }
                Err(other) => return Err(other.into()),
            };
            if !known.lines.iter().any(|known| known.number == line) {
                return Err(Failure(format!("“{page}” has no line {line}. Look with read_page, or write the line")));
            }
        }
        let books = &account.books;
        let head = books.talk(work.talk.shown.id).await?.and_then(|talk| talk.head);
        let path = books.path(head).await?;
        let wanted = input.ids.iter().filter(|id| was_refused(&path, **id)).map(Uuid::to_string).collect::<Vec<_>>();
        if matches!(input.reason, Reason::Passing | Reason::OfNoUse) && !wanted.is_empty() {
            return Err(Failure(format!(
                "You wanted to write about {}, and write_page said what was wrong with that. Correct it and call write_page \
                 again. If it belongs on no page after all, call leave_out once more",
                wanted.join(", ")
            )));
        }
        tidy::decided(account, work.talk.shown.id, &input.ids).await?;
        Ok("They stay off the pages.".to_owned().into())
    }
}

#[cfg(test)]
mod tests {
    use hub_ai::{Part, Reply, Stop, ToolCall, Usage};
    use jiff::Timestamp;
    use serde_json::json;

    use super::*;

    fn called(name: &str, id: Uuid, failed: bool) -> [Entry; 2] {
        let call = format!("call-{}", Uuid::now_v7());
        let input = json!({ "steps": [{ "text": "Leaks", "sources": [{ "id": id, "quote": "leaks" }] }] });
        let parts = vec![Part::Call(ToolCall { id: call.clone(), name: name.into(), input })];
        let reply = Reply { parts, stop: Stop::Calls, usage: Usage::default(), original: None };
        let output = String::new();
        [
            Body::Ai { reply, made: None },
            Body::Result { call, name: name.into(), output, failed, extras: Default::default() },
        ]
        .map(|body| Entry { id: Uuid::now_v7(), created_at: Timestamp::now(), body })
    }

    #[test]
    fn what_could_not_be_written_is_not_dropped_at_once() {
        let (tap, roof) = (Uuid::now_v7(), Uuid::now_v7());
        let mut path = called(WritePage::NAME, tap, true).to_vec();
        assert!(was_refused(&path, tap) && !was_refused(&path, roof));
        let refused = path.clone();
        path.extend(called(LeaveOut::NAME, tap, true));
        assert!(!was_refused(&path, tap), "it was told once");
        path = refused;
        path.extend(called(WritePage::NAME, tap, false));
        assert!(!was_refused(&path, tap), "it is on a page");
    }
}
