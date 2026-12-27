//! Chats with the assistant that somebody takes out of the hub, and those that they bring from another one.
//!
//! Everything keeps its id, because the ids of a chat are only known in the books of one person. So bringing a chat once
//! more does nothing, and what refers to it still finds it.

use hub_protocol::{
    Bytes,
    ai::{ConversationKind, Effects},
    data::{ChatCopy, DATA_FORMAT, EntryCopy, KeptCopy},
};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use serde_json::value::to_raw_value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::books::{Body, Books, Talk};

type Result<T> = sqlx::Result<T>;

/// How far helpers of helpers go at most.
const DEEPEST: usize = 4;

/// Everything that is in a chat. `None` if there is no such chat.
pub async fn take(books: &Books, id: Uuid) -> Result<Option<ChatCopy>> {
    match books.talk(id).await? {
        Some(talk) => copy(books, talk, 0).await.map(Some),
        None => Ok(None),
    }
}

async fn copy(books: &Books, talk: Talk, depth: usize) -> Result<ChatCopy> {
    let Talk { shown, head, knows_until, .. } = talk;
    let mut known = books.path(head).await?;
    // What a helper knows from its chat comes along with the chat.
    let since = knows_until.and_then(|last| known.iter().position(|entry| entry.id == last)).map_or(0, |last| last + 1);
    let path = known.split_off(since);
    let knows_until = known.into_iter().rev().find_map(|entry| portable(entry.body).map(|_| entry.id));
    let mut entries: Vec<(Uuid, Timestamp, Body)> =
        path.into_iter().filter_map(|entry| Some((entry.id, entry.created_at, portable(entry.body)?))).collect();
    keep_what_is_finished(&mut entries, |(_, _, body)| body);
    let entries = entries.into_iter().map(|(id, at, body)| {
        let body = to_raw_value(&body).map_err(|error| sqlx::Error::Encode(error.into()))?;
        Ok(EntryCopy { id, at, body })
    });
    let kept: Vec<(Uuid, String, Vec<u8>)> =
        sqlx::query_as("select id, media_type, content from kept where conversation_id = $1 order by created_at, id")
            .bind(shown.id)
            .fetch_all(&books.pool)
            .await?;
    let kept = kept.into_iter().map(|(id, media_type, content)| KeptCopy { id, media_type, content: Bytes(content) });
    let mut helpers = Vec::new();
    if depth < DEEPEST {
        for helper in books.helpers_of(shown.id).await? {
            helpers.push(Box::pin(copy(books, helper, depth + 1)).await?);
        }
    }
    Ok(ChatCopy {
        format: DATA_FORMAT,
        id: shown.id,
        title: shown.title,
        created_at: shown.created_at,
        updated_at: shown.updated_at,
        // What the assistant did by itself is not among the chats, so it does not turn up there in another hub.
        archived: shown.archived || matches!(shown.kind, ConversationKind::Task | ConversationKind::Idea),
        project: shown.project,
        calls: shown.calls,
        knows_until,
        entries: entries.collect::<Result<_>>()?,
        kept: kept.collect(),
        helpers,
    })
}

/// Whether a chat from another hub is new here. Nothing in it is trusted to be open, so the assistant asks before
/// anything in it leaves the home.
pub async fn bring(books: &Books, copy: &ChatCopy, project: Option<Uuid>) -> anyhow::Result<bool> {
    let mut tx = books.pool.begin().await?;
    let is_new = add(&mut tx, copy, None, project, 0).await?;
    tx.commit().await?;
    Ok(is_new)
}

async fn add(
    tx: &mut PgConnection,
    copy: &ChatCopy,
    parent: Option<Uuid>,
    project: Option<Uuid>,
    depth: usize,
) -> anyhow::Result<bool> {
    let mut entries = Vec::new();
    for entry in &copy.entries {
        let body: Body = serde_json::from_str(entry.body.get())?;
        entries.extend(portable(body).map(|body| (entry.id, entry.at, body)));
    }
    keep_what_is_finished(&mut entries, |(_, _, body)| body);
    // Without the chat as it was then, a helper only knows what it did itself.
    let known = "select id from entries where id = $1 and conversation_id = $2";
    let knows_until: Option<Uuid> =
        sqlx::query_scalar(known).bind(copy.knows_until).bind(parent).fetch_optional(&mut *tx).await?;
    // What it says was put into the wiki of the other hub, which comes along by itself.
    let added = sqlx::query(
        "insert into conversations
             (id, kind, parent_id, calls, title, title_by_person, project_id, private, archived, head_id, tidied_entry,
              seen_back_to, created_at, updated_at, knows_until)
         values ($1, $2, $3, $4, $5, $5 <> '', $6, true, $7, $8, $8, $8, $9, $10, $11)
         on conflict (id) do nothing",
    )
    .bind(copy.id)
    .bind(if parent.is_some() { "helper" } else { "chat" })
    .bind(parent)
    .bind(if parent.is_some() { copy.calls.as_slice() } else { &[] })
    .bind(&copy.title)
    .bind(project)
    .bind(copy.archived)
    .bind(entries.last().map(|(id, ..)| *id).or(knows_until))
    .bind(copy.created_at.to_sqlx())
    .bind(copy.updated_at.to_sqlx())
    .bind(knows_until)
    .execute(&mut *tx)
    .await?;
    if added.rows_affected() == 0 {
        return Ok(false);
    }
    let mut before = knows_until;
    for (id, at, body) in entries {
        Books::write_down(&mut *tx, copy.id, before, &body, Some((id, at))).await?;
        before = Some(id);
    }
    for kept in &copy.kept {
        sqlx::query("insert into kept (id, conversation_id, media_type, content) values ($1, $2, $3, $4)")
            .bind(kept.id)
            .bind(copy.id)
            .bind(&kept.media_type)
            .bind(&kept.content.0)
            .execute(&mut *tx)
            .await?;
    }
    for helper in copy.helpers.iter().filter(|_| depth < DEEPEST) {
        Box::pin(add(tx, helper, Some(copy.id), project, depth + 1)).await?;
    }
    Ok(true)
}

/// What of an entry means something in another hub.
fn portable(body: Body) -> Option<Body> {
    match body {
        Body::Setup { .. } | Body::Background { .. } | Body::Pause { .. } => None,
        Body::Ai { mut reply, made } => {
            // Only the account that the answer was made with can read the thoughts in it.
            reply.original = None;
            Some(Body::Ai { reply, made })
        }
        Body::Result { call, name, output, failed, mut extras } => {
            // The change cannot be undone from there.
            extras.deed = None;
            Some(Body::Result { call, name, output, failed, extras })
        }
        Body::Notice { text, note, effects } => {
            Some(Body::Notice { text, note, effects: Effects { deed: None, ..effects } })
        }
        body @ (Body::Person { .. } | Body::Summary { .. }) => Some(body),
    }
}

/// Providers refuse a conversation in which a call has no result, or a result no call. The first happens when a chat is
/// taken while the assistant works in it.
fn keep_what_is_finished<T>(entries: &mut Vec<T>, body: impl Fn(&T) -> &Body) {
    let mut whole: Vec<T> = Vec::with_capacity(entries.len());
    // The calls that wait for their results, and where the answer with them is.
    let (mut open, mut begun): (Vec<String>, usize) = (Vec::new(), 0);
    for entry in entries.drain(..) {
        if let Body::Result { call, .. } = body(&entry) {
            let Some(at) = open.iter().position(|open| open == call) else { continue };
            open.swap_remove(at);
        } else {
            if !open.is_empty() {
                whole.truncate(begun);
                open.clear();
            }
            if let Body::Ai { reply, .. } = body(&entry) {
                open.extend(reply.calls().map(|call| call.id.clone()));
                begun = whole.len();
            }
        }
        whole.push(entry);
    }
    if !open.is_empty() {
        whole.truncate(begun);
    }
    *entries = whole;
}

#[cfg(test)]
mod tests {
    use hub_ai::{Part, Reply, Stop, ToolCall, Usage};
    use serde_json::json;

    use super::*;
    use crate::books::Extras;

    fn asks(calls: &[&str]) -> Body {
        let parts =
            calls.iter().map(|id| Part::Call(ToolCall { id: (*id).into(), name: "sql".into(), input: json!({}) }));
        let reply = Reply { parts: parts.collect(), stop: Stop::Calls, usage: Usage::default(), original: None };
        Body::Ai { reply, made: None }
    }

    fn result(call: &str) -> Body {
        let extras = Extras::default();
        Body::Result { call: call.into(), name: "sql".into(), output: call.into(), failed: false, extras }
    }

    fn notice(text: &str) -> Body {
        Body::Notice { text: text.into(), note: String::new(), effects: Effects::default() }
    }

    #[test]
    fn every_call_has_its_result() {
        let kept = |mut bodies: Vec<Body>| {
            keep_what_is_finished(&mut bodies, |body| body);
            let word = |body: &Body| match body {
                Body::Notice { text, .. } => text.clone(),
                Body::Result { call, .. } => call.clone(),
                _ => "asks".into(),
            };
            bodies.iter().map(word).collect::<Vec<_>>()
        };
        let whole = vec![notice("a"), asks(&["1", "2"]), result("2"), result("1"), notice("b")];
        assert_eq!(kept(whole), ["a", "asks", "2", "1", "b"]);
        assert_eq!(kept(vec![notice("a"), asks(&["1", "2"]), result("2")]), ["a"]);
        assert_eq!(
            kept(vec![asks(&["1", "2"]), result("2"), notice("a"), asks(&["3"]), result("3")]),
            ["a", "asks", "3"]
        );
        assert_eq!(kept(vec![result("1"), notice("a"), asks(&["1"])]), ["a"]);
    }
}
