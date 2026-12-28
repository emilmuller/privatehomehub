//! What the AI can learn from its own work: where it took a detour, what they corrected or undid, what they turned down, and
//! what comes up again and again.
//!
//! The keeper of the wiki gets this together with what is new, see [`crate::tidy`]. The hub counts all of it, so it does not
//! depend on what a model remembers about itself. What comes of it stands on pages that people can read and change.

use std::collections::{BTreeMap, HashMap};

use hub_ai::Part;
use hub_home::{Home, learning::Repeated, undo::Change};
use hub_protocol::changes::ChangedThing;
use hub_words::shortened;
use jiff::{Timestamp, tz::TimeZone};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde_json::{Map, Value};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    books::Body,
    tools,
};

/// Some work simply takes this many steps. Whatever takes more could perhaps be done in fewer.
const MANY_STEPS: usize = 8;

/// Of one conversation.
const MOST_STEPS: usize = 30;
const LONGEST_STEP: usize = 120;
const LONGEST_PROBLEM: usize = 160;

const MOST_CORRECTIONS: usize = 20;
const MOST_REPEATED: usize = 30;
const MOST_FIELDS: usize = 4;

/// They have to talk to the AI some before anything can come up again.
const ENOUGH_TALKS: usize = 10;
const MOST_TALKS: i64 = 80;

const DAY: &str = "%a %-d %b %Y";
const TIME: &str = "%a %-d %b, %H:%M";

/// Work that could be better the next time.
pub struct Detour {
    /// Its steps, in words.
    pub text: String,
    /// How many of them didn't work.
    pub failed: usize,
}

/// Which steps the work took in these conversations, each since this entry. Only of those in which it could be better.
pub async fn detours(account: &Account, talks: &[(Uuid, Uuid)]) -> anyhow::Result<HashMap<Uuid, Detour>> {
    let (ids, since): (Vec<Uuid>, Vec<Uuid>) = talks.iter().copied().unzip();
    let rows: Vec<(Uuid, Json<Body>)> = sqlx::query_as(
        "select e.conversation_id, e.body from entries e
         join unnest($1::uuid[], $2::uuid[]) looked_at (talk, since) on looked_at.talk = e.conversation_id
         where e.id >= looked_at.since and not e.replaced and (e.kind = 'ai' or e.kind = 'result' and (e.body ->> 'failed')::boolean)
         order by e.conversation_id, e.id limit 4000",
    )
    .bind(&ids)
    .bind(&since)
    .fetch_all(&account.books.pool)
    .await?;
    let mut steps: HashMap<Uuid, Vec<Taken>> = HashMap::new();
    for (talk, Json(body)) in rows {
        let steps = steps.entry(talk).or_default();
        match body {
            Body::Ai { reply, .. } => steps.extend(reply.parts.into_iter().filter_map(|part| match part {
                Part::Call(call) => {
                    let title = tools::title(&call.name, &call.input);
                    Some(Taken { call: call.id, title: shortened(&title, LONGEST_STEP), problem: None })
                }
                _ => None,
            })),
            Body::Result { call, output, failed: true, .. } => {
                if let Some(step) = steps.iter_mut().rev().find(|step| step.call == call) {
                    step.problem = Some(shortened(&output.replace('\n', " "), LONGEST_PROBLEM));
                }
            }
            _ => {}
        }
    }
    Ok(steps.into_iter().filter_map(|(talk, steps)| Some((talk, in_steps(&steps)?))).collect())
}

struct Taken {
    call: String,
    title: String,
    problem: Option<String>,
}

fn in_steps(steps: &[Taken]) -> Option<Detour> {
    let failed = steps.iter().filter(|step| step.problem.is_some()).count();
    if steps.len() < MANY_STEPS && failed == 0 {
        return None;
    }
    let mut text = format!("How that went: you took {}", hub_words::many(steps.len(), "step", "steps"));
    if failed > 0 {
        text += &format!(", and {failed} of them didn't work");
    }
    for step in steps.iter().take(MOST_STEPS) {
        text += &match &step.problem {
            Some(problem) => format!("\n- {} (didn't work: {problem})", step.title),
            None => format!("\n- {}", step.title),
        };
    }
    if steps.len() > MOST_STEPS {
        text += &format!("\n- and {} more", steps.len() - MOST_STEPS);
    }
    Some(Detour { text: text + "\n", failed })
}

/// What this person corrected, undid or did not want since then.
pub async fn corrections(
    account: &Account,
    is_private: bool,
    since: Timestamp,
    zone: &TimeZone,
) -> anyhow::Result<String> {
    let WorksFor::Person { person, .. } = &account.works_for else { return Ok(String::new()) };
    let mut said = String::new();
    // What the hub keeps elsewhere, such as a calendar or a mailbox.
    let undone: Vec<(String, SqlTimestamp, Json<Vec<ChangedThing>>)> = sqlx::query_as(
        "select c.title, b.undone_at, b.things from backs b join conversations c on c.id = b.conversation_id
         where b.undone_at > $1 and c.private = $2 and json_array_length(b.things) > 0
         order by b.undone_at desc limit $3",
    )
    .bind(since.to_sqlx())
    .bind(is_private)
    .bind(MOST_CORRECTIONS as i64)
    .fetch_all(&account.books.pool)
    .await?;
    for (title, at, Json(things)) in undone {
        let things =
            things.iter().take(MOST_FIELDS).map(|thing| format!("{} “{}”", thing.kind.replace('_', " "), thing.name));
        let things = things.collect::<Vec<_>>().join(", ");
        said += &format!(
            "- {}, undone what you did in “{title}”: {things}\n",
            zone.to_datetime(at.to_jiff()).strftime(DAY)
        );
    }
    let home = home_of(account, is_private);
    let deeds = home.deeds(None, Some(true), None, 200, MOST_FIELDS).await?;
    let undone = deeds.iter().filter_map(|deed| Some((deed, deed.undone.as_ref()?)));
    let theirs = undone.filter(|(_, undone)| undone.at > since && undone.by == Some(*person));
    for (deed, undone) in theirs.take(MOST_CORRECTIONS) {
        let rows: Vec<String> = deed.rows.iter().filter_map(in_words).collect();
        let day = zone.to_datetime(undone.at).strftime(DAY).to_string();
        said += &format!("- {day}, undone what you did: {}\n", rows.join("; "));
    }
    for corrected in home.corrected(since, Some(*person), MOST_CORRECTIONS).await? {
        if let Some(words) = in_words(&corrected.change) {
            let day = zone.to_datetime(corrected.at).strftime(DAY).to_string();
            said += &format!("- {day}, changed what you had written: {words}\n");
        }
    }
    let turned_down: Vec<(String, String, SqlTimestamp, Option<String>)> = sqlx::query_as(
        "select i.title, i.text, i.ended_at, c.model from ideas i join conversations c on c.id = i.conversation_id
         where i.outcome = 'not_wanted' and i.ended_at > $1 and c.private = $2 order by i.ended_at desc limit $3",
    )
    .bind(since.to_sqlx())
    .bind(is_private)
    .bind(MOST_CORRECTIONS as i64)
    .fetch_all(&account.books.pool)
    .await?;
    for (title, text, at, model) in turned_down {
        // What a model at home came up with is only for that one.
        if model.is_some_and(|name| account.is_at_home(&name)) {
            continue;
        }
        let text = shortened(&text.replace('\n', " "), LONGEST_PROBLEM);
        said += &format!("- {}, didn't want “{title}”: {text}\n", zone.to_datetime(at.to_jiff()).strftime(DAY));
    }
    Ok(said)
}

/// What this person does again and again, and when they asked what. Only if something of it is new since then.
pub async fn habits(account: &Account, is_private: bool, since: Timestamp, zone: &TimeZone) -> anyhow::Result<String> {
    let WorksFor::Person { person, .. } = &account.works_for else { return Ok(String::new()) };
    let home = home_of(account, is_private);
    let repeated = home.repeated(since, Some(*person), zone, MOST_REPEATED).await?;
    let mut said: String = repeated.iter().map(again).collect();
    let talks: Vec<(String, SqlTimestamp, Option<String>)> = sqlx::query_as(
        "select title, created_at, model from conversations
         where kind = 'chat' and private = $1 and title <> '' and created_at > now() - interval '30 days'
         order by created_at desc limit $2",
    )
    .bind(is_private)
    .bind(MOST_TALKS)
    .fetch_all(&account.books.pool)
    .await?;
    let is_new = talks.first().is_some_and(|(_, at, _)| at.to_jiff() > since);
    let mut asked: BTreeMap<Timestamp, String> = BTreeMap::new();
    for (title, at, model) in talks {
        if !model.is_some_and(|name| account.is_at_home(&name)) {
            asked.insert(at.to_jiff(), title);
        }
    }
    if is_new && asked.len() >= ENOUGH_TALKS {
        said += "Conversations of the last 30 days:\n";
        for (at, title) in asked {
            said += &format!("- {}: “{title}”\n", zone.to_datetime(at).strftime(TIME));
        }
    }
    Ok(said)
}

/// Where the data is that conversations of this kind are about first.
fn home_of(account: &Account, is_private: bool) -> &Home {
    if is_private { &account.private.home } else { &account.home.home }
}

fn again(repeated: &Repeated) -> String {
    let Repeated { table, name, days, thing, .. } = repeated;
    let shown: Vec<String> = days.iter().rev().take(6).rev().map(|day| day.strftime(DAY).to_string()).collect();
    let id = thing.map(|id| format!(", the last one has id {id}")).unwrap_or_default();
    format!("- Added “{name}” to {table} on {} days, such as {}{id}\n", days.len(), shown.join(", "))
}

/// One change of a row, with what is different. Nothing if that says nothing to anybody.
fn in_words(change: &Change) -> Option<String> {
    let row = |text: &Option<String>| serde_json::from_str::<Map<String, Value>>(text.as_deref()?).ok();
    let (was, became) = (row(&change.was), row(&change.became));
    let either = became.as_ref().or(was.as_ref())?;
    let name = ["name", "title", "text", "what"].iter().find_map(|column| either.get(*column)?.as_str());
    let table =
        either.get("kind").and_then(Value::as_str).filter(|_| change.table == "entities").unwrap_or(&change.table);
    let called = name.map(|name| format!("{table} “{}”", shortened(name, 80))).unwrap_or_else(|| table.to_owned());
    let (was, became) = match (&was, &became) {
        (Some(was), Some(became)) => (was, became),
        (Some(_), None) => return Some(format!("{called}, deleted")),
        _ => return Some(format!("{called}, added")),
    };
    let short = |value: &Value| match value {
        Value::Null => "nothing".to_owned(),
        Value::String(text) => shortened(text, 80),
        other => shortened(&other.to_string(), 80),
    };
    let fields = became.iter().filter(|(column, value)| was.get(*column) != Some(value));
    let fields = fields.map(|(column, value)| {
        format!("{column} from {} to {}", was.get(column).map_or("nothing".into(), short), short(value))
    });
    let fields: Vec<String> = fields.take(MOST_FIELDS).collect();
    (!fields.is_empty()).then(|| format!("{called}, {}", fields.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(title: &str, problem: Option<&str>) -> Taken {
        Taken { call: String::new(), title: title.into(), problem: problem.map(str::to_owned) }
    }

    #[test]
    fn only_a_detour_is_worth_a_look() {
        assert!(in_steps(&[step("Open example.org", None), step("Look at the page", None)]).is_none());
        let detour = in_steps(&[step("Open example.org", Some("Not found")), step("Search", None)]).unwrap();
        let words = detour.text;
        assert_eq!(detour.failed, 1);
        assert!(words.starts_with("How that went: you took 2 steps, and 1 of them didn't work\n"), "{words}");
        assert!(words.contains("- Open example.org (didn't work: Not found)\n- Search"), "{words}");
        let many: Vec<Taken> = (0..40).map(|_| step("Look", None)).collect();
        assert!(in_steps(&many).unwrap().text.contains("and 10 more"));
    }

    #[test]
    fn a_change_says_what_is_different() {
        let change = |was: Option<&str>, became: Option<&str>| {
            let text = |text: Option<&str>| text.map(str::to_owned);
            in_words(&Change { table: "chores".into(), was: text(was), became: text(became) })
        };
        let row = r#"{"id": 1, "name": "Bins", "day": "Mon"}"#;
        assert_eq!(change(Some(row), None).unwrap(), "chores “Bins”, deleted");
        let moved = change(Some(row), Some(r#"{"id": 1, "name": "Bins", "day": "Tue"}"#)).unwrap();
        assert_eq!(moved, "chores “Bins”, day from Mon to Tue");
        assert!(change(Some(row), Some(row)).is_none());
    }
}
