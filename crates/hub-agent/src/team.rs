//! Who works on something together, and when each of them did what, for people who look on.
//!
//! All of it is in the conversations already: the steps of the AI with their times, and the messages with who wrote them. A
//! long conversation is read only once. After that, only what was added to it.

use std::{collections::HashSet, sync::Arc, time::Duration};

use hub_protocol::{
    ai::{
        Conversation, ConversationState, Helper, WaitsFor,
        team::{Member, Passed, Span, SpanKind, SpanStep, Team},
    },
    plan::PLAN,
};
use hub_words::shortened;
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    account::Account,
    books::{self, Body, Books, CallState, Entry, HelperWork, StoredCall, Talk, text_of},
    hidden,
    settings::effort_of,
    show, tools,
};

/// Characters of what somebody said.
const LONGEST: usize = 400;
/// Shorter than this, nobody has noticed that it waited.
const NO_TIME: u64 = 400;
/// The stories of so many conversations are kept.
const MOST_STORIES: usize = 200;
/// What everybody works on is of interest for so long after it is done.
const LATELY: Duration = Duration::from_secs(60 * 60);
const MOST_AT_WORK: i64 = 40;

/// What was done in a conversation, as far as it is written down there.
#[derive(Debug, Clone, Default)]
pub struct Story {
    /// The last entry of it.
    head: Option<Uuid>,
    at: Option<Timestamp>,
    spans: Vec<Span>,
    /// What came in, from people and from other conversations.
    heard: Vec<Passed>,
    said: Option<String>,
    plan: Option<String>,
    /// The last answer with calls, until their results are here.
    round: Option<Round>,
    /// Everything that it ever asked for.
    calls: HashSet<String>,
}

#[derive(Debug, Clone)]
struct Round {
    entry: Uuid,
    at: Timestamp,
    calls: Vec<(String, SpanStep)>,
}

fn after(moment: Timestamp, milliseconds: u64) -> Timestamp {
    moment.checked_add(Duration::from_millis(milliseconds)).unwrap_or(moment)
}

fn before(moment: Timestamp, milliseconds: u64) -> Timestamp {
    moment.checked_sub(Duration::from_millis(milliseconds)).unwrap_or(moment)
}

fn step(name: &str, input: &serde_json::Value) -> SpanStep {
    let opened = if name == "open" { input["what"][0].as_str().unwrap_or_default() } else { "" };
    SpanStep {
        tool: name.into(),
        title: hidden::text(&tools::title(name, input)),
        place: opened.split('/').next().unwrap_or_default().into(),
    }
}

impl Story {
    /// Goes on with what was added to the conversation of `talk`.
    fn read(&mut self, talk: Uuid, entries: &[Entry]) {
        let mut entries = entries.iter().peekable();
        while let Some(entry) = entries.next() {
            match &entry.body {
                Body::Person { content, .. } => {
                    self.hear(talk, entry, None, &text_of(content));
                }
                Body::Notice { text, written_by: Some(from), .. } => {
                    self.hear(talk, entry, Some(*from), &show::words(text));
                }
                Body::Ai { reply, made } => {
                    // It can't have begun before the last thing that it knew.
                    let known = self.at.unwrap_or(entry.created_at);
                    let from =
                        made.as_ref().map_or(known, |made| before(entry.created_at, made.milliseconds).max(known));
                    let said = reply.text();
                    let calls: Vec<_> =
                        reply.calls().map(|call| (call.id.clone(), step(&call.name, &call.input))).collect();
                    let is_answer = calls.is_empty() && !said.trim().is_empty();
                    self.spans.push(Span {
                        what: if is_answer { SpanKind::Writes } else { SpanKind::Thinks },
                        steps: vec![],
                        from: from.min(entry.created_at),
                        until: Some(entry.created_at),
                        entry: Some(entry.id),
                    });
                    if !said.trim().is_empty() {
                        self.said = Some(shortened(&hidden::text(&said), LONGEST));
                    }
                    self.calls.extend(calls.iter().map(|(id, _)| id.clone()));
                    self.round = (!calls.is_empty()).then(|| Round { entry: entry.id, at: entry.created_at, calls });
                }
                Body::Result { .. } => {
                    // Those of one answer are written down together.
                    let mut results = vec![entry];
                    while let Some(next) = entries.next_if(|next| matches!(next.body, Body::Result { .. })) {
                        results.push(next);
                    }
                    self.end_round(&results);
                }
                _ => {}
            }
            self.at = Some(entry.created_at);
            self.head = Some(entry.id);
        }
    }

    fn hear(&mut self, to: Uuid, entry: &Entry, from: Option<Uuid>, text: &str) {
        let text = shortened(&hidden::text(text), LONGEST);
        self.heard.push(Passed { from, to, at: entry.created_at, text, entry: entry.id });
    }

    fn end_round(&mut self, results: &[&Entry]) {
        let Some(mut round) = self.round.take() else { return };
        let (mut waited, mut has_failed, mut until) = (0, false, round.at);
        for result in results {
            let Body::Result { call, name, output, failed, extras } = &result.body else { continue };
            until = until.max(result.created_at);
            has_failed |= failed;
            waited = extras.record.waited.unwrap_or(0).max(waited);
            if let Some((_, step)) = round.calls.iter_mut().find(|(id, _)| id == call)
                && let Some(title) = &extras.record.title
            {
                step.title = hidden::text(title);
            }
            if name == PLAN && !failed {
                self.plan = Some(hidden::text(output));
            }
        }
        let steps: Vec<_> = round.calls.into_iter().map(|(_, step)| step).collect();
        let span =
            |what, from, until| Span { what, steps: steps.clone(), from, until: Some(until), entry: Some(round.entry) };
        let works = if has_failed { SpanKind::Fails } else { SpanKind::Works };
        if waited < NO_TIME {
            self.spans.push(span(works, round.at, until));
            return;
        }
        let answered = after(round.at, waited).min(until);
        self.spans.push(span(SpanKind::Waits, round.at, answered));
        if until.duration_since(answered) > Duration::from_millis(NO_TIME).try_into().unwrap_or_default() {
            self.spans.push(span(works, answered, until));
        }
    }

    /// What goes on right now, which is not written down in the conversation yet.
    fn now(&self, is_writing: bool, calls: &[StoredCall], since: Timestamp) -> Vec<Span> {
        let since = self.at.unwrap_or(since);
        let span = |what, from, until| Span { what, steps: vec![], from, until, entry: None };
        if calls.is_empty() {
            let what = if is_writing { SpanKind::Writes } else { SpanKind::Thinks };
            return vec![span(what, since, None)];
        }
        let entry = self.round.as_ref().map(|round| round.entry);
        let steps: Vec<_> = calls.iter().map(|call| step(&call.call.name, &call.call.input)).collect();
        let is_person = |call: &&StoredCall| {
            call.state == CallState::Waiting && !matches!(call.waits_for, None | Some(WaitsFor::Computer { .. }))
        };
        let asked = calls.iter().filter(is_person).filter_map(|call| call.waits_since).min();
        let spans = match asked {
            None => vec![span(SpanKind::Works, since, None)],
            Some(asked) if asked <= after(since, NO_TIME) => vec![span(SpanKind::Waits, since, None)],
            Some(asked) => vec![span(SpanKind::Works, since, Some(asked)), span(SpanKind::Waits, asked, None)],
        };
        spans.into_iter().map(|span| Span { steps: steps.clone(), entry, ..span }).collect()
    }
}

/// How far a conversation is, for people.
pub async fn state(account: &Account, talk: Talk, done: HelperWork, calls: &[StoredCall]) -> sqlx::Result<Helper> {
    let first = account.line(&talk.shown).await?.into_iter().next();
    let current = calls.iter().find(|call| matches!(call.state, CallState::Started | CallState::Waiting));
    Ok(Helper {
        effort: talk.shown.effort.or(first.as_ref().map(|one| effort_of(&one.model))).unwrap_or_default(),
        by: first.map(|one| one.choice),
        doing: current.map(|call| hidden::text(&tools::title(&call.call.name, &call.call.input))),
        steps: done.steps.try_into().unwrap_or(0),
        milliseconds: done.milliseconds.try_into().unwrap_or(0),
        dollars: done.dollars,
        was_stopped: done.was_stopped,
        conversation: talk.shown,
    })
}

pub fn is_busy(talk: &Conversation) -> bool {
    matches!(talk.state, ConversationState::Working | ConversationState::Waiting)
}

/// One of a team, before it is clear which part of its story belongs there.
struct One {
    id: Uuid,
    member: Member,
    heard: Vec<Passed>,
    calls: HashSet<String>,
}

async fn story(account: &Account, talk: &Talk) -> sqlx::Result<Story> {
    let id = talk.shown.id;
    let mut story = account.stories.lock().get(&id).cloned().unwrap_or_default();
    if story.head == talk.head {
        return Ok(story);
    }
    let (goes_on, added) = account.books.path_after(talk, story.head).await?;
    if !goes_on {
        story = Story::default();
    }
    story.read(id, &added);
    // What is only between the hub and the AI was left out.
    story.head = talk.head;
    let mut stories = account.stories.lock();
    if stories.len() >= MOST_STORIES {
        stories.clear();
    }
    stories.insert(id, story.clone());
    Ok(story)
}

async fn one(account: &Account, id: Uuid, done: HelperWork) -> sqlx::Result<Option<One>> {
    // From the same moment, so that no step is missing between what is written down and what goes on.
    let Some((talk, calls)) = account.books.glance(id).await? else { return Ok(None) };
    let story = story(account, &talk).await?;
    let mut spans = story.spans.clone();
    let mut all = story.calls.clone();
    if is_busy(&talk.shown) {
        let is_writing = account.draft(id).is_some_and(|draft| !draft.text.trim().is_empty());
        spans.extend(story.now(is_writing, &calls, talk.shown.updated_at));
        all.extend(calls.iter().map(|call| call.call.id.clone()));
    }
    let is = state(account, talk, done, &calls).await?;
    let member = Member { is, said: story.said, plan: story.plan, spans };
    Ok(Some(One { id, member, heard: story.heard, calls: all }))
}

/// The conversation with this id, or the one that it does a part of the work for, with everybody who works on it.
pub async fn of(account: &Arc<Account>, talk: &Talk) -> sqlx::Result<Option<Team>> {
    let books = &account.books;
    let lead = talk.whole();
    let helpers = books.helpers(lead).await?;
    let ids: Vec<Uuid> = std::iter::once(lead).chain(helpers.iter().map(|helper| helper.shown.id)).collect();
    let mut work = books.work_of(&ids).await?;
    let Some(mut first) = one(account, lead, work.remove(&lead).unwrap_or_default()).await? else { return Ok(None) };
    let mut team = Vec::new();
    for helper in helpers {
        // What the person has replaced in the conversation is not a part of it any more, with whoever worked on it.
        let calls = &helper.shown.calls;
        if !calls.is_empty() && !calls.iter().any(|call| first.calls.contains(call)) {
            continue;
        }
        let id = helper.shown.id;
        team.extend(one(account, id, work.remove(&id).unwrap_or_default()).await?);
    }

    // Other conversations that wrote to one of them, or got something from there.
    let ids: Vec<Uuid> = std::iter::once(lead).chain(team.iter().map(|one| one.id)).collect();
    let is_in = |id: &Uuid| ids.contains(id);
    let wrote = std::iter::once(&first).chain(&team).flat_map(|one| &one.heard).filter_map(|passed| passed.from);
    let mut others: Vec<Uuid> = wrote.chain(books.written_to_by(&ids).await?).filter(|id| !is_in(id)).collect();
    others.sort_unstable();
    others.dedup();
    let mut work = books.work_of(&others).await?;
    for id in others {
        let Some(mut other) = one(account, id, work.remove(&id).unwrap_or_default()).await? else { continue };
        // Only what has to do with these.
        other.heard.retain(|passed| passed.from.as_ref().is_some_and(is_in));
        let told = std::iter::once(&first).chain(&team).flat_map(|one| &one.heard).filter(|told| told.from == Some(id));
        let Some(since) = other.heard.iter().chain(told).map(|passed| passed.at).min() else { continue };
        other.member.spans.retain(|span| span.until.is_none_or(|until| until >= since));
        team.push(other);
    }

    // A chat can be long before it gets help. That begins with the question for which it did.
    let begins = team.iter().flat_map(|one| &one.heard).map(|passed| passed.at).min();
    let begins = begins.unwrap_or(Timestamp::MAX);
    let since = first.heard.iter().rev().map(|passed| passed.at).find(|at| *at <= begins);
    if let Some(since) = since {
        first.heard.retain(|passed| passed.at >= since);
        first.member.spans.retain(|span| span.until.is_none_or(|until| until > since));
    }

    team.insert(0, first);
    let mut messages: Vec<_> = team.iter_mut().flat_map(|one| std::mem::take(&mut one.heard)).collect();
    messages.sort_by_key(|passed| (passed.at, passed.entry));
    let members = team.into_iter().map(|one| one.member).collect();
    Ok(Some(Team { members, messages, now: Timestamp::now() }))
}

/// Everything that the AI does for this person right now, and what it did a moment ago. What goes on comes first.
pub async fn at_work(account: &Arc<Account>) -> sqlx::Result<Vec<Team>> {
    let mut all: Vec<Team> = Vec::new();
    for id in account.books.lately_at_work(LATELY, MOST_AT_WORK).await? {
        let Some(talk) = account.books.talk(id).await? else { continue };
        // What another conversation of these is about stands there already.
        let is_known = |team: &Team| team.members.iter().any(|member| member.is.conversation.id == talk.whole());
        if all.iter().any(is_known) {
            continue;
        }
        all.extend(of(account, &talk).await?);
    }
    all.sort_by_key(|team| !team.members.iter().any(|member| is_busy(&member.is.conversation)));
    Ok(all)
}

impl Books {
    /// A conversation and what it does at one moment.
    async fn glance(&self, id: Uuid) -> sqlx::Result<Option<(Talk, Vec<StoredCall>)>> {
        let mut tx = self.pool.begin_with("begin isolation level repeatable read read only").await?;
        let Some(talk) = books::talk(&mut *tx, id).await? else { return Ok(None) };
        let calls = if is_busy(&talk.shown) { books::calls(&mut *tx, id).await? } else { vec![] };
        Ok(Some((talk, calls)))
    }

    /// The conversations that got a message from one of these.
    async fn written_to_by(&self, ids: &[Uuid]) -> sqlx::Result<Vec<Uuid>> {
        let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
        let query = "select distinct conversation_id from entries
                     where kind = 'notice' and body->>'written_by' = any($1) and not replaced";
        sqlx::query_scalar(query).bind(ids).fetch_all(&self.pool).await
    }

    /// The conversations with work that goes on or ended a moment ago, the latest first.
    async fn lately_at_work(&self, lately: Duration, most: i64) -> sqlx::Result<Vec<Uuid>> {
        let query = "select conversation_id from runs
                     where state in ('working', 'waiting') or ended_at > now() - make_interval(secs => $1)
                     group by conversation_id
                     order by bool_or(state in ('working', 'waiting')) desc, max(started_at) desc limit $2";
        sqlx::query_scalar(query).bind(lately.as_secs_f64()).bind(most).fetch_all(&self.pool).await
    }
}

#[cfg(test)]
mod tests {
    use hub_ai::{Part, Reply, Stop, ToolCall, Usage};
    use hub_protocol::ai::{AiChoice, Content, Made};
    use serde_json::{Value, json};

    use super::*;
    use crate::books::Extras;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(1_798_372_800 + second).unwrap()
    }

    fn entry(number: u128, second: i64, body: Body) -> Entry {
        Entry { id: Uuid::from_u128(number), created_at: at(second), body }
    }

    /// An answer that took so many seconds.
    fn answer(took: u64, text: &str, calls: &[(&str, &str, Value)]) -> Body {
        let text = (!text.is_empty()).then(|| Part::Text { text: text.into() });
        let calls = calls.iter().map(|(id, name, input)| {
            Part::Call(ToolCall { id: (*id).into(), name: (*name).into(), input: input.clone() })
        });
        let parts = text.into_iter().chain(calls).collect();
        let made = Made {
            by: AiChoice::default(),
            dollars: 0.,
            read: 0,
            remembered: 0,
            written: 0,
            milliseconds: took * 1000,
            requests: None,
            costs: vec![],
            instead: None,
            work: None,
        };
        Body::Ai { reply: Reply { parts, stop: Stop::Done, usage: Usage::default(), original: None }, made: Some(made) }
    }

    fn result(call: &str, name: &str, failed: bool, waited: Option<u64>) -> Body {
        let mut extras = Extras::default();
        extras.record.waited = waited;
        Body::Result { call: call.into(), name: name.into(), output: "Done".into(), failed, extras }
    }

    fn short(spans: &[Span]) -> Vec<(SpanKind, i64, Option<i64>, usize)> {
        let second = |moment: Timestamp| moment.as_second() - at(0).as_second();
        spans.iter().map(|span| (span.what, second(span.from), span.until.map(second), span.steps.len())).collect()
    }

    #[test]
    fn a_conversation_tells_when_what_was_done() {
        use SpanKind::{Fails, Thinks, Waits, Works, Writes};
        let (me, lead) = (Uuid::from_u128(100), Uuid::from_u128(200));
        let task = show::helps("Compare the ferries");
        let task =
            Body::Notice { text: task, note: String::new(), effects: Default::default(), written_by: Some(lead) };
        let words = vec![Content::Text { text: "Only the fast ones".into() }];
        let search = json!({ "query": "ferries" });
        let page = json!({ "what": ["https://example.com/ferries"] });
        let all = [
            entry(1, 0, task),
            entry(2, 5, answer(4, "", &[("a", "search_web", search.clone()), ("b", "open", page)])),
            entry(3, 15, result("a", "search_web", false, None)),
            entry(4, 15, result("b", "open", true, None)),
            // The clock of the model says that it took longer than there was time.
            entry(5, 17, answer(60, "", &[("c", "change_data", json!({}))])),
            entry(6, 40, result("c", "change_data", false, Some(20_000))),
            entry(7, 41, Body::Person { content: words, note: String::new(), pressed: None }),
            entry(8, 45, answer(3, "There are two.", &[])),
        ];
        let mut whole = Story::default();
        whole.read(me, &all);
        let expected = [
            (Thinks, 1, Some(5), 0),
            (Fails, 5, Some(15), 2),
            (Thinks, 15, Some(17), 0),
            (Waits, 17, Some(37), 1),
            (Works, 37, Some(40), 1),
            (Writes, 42, Some(45), 0),
        ];
        assert_eq!(short(&whole.spans), expected);
        assert_eq!((whole.spans[1].steps[1].place.as_str(), whole.spans[1].entry), ("https:", Some(all[1].id)));
        let heard: Vec<_> = whole.heard.iter().map(|one| (one.from, one.to, one.text.as_str())).collect();
        assert_eq!(heard, [(Some(lead), me, "Compare the ferries"), (None, me, "Only the fast ones")]);
        assert_eq!(whole.said.as_deref(), Some("There are two."));

        // It goes on from where it was.
        let mut parts = Story::default();
        parts.read(me, &all[..2]);
        parts.read(me, &all[2..5]);
        parts.read(me, &all[5..]);
        assert_eq!((parts.spans, parts.heard), (whole.spans, whole.heard));
    }

    #[test]
    fn what_goes_on_is_open() {
        use SpanKind::{Thinks, Waits, Works, Writes};
        let mut story = Story::default();
        story.read(Uuid::from_u128(100), &[entry(1, 5, answer(4, "", &[("a", "ask_person", json!({}))]))]);
        let call = |state, waits_since: Option<Timestamp>| StoredCall {
            id: Uuid::nil(),
            conversation: Uuid::from_u128(100),
            call: ToolCall { id: "a".into(), name: "ask_person".into(), input: json!({}) },
            state,
            waits_for: waits_since.map(|_| WaitsFor::Question {
                question: "Which one?".into(),
                details: String::new(),
                choices: vec![],
            }),
            answer: None,
            output: String::new(),
            failed: false,
            extras: Extras::default(),
            began_at: None,
            waits_since,
            waited: 0,
            starts: 0,
        };
        let now = |is_writing, calls: &[StoredCall]| short(&story.now(is_writing, calls, at(0)));
        assert_eq!(now(false, &[]), [(Thinks, 5, None, 0)]);
        assert_eq!(now(true, &[]), [(Writes, 5, None, 0)]);
        assert_eq!(now(false, &[call(CallState::Started, None)]), [(Works, 5, None, 1)]);
        assert_eq!(now(false, &[call(CallState::Waiting, Some(at(5)))]), [(Waits, 5, None, 1)]);
        let later = [call(CallState::Done, None), call(CallState::Waiting, Some(at(9)))];
        assert_eq!(now(false, &later), [(Works, 5, Some(9), 2), (Waits, 9, None, 2)]);
    }
}
