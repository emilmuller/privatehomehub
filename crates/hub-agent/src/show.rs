//! How apps see what is in the books.

use hub_ai::{Part, Stop};
use hub_protocol::ai::{AiPart, Call, Entry as Shown, EntryBody, WaitsFor, computer::FileChange};

use crate::{
    books::{Body, Entry, StoredCall},
    hidden, tools,
};

const HELPER: &str = "Helper “";
const IS_DONE: &str = "” finished.\n\n";

const COMPUTER: &str = "News from the person's computer: ";

/// How the AI hears that something happened on the computer by itself. The first line says what.
pub fn from_the_computer(news: &str) -> String {
    format!("{COMPUTER}{news}")
}

/// How the AI hears from a helper that is done.
pub fn report(title: &str, answer: &str) -> String {
    format!("{HELPER}{title}{IS_DONE}{answer}")
}

/// None for what is only between the hub and the AI.
pub fn entry(entry: &Entry) -> Option<Shown> {
    let body = match &entry.body {
        Body::Setup { .. } | Body::Background { .. } | Body::Pause { .. } => return None,
        Body::Person { content, .. } => EntryBody::Person { content: content.clone() },
        Body::Notice { text, .. } if text.starts_with(COMPUTER) => {
            let news = &text[COMPUTER.len()..];
            let (headline, rest) = news.split_once('\n').unwrap_or((news, ""));
            let report = (!rest.trim().is_empty()).then(|| hidden::text(rest.trim_matches('\n')));
            EntryBody::Notice { text: hidden::text(headline), report }
        }
        Body::Notice { text, .. } => match text.split_once(IS_DONE) {
            Some((helper, report)) if helper.starts_with(HELPER) => EntryBody::Notice {
                text: format!("{helper}{}", IS_DONE.trim_end_matches(['.', '\n'])),
                report: Some(hidden::text(report)),
            },
            _ => EntryBody::Notice { text: text.clone(), report: None },
        },
        Body::Ai { reply, made } => EntryBody::Ai {
            parts: reply.parts.iter().flat_map(|one| said(one).into_iter().chain([part(one)])).collect(),
            interrupted: reply.stop == Stop::Interrupted,
            made: made.clone(),
        },
        Body::Result { call, output, failed, extras, .. } => EntryBody::Result {
            call: call.clone(),
            output: hidden::text(output),
            failed: *failed,
            pictures: extras.pictures.clone(),
            changes: extras
                .changes
                .iter()
                .map(|change| FileChange { diff: hidden::text(&change.diff), ..change.clone() })
                .collect(),
            paper: extras.paper,
        },
        Body::Summary { text, .. } => EntryBody::Summary { text: text.clone() },
    };
    Some(Shown { id: entry.id, created_at: entry.created_at, body })
}

/// What the AI says inside of a call looks as if it had said it before.
fn said(part: &Part) -> Option<AiPart> {
    let Part::Call(call) = part else { return None };
    Some(AiPart::Text { text: tools::shown_words(&call.name, &call.input)?.into() })
}

fn part(part: &Part) -> AiPart {
    match part.clone() {
        Part::Thinking { text } => AiPart::Thinking { text },
        Part::Text { text } => AiPart::Text { text },
        Part::Provider { title } => AiPart::Provider { title },
        Part::Call(call) => AiPart::Call {
            title: hidden::text(&tools::title(&call.name, &call.input)),
            id: call.id,
            name: call.name,
            input: hidden::value(&call.input),
        },
    }
}

pub fn call(call: &StoredCall, waits_for: Option<WaitsFor>) -> Call {
    Call {
        id: call.id,
        conversation: call.conversation,
        call: call.call.id.clone(),
        name: call.call.name.clone(),
        title: hidden::text(&tools::title(&call.call.name, &call.call.input)),
        waits_for,
    }
}
