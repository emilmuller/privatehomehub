//! How apps see what is in the books.

use hub_ai::{Part, Stop};
use hub_protocol::ai::{AiPart, Call, Entry as Shown, EntryBody, WaitsFor};

use crate::{
    books::{Body, Entry, StoredCall},
    tools,
};

/// None for what is only between the hub and the AI.
pub fn entry(entry: &Entry) -> Option<Shown> {
    let body = match &entry.body {
        Body::Setup { .. } | Body::Background { .. } => return None,
        Body::Person { content, .. } => EntryBody::Person { content: content.clone() },
        Body::Notice { text, .. } => EntryBody::Notice { text: text.clone() },
        Body::Ai { reply } => EntryBody::Ai {
            parts: reply.parts.iter().map(part).collect(),
            interrupted: reply.stop == Stop::Interrupted,
        },
        Body::Result { call, output, failed, .. } => {
            EntryBody::Result { call: call.clone(), output: output.clone(), failed: *failed }
        }
        Body::Summary { text, .. } => EntryBody::Summary { text: text.clone() },
    };
    Some(Shown { id: entry.id, created_at: entry.created_at, body })
}

fn part(part: &Part) -> AiPart {
    match part.clone() {
        Part::Thinking { text } => AiPart::Thinking { text },
        Part::Text { text } => AiPart::Text { text },
        Part::Provider { title } => AiPart::Provider { title },
        Part::Call(call) => AiPart::Call {
            title: tools::title(&call.name, &call.input),
            id: call.id,
            name: call.name,
            input: call.input,
        },
    }
}

pub fn call(call: &StoredCall, waits_for: Option<WaitsFor>) -> Call {
    Call {
        id: call.id,
        conversation: call.conversation,
        call: call.call.id.clone(),
        name: call.call.name.clone(),
        title: tools::title(&call.call.name, &call.call.input),
        waits_for,
    }
}
