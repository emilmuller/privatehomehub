//! What becomes of the part of a conversation that a person replaces.
//!
//! They write a message again, or want another answer to it. The part after it stays in the books, but the AI doesn't read
//! it any more. So it either gets undone what it did there, or the AI hears what is still there. Otherwise it would do the
//! same thing twice.

use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use hub_protocol::{
    access::Saved,
    ai::{
        Computer,
        computers::{Ask, Step, Undone},
    },
    changes::{Change, ChangedThing, Changes, How, Reverted},
};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    books::{Body, Entry, Extras},
    computers::understood,
    deeds::HubRequest,
    show::{self, Since},
};

/// A helper that is told to stop does so after its current step at the latest.
const HELPERS_STOP: Duration = Duration::from_secs(20);

/// So many things are named one by one.
const MOST_NAMED: usize = 30;

/// What was done after a message, also by helpers.
struct Done {
    deeds: Vec<Uuid>,
    /// What the conversation says about it itself. The history of the hub doesn't go back as far.
    saved: Vec<Saved>,
    /// The last one first.
    files: BTreeMap<Uuid, OnComputer>,
}

struct OnComputer {
    computer: Computer,
    steps: Vec<Step>,
    paths: Vec<String>,
}

/// Sees to what the AI did since the message `since`, and returns what it should know about that. `kept` is what the
/// conversation still consists of.
pub async fn settle(
    account: &Arc<Account>,
    talk: Uuid,
    since: Uuid,
    kept: &[Entry],
    undo: bool,
) -> Result<Option<String>> {
    stop_helpers(account, talk, since).await?;
    let done = done_since(account, talk, since).await?;
    let changes = changes(account, &done.deeds).await?;
    // Something that also belongs to what is still there would go away with it.
    let of_what_is_kept: HashSet<Uuid> = kept.iter().filter_map(|entry| deed_of(&entry.body)).collect();
    let mut report = Report { unknown: not_in(&changes, &done.saved), ..Report::default() };
    for change in changes.iter().filter(|change| change.undone.is_none()) {
        if !undo {
            report.is_there.extend(names(change));
            continue;
        }
        if !change.can_undo || of_what_is_kept.contains(&change.id) {
            report.stays.extend(names(change));
            continue;
        }
        let path = format!("/changes/{}/undo", change.id);
        match ask::<Reverted>(account, HubRequest { method: "POST", path, body: None }).await {
            Ok(Reverted { stayed }) => {
                report.undone += 1;
                report.edited_since += stayed;
            }
            Err(error) => {
                tracing::warn!("What the AI did could not be undone: {error:#}");
                report.stays.extend(names(change));
            }
        }
    }
    for OnComputer { computer, steps, paths } in done.files.into_values() {
        if !undo {
            report.is_there.extend(paths.iter().map(|path| format!("Changed “{path}” on “{}”", computer.name)));
            continue;
        }
        let ask = Ask::Undo { folder: computer.folder.clone(), steps, again: false, anyway: false };
        let went = account.ask_computer(computer.device_id, ask).await.map_err(|error| error.to_string());
        let went = went.and_then(|answer| understood::<Undone>(answer).map_err(|error| error.to_string()));
        match went {
            Ok(Undone::Done(_)) => report.undone += 1,
            Ok(Undone::ChangedSince(files)) => {
                let files =
                    files.iter().map(|path| format!("“{path}” on “{}”, someone edited it since", computer.name));
                report.stays.extend(files);
            }
            Err(why) => {
                report.stays.extend(paths.iter().map(|path| format!("“{path}” on “{}”: {why}", computer.name)));
            }
        }
    }
    Ok(report.in_words())
}

#[derive(Default)]
struct Report {
    is_there: Vec<String>,
    /// How many changes went back.
    undone: usize,
    stays: Vec<String>,
    /// What the history doesn't know any more.
    unknown: Vec<String>,
    edited_since: usize,
}

impl Report {
    /// `None` if there is nothing to know.
    fn in_words(&self) -> Option<String> {
        let stays =
            self.edited_since > 0 || [&self.is_there, &self.stays, &self.unknown].iter().any(|all| !all.is_empty());
        let went = match (self.undone > 0, stays) {
            (true, false) => Since::Undone,
            (true, true) => Since::PartlyUndone,
            (false, true) => Since::Kept,
            (false, false) => return None,
        };
        let mut text =
            String::from("The next message replaces an earlier one, and you no longer see what came after that one.");
        if self.undone > 0 {
            text += " What you changed there is undone.";
        }
        if self.edited_since > 0 {
            let count = self.edited_since;
            let _ = write!(text, " {count} of the changes stayed, because someone has changed the same things since.");
        }
        let parts = [
            ("You did this there, and it is still in place:", &self.is_there),
            ("This could not be undone:", &self.stays),
            (
                "The history of changes doesn't have this, so it may still be in place. Look before you do it again:",
                &self.unknown,
            ),
        ];
        for (about, things) in parts.into_iter().filter(|(_, things)| !things.is_empty()) {
            let _ = write!(text, "\n{about}");
            list(&mut text, things);
        }
        if !self.is_there.is_empty() || !self.stays.is_empty() {
            text += "\nGo on from there instead of doing it again.";
        }
        Some(show::since_then(went, &text))
    }
}

fn list(text: &mut String, things: &[String]) {
    for thing in things.iter().take(MOST_NAMED) {
        let _ = write!(text, "\n- {thing}");
    }
    if things.len() > MOST_NAMED {
        let _ = write!(text, "\n- {} more", things.len() - MOST_NAMED);
    }
}

fn names(change: &Change) -> impl Iterator<Item = String> {
    let more = (change.more > 0).then(|| format!("{} more", change.more));
    change.things.iter().map(name).chain(more)
}

fn name(thing: &ChangedThing) -> String {
    named(thing.how, &thing.kind, &thing.name, thing.id)
}

/// Such as `Added the event “Dentist”`.
fn named(how: How, kind: &str, name: &str, id: Option<Uuid>) -> String {
    let how = match how {
        How::Added => "Added",
        How::Changed => "Changed",
        How::Deleted => "Deleted",
    };
    let id = id.map(|id| format!(", id {id}")).unwrap_or_default();
    match name {
        "" => format!("{how} the {kind}{id}"),
        name => format!("{how} the {kind} “{name}”{id}"),
    }
}

/// What was saved without a trace of it in the history, for example because the history begins later.
fn not_in(changes: &[Change], saved: &[Saved]) -> Vec<String> {
    // Some things are only counted there, and they are the ones that are missing here.
    if changes.iter().any(|change| change.more > 0) {
        return Vec::new();
    }
    let things: Vec<_> = changes.iter().flat_map(|change| &change.things).collect();
    let is_known = |one: &&Saved| {
        things.iter().any(|thing| thing.id == Some(one.id) || (&thing.kind, &thing.name) == (&one.kind, &one.name))
    };
    let gone = saved.iter().filter(|one| !is_known(one));
    gone.map(|one| named(one.how, &one.kind, &one.name, Some(one.id))).collect()
}

fn deed_of(body: &Body) -> Option<Uuid> {
    match body {
        Body::Result { extras, .. } => extras.deed,
        Body::Notice { effects, .. } => effects.deed,
        _ => None,
    }
}

/// Those that began after this message, and those that were asked for something since.
async fn stop_helpers(account: &Arc<Account>, talk: Uuid, since: Uuid) -> Result<()> {
    let books = &account.books;
    let told: Vec<Uuid> = sqlx::query_scalar(
        "update runs set stop = true from conversations c
         where c.id = runs.conversation_id and c.parent_id = $1 and runs.state in ('working', 'waiting') and runs.id > $2
         returning c.id",
    )
    .bind(talk)
    .bind(since)
    .fetch_all(&books.pool)
    .await?;
    told.iter().for_each(|helper| account.nudge(*helper));
    let begun = Instant::now();
    while !told.is_empty() && begun.elapsed() < HELPERS_STOP {
        let query =
            "select exists (select from runs where conversation_id = any($1) and state in ('working', 'waiting'))";
        if !sqlx::query_scalar::<_, bool>(query).bind(&told).fetch_one(&books.pool).await? {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

async fn done_since(account: &Account, talk: Uuid, since: Uuid) -> Result<Done> {
    type Row = (Uuid, String, Json<Extras>);
    let rows: Vec<Row> = sqlx::query_as(
        "select e.conversation_id, e.body->>'call', e.body
         from entries e join conversations c on c.id = e.conversation_id
         where (c.id = $1 or c.parent_id = $1) and e.kind = 'result' and e.id > $2
             and (e.body->>'deed' is not null or e.body->'changes' is not null or e.body->'saved' is not null)
         order by e.id desc",
    )
    .bind(talk)
    .bind(since)
    .fetch_all(&account.books.pool)
    .await?;
    let mut done = Done { deeds: Vec::new(), saved: Vec::new(), files: BTreeMap::new() };
    // In the order in which it happened, so that something that was there only for a moment is left out.
    for (.., Json(extras)) in rows.iter().rev() {
        extras.saved.iter().cloned().for_each(|one| one.add_to(&mut done.saved));
    }
    for (conversation, call, Json(Extras { deed, changes, changed_on, .. })) in rows {
        done.deeds.extend(deed.filter(|deed| !done.deeds.contains(deed)));
        let Some(computer) = changed_on.filter(|_| !changes.is_empty()) else { continue };
        let all = done.files.entry(computer.device_id);
        let all = all.or_insert_with(|| OnComputer { computer, steps: Vec::new(), paths: Vec::new() });
        all.steps.push(Step { conversation, call });
        for change in changes {
            if !all.paths.contains(&change.path) {
                all.paths.push(change.path);
            }
        }
    }
    Ok(done)
}

/// What really came of these, the last one first.
async fn changes(account: &Account, deeds: &[Uuid]) -> Result<Vec<Change>> {
    if deeds.is_empty() {
        return Ok(Vec::new());
    }
    let only: Vec<String> = deeds.iter().map(Uuid::to_string).collect();
    let zone = account.time_zone().await?.replace('/', "%2F").replace('+', "%2B");
    let path = format!("/changes?time_zone={zone}&only={}", only.join(","));
    Ok(ask::<Changes>(account, HubRequest { method: "GET", path, body: None }).await?.changes)
}

/// Uses the hub like the person whose conversation it is.
async fn ask<T: serde::de::DeserializeOwned>(account: &Account, request: HubRequest) -> Result<T> {
    let WorksFor::Person { user, .. } = account.works_for else { anyhow::bail!("Only people replace messages") };
    let hands = account.hub.hands().context("The hub is still starting")?;
    let (status, answer) = hands.ask(user, request).await?;
    anyhow::ensure!((200..300).contains(&status), "{answer}");
    Ok(serde_json::from_value(answer)?)
}
