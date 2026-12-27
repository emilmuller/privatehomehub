//! What comes of the things that the AI looks into without being asked, see [`crate::initiative`].
//!
//! It suggests one thing that takes one press to accept, or says what it did, with one press to undo it. A yes turns the
//! conversation into a normal one, and the AI does what it has prepared. What people did with earlier ideas is known the
//! next time, and whoever does not want them gets fewer.
//!
//! What it does for the household stands in the books of the AI that works for everyone, so everyone at home sees it and
//! can answer.

use std::sync::{Arc, Weak};

use hub_live::To;
use hub_notice::{Answer as Noticed, Asked, Lookout, Reaction};
use hub_protocol::{
    access::Saved,
    ai::{
        AiEvent, Answer, Autonomy, AutonomySettings, ChooseLevel, Conversation, ConversationKind, HouseholdAutonomy,
        Idea, IdeaOutcome, Ideas, NOT_NOW, Report, Suggestion, Undone,
    },
    notices::{Does, Notice, Press, Pressed, Thing, ThingKind, Weight},
};
use hub_words::shortened;
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde_json::{Value, json};
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{
    Agents, Inner, Shared,
    account::{Account, WorksFor},
    backs,
    books::{Body, Books, Entry, NewLetter, Origin, from_word, word},
    clock, initiative, saved, sentences, timer,
    tools::{self, ReportInput, SUGGEST, SuggestInput},
};

/// How long a suggestion stays when nothing says until when it makes sense.
const STAYS: SignedDuration = SignedDuration::from_hours(3 * 24);

/// How long what it did stands on the front page.
const IS_NEWS: SignedDuration = SignedDuration::from_hours(24);

const IS_AT_IT: &str = "The assistant is working on it";

/// So many of the latest suggestions have to be wanted before it offers to do such things without asking.
const EARNED: (usize, usize) = (5, 6);

/// What the notice about that is called, for somebody's own things and for what everyone shares.
const MORE_FOR_THEM: &str = "more";
const MORE_FOR_ALL: &str = "more-shared";

const THEY_WANT_IT: &str = "They want it.";

const GO_ON: &str = "\
They want it. You can do everything now that you can do in other conversations. Do exactly what you suggested, \
completely, then tell them with notify what there is now.";

const THEY_WROTE: &str = "\
They did not press the button but wrote something. You can do everything now that you can do in other conversations.";

/// The AI has prepared something and waits for a yes.
pub async fn suggested(account: &Account, talk: Uuid, input: &Value) -> anyhow::Result<()> {
    let suggestion: SuggestInput = serde_json::from_value(input.clone())?;
    let zone = clock::zone(&account.time_zone().await?);
    let now = Timestamp::now();
    let end_of_day =
        |day: jiff::civil::Date| day.at(23, 59, 0, 0).to_zoned_datetime(zone.clone()).ok().map(|end| end.timestamp());
    let until = suggestion.until.and_then(end_of_day).unwrap_or(now + STAYS);
    let until = until.clamp(now + SignedDuration::from_hours(3), now + SignedDuration::from_hours(30 * 24));
    let who = who(account, &suggestion.who);
    sqlx::query("update ideas set title = $2, text = $3, button = $4, until = $5, who = $6 where conversation_id = $1")
        .bind(talk)
        .bind(&suggestion.title)
        .bind(&suggestion.text)
        .bind(&suggestion.button)
        .bind(until.to_sqlx())
        .bind(&who)
        .execute(&account.books.pool)
        .await?;
    // For everyone, it is enough that it stands on the front page.
    let is_for_someone = matches!(account.works_for, WorksFor::Person { .. }) || !who.is_empty();
    shown(account, talk, &suggestion.title, is_for_someone).await
}

/// The AI has done something, or found out something that they have to know.
pub async fn reported(account: &Account, talk: Uuid, report: &ReportInput) -> anyhow::Result<()> {
    sqlx::query(
        "update ideas set title = $2, text = $3, who = $4, outcome = 'done', ended_at = now() where conversation_id = $1",
    )
    .bind(talk)
    .bind(&report.title)
    .bind(&report.text)
    .bind(who(account, &report.who))
    .execute(&account.books.pool)
    .await?;
    shown(account, talk, &report.title, report.soon).await
}

/// People see it now, and get a notification if it is `due`.
async fn shown(account: &Account, talk: Uuid, title: &str, due: bool) -> anyhow::Result<()> {
    let pool = &account.books.pool;
    sqlx::query("update conversations set title = $2 where id = $1").bind(talk).bind(title).execute(pool).await?;
    sqlx::query("update ideas set is_due = $2 where conversation_id = $1").bind(talk).bind(due).execute(pool).await?;
    if let Some(talk) = account.books.talk(talk).await? {
        account.show(talk.shown);
    }
    if initiative::is_day(Timestamp::now(), &clock::zone(&account.time_zone().await?)) {
        say_what_waited(account).await?;
    }
    changed(account);
    Ok(())
}

/// Tells people what they should hear of by themselves. At night it waits until the morning.
pub async fn say_what_waited(account: &Account) -> anyhow::Result<()> {
    let due: Vec<(Uuid, String, String)> = sqlx::query_as(
        "with due as (update ideas set is_due = false where is_due returning *)
         select conversation_id, title, text from due where outcome is null or outcome = 'done'",
    )
    .fetch_all(&account.books.pool)
    .await?;
    for (talk, title, text) in due {
        account.point_to(talk, &title, &shortened(&text, 240), false).await?;
    }
    Ok(())
}

/// The people at home with these names. Empty for everyone.
fn who(account: &Account, names: &[String]) -> Vec<Uuid> {
    let people = account.hub.post.chats().map(|chats| chats.neighbours()).unwrap_or_default();
    let is_meant = |name: &str| names.iter().any(|by| tools::is_person(name, by));
    match account.works_for {
        WorksFor::Home => people.iter().filter(|one| is_meant(&one.name)).map(|one| one.person).collect(),
        _ => Vec::new(),
    }
}

/// Somebody has answered a suggestion, or written something else instead. Whatever they want arrives as a letter, because
/// the AI gets other tools for it.
pub async fn answered(account: &Account, talk: Uuid, answer: Option<&Answer>) -> anyhow::Result<&'static str> {
    let (button, before): (String, Option<String>) =
        sqlx::query_as("select button, outcome from ideas where conversation_id = $1")
            .bind(talk)
            .fetch_one(&account.books.pool)
            .await?;
    let said = match answer {
        Some(Answer::Text { text } | Answer::Deny { text }) => Some(text.trim()),
        Some(_) => Some(""),
        None => None,
    };
    if said.is_some_and(|said| said.is_empty() || said == NOT_NOW) {
        let before = before.as_deref().and_then(from_word);
        end(account, talk, before.unwrap_or(IdeaOutcome::NotWanted)).await?;
        return Ok("They do not want it.");
    }
    end(account, talk, IdeaOutcome::Wanted).await?;
    go_on(account, talk).await?;
    let Some(said) = said else { return Ok(THEY_WROTE) };
    let wants_it = said == button;
    if wants_it {
        // They have read what it is about to do.
        account.allow(tools::WRITE_HOME, Some(talk)).await?;
    }
    // It goes on with what they said, like after any other message, and with all its tools.
    let letter = NewLetter { notice: false, ..NewLetter::notice(Origin::Person, said.to_owned(), true) };
    Books::post(&mut *account.books.pool.acquire().await?, talk, &letter).await?;
    Ok(if wants_it { THEY_WANT_IT } else { THEY_WROTE })
}

/// From now on it is like any other work that somebody asked for.
async fn go_on(account: &Account, talk: Uuid) -> sqlx::Result<()> {
    let done = sqlx::query("update conversations set kind = 'task' where id = $1 and kind = 'idea'");
    let done = done.bind(talk).execute(&account.books.pool).await?;
    if done.rows_affected() > 0
        && let Some(talk) = account.books.talk(talk).await?
    {
        account.show(talk.shown);
    }
    Ok(())
}

/// Somebody writes into the conversation of an idea, so from now on it is theirs.
pub async fn taken_over(account: &Account, talk: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "update ideas set outcome = 'wanted', ended_at = now()
         where conversation_id = $1 and outcome is null and title = ''",
    )
    .bind(talk)
    .execute(&account.books.pool)
    .await?;
    go_on(account, talk).await
}

/// What it noticed at the beginning.
pub async fn lead(account: &Account, talk: Uuid) -> sqlx::Result<Option<String>> {
    let lead = "select lead from ideas where conversation_id = $1";
    sqlx::query_scalar(lead).bind(talk).fetch_optional(&account.books.pool).await
}

/// Whether this is what came back when somebody pressed the button.
pub fn is_wanted(output: &str) -> bool {
    output == THEY_WANT_IT
}

/// Whether somebody has pressed the button of something that takes no more thought, and it is not done yet. Then whoever made
/// the plan also carries it out, and not a model that costs ten times as much.
pub async fn is_simple_to_carry_out(account: &Account, talk: &Conversation) -> sqlx::Result<bool> {
    if talk.kind != ConversationKind::Task || talk.task.is_some() {
        return Ok(false);
    }
    sqlx::query_scalar(
        "select exists (
             select from ideas i join calls c using (conversation_id)
             where i.conversation_id = $1 and i.outcome = 'wanted' and i.result is null
                 and c.name = $2 and c.output = $3 and c.input ->> 'is_simple' = 'true'
         )",
    )
    .bind(talk.id)
    .bind(SUGGEST)
    .bind(THEY_WANT_IT)
    .fetch_one(&account.books.pool)
    .await
}

/// What the AI has to know when somebody wants what it suggested.
pub fn plan(path: &[Entry], input: &Value) -> String {
    let lead = path.iter().find_map(|entry| match &entry.body {
        Body::Notice { text, .. } => Some(text.as_str()),
        _ => None,
    });
    let part = |name: &str| input[name].as_str().unwrap_or_default();
    format!(
        "You looked into something by yourself: {}\n\nThen you suggested this to them:\n{}\n{}\n[{}]\n\nYour plan for \
         when they say yes:\n{}\n\n{GO_ON}",
        lead.unwrap_or_default(),
        part("title"),
        part("text"),
        part("button"),
        part("plan")
    )
}

/// The AI has stopped working on it. Unless it waits for something there, that was all. Without a word about it, there was
/// nothing worth telling, apart from what it changed.
pub async fn finished(account: &Account, talk: Uuid, last_words: &str) -> anyhow::Result<()> {
    let has_done_something: Option<bool> = sqlx::query_scalar(
        "select did <> '{}' from ideas
         where conversation_id = $1 and outcome is null and title = ''
             and not exists (select from schedules s where s.conversation_id = $1 and s.enabled)",
    )
    .bind(talk)
    .fetch_optional(&account.books.pool)
    .await?;
    match has_done_something {
        Some(true) => {
            let title: String =
                sqlx::query_scalar("select did[cardinality(did)] from ideas where conversation_id = $1")
                    .bind(talk)
                    .fetch_one(&account.books.pool)
                    .await?;
            let text = shortened(last_words, 300);
            reported(account, talk, &ReportInput { title, text, who: Vec::new(), soon: false }).await?;
        }
        Some(false) => end(account, talk, IdeaOutcome::Nothing).await?,
        None => account.emit(AiEvent::IdeasChanged),
    }
    Ok(())
}

/// The AI has done what they said yes to, and this is what it says about it. Where the suggestion stood, people see that
/// it is done.
pub async fn came_of(account: &Account, talk: Uuid, last_words: &str) -> sqlx::Result<()> {
    let done = sqlx::query(
        "update ideas set result = $2, ended_at = now()
         where conversation_id = $1 and outcome = 'wanted' and result is null",
    )
    .bind(talk)
    .bind(shortened(last_words, 300))
    .execute(&account.books.pool)
    .await?;
    if done.rows_affected() > 0 {
        changed(account);
    }
    Ok(())
}

async fn end(account: &Account, talk: Uuid, outcome: IdeaOutcome) -> sqlx::Result<()> {
    sqlx::query("update ideas set outcome = $2, ended_at = now() where conversation_id = $1")
        .bind(talk)
        .bind(word(outcome))
        .execute(&account.books.pool)
        .await?;
    changed(account);
    Ok(())
}

/// Lets the apps know of whoever can see the ideas of this account.
pub fn changed(account: &Account) {
    account.emit(AiEvent::IdeasChanged);
    match account.works_for {
        WorksFor::Person { user, .. } => account.hub.notices.changed(To::User(user)),
        WorksFor::Home => {
            account.hub.post.emit_to_everyone(&AiEvent::IdeasChanged);
            account.hub.notices.changed(To::Everyone);
        }
        WorksFor::Chat(_) | WorksFor::Group(_) => {}
    }
}

/// Takes away what nobody has answered in time, and what was waved off a while ago.
pub async fn forget_old_ones(account: &Arc<Account>) -> anyhow::Result<()> {
    let old: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "update ideas i set outcome = coalesce(i.outcome, 'no_answer'), ended_at = coalesce(i.ended_at, now())
         from calls c
         where c.conversation_id = i.conversation_id and c.name = $1 and c.state = 'waiting' and c.answer is null
             and (i.until < now() or i.ended_at < now() - interval '1 day')
         returning i.conversation_id, c.id",
    )
    .bind(SUGGEST)
    .fetch_all(&account.books.pool)
    .await?;
    for (talk, call) in old {
        account.books.answer_call(call, &serde_json::to_value(Answer::Deny { text: String::new() })?).await?;
        account.nudge(talk);
    }
    Ok(())
}

/// What these were about is over or gone, so nobody has to answer them any more. What it still waited for doesn't matter
/// either, such as the answer of somebody whom it has asked and who has written a comment instead.
pub async fn are_over(account: &Arc<Account>, about: &Thing) -> anyhow::Result<()> {
    let waiting: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "select s.id, i.conversation_id from ideas i join schedules s using (conversation_id)
         where i.about = $1 and i.outcome is null and i.title = '' and s.enabled and s.source is null",
    )
    .bind(Json(about))
    .fetch_all(&account.books.pool)
    .await?;
    for (schedule, talk) in waiting {
        timer::unplan(account, schedule).await?;
        finished(account, talk, "").await?;
    }
    let done = sqlx::query("update ideas set until = now() where about = $1 and outcome is null and title <> ''")
        .bind(Json(about))
        .execute(&account.books.pool)
        .await?;
    if done.rows_affected() > 0 {
        forget_old_ones(account).await?;
        changed(account);
    }
    Ok(())
}

/// Undoes what the AI did in one of its ideas. None if there is no such idea.
pub async fn undo(account: &Arc<Account>, id: Uuid) -> anyhow::Result<Option<Undone>> {
    let talk: Option<Uuid> = sqlx::query_scalar(
        "update ideas set outcome = 'undone', ended_at = now(), is_due = false
         where id = $1 and (outcome = 'done' or outcome = 'wanted' and result is not null)
         returning conversation_id",
    )
    .bind(id)
    .fetch_optional(&account.books.pool)
    .await?;
    let Some(talk) = talk else { return Ok(None) };
    let undone = backs::undo_and_say(account, talk).await?;
    changed(account);
    Ok(Some(undone))
}

/// One line for each of the latest ones, for the AI when it looks for the next.
pub async fn what_became_of_them(account: &Account) -> anyhow::Result<String> {
    type Row = (SqlTimestamp, String, String, Option<String>);
    let latest = async |books: &Books| -> sqlx::Result<Vec<Row>> {
        sqlx::query_as("select created_at, lead, title, outcome from ideas order by created_at desc limit 25")
            .fetch_all(&books.pool)
            .await
    };
    let zone = clock::zone(&account.time_zone().await?);
    let line = |(at, lead, title, outcome): &Row, whose: &str| {
        let what = if title.is_empty() { shortened(lead, 160) } else { title.clone() };
        let outcome = match outcome.as_deref().and_then(from_word) {
            None if title.is_empty() => "is being looked into",
            None => "suggested, and they have not answered yet",
            Some(IdeaOutcome::Nothing) => "looked into, and was not worth telling them",
            Some(IdeaOutcome::Wanted) => "they wanted it, and it is done",
            Some(IdeaOutcome::NotWanted) => "they did not want it",
            Some(IdeaOutcome::NoAnswer) => "they did not answer",
            Some(IdeaOutcome::Done) => "done without asking",
            Some(IdeaOutcome::Undone) => "done, and they undid it, so do not do such things again",
        };
        format!("- {}: {what} – {outcome}{whose}\n", zone.to_datetime(at.to_jiff()).date())
    };
    let mut lines: String = latest(&account.books).await?.iter().map(|row| line(row, "")).collect();
    if matches!(account.works_for, WorksFor::Person { .. })
        && let Some(keeper) = account.hub.post.keeper().await
    {
        lines.extend(latest(&keeper.books).await?.iter().map(|row| line(row, " (for the whole household)")));
    }
    Ok(lines)
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    conversation_id: Uuid,
    lead: String,
    title: String,
    text: String,
    button: String,
    outcome: Option<String>,
    who: Vec<Uuid>,
    did: Vec<String>,
    created_at: SqlTimestamp,
    ended_at: Option<SqlTimestamp>,
    call: Option<Uuid>,
    can_undo: bool,
    about: Option<Json<Thing>>,
    result: Option<String>,
}

impl Row {
    fn outcome(&self) -> Option<IdeaOutcome> {
        self.outcome.as_deref().and_then(from_word)
    }

    fn shown(self, is_shared: bool, saved: Vec<Saved>) -> Idea {
        let outcome = self.outcome();
        let is_report = matches!(outcome, Some(IdeaOutcome::Done | IdeaOutcome::Undone));
        let is_suggestion = !is_report && !self.title.is_empty();
        Idea {
            id: self.id,
            conversation: self.conversation_id,
            is_shared,
            lead: self.lead,
            suggestion: is_suggestion.then(|| Suggestion {
                title: self.title.clone(),
                text: self.text.clone(),
                button: self.button,
                call: self.call,
            }),
            report: is_report.then_some(Report {
                title: self.title,
                text: self.text,
                did: self.did,
                can_undo: self.can_undo && outcome == Some(IdeaOutcome::Done),
            }),
            saved,
            outcome,
            about: self.about.map(|about| about.0),
            at: self.created_at.to_jiff(),
        }
    }
}

async fn list(books: &Books) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(
        "select i.*, exists (select from backs b where b.conversation_id = i.conversation_id and b.undone_at is null) as can_undo,
             (select c.id from calls c where c.conversation_id = i.conversation_id and c.name = $1
                  and c.state = 'waiting' and c.answer is null limit 1) as call
         from ideas i order by i.created_at desc limit 50",
    )
    .bind(SUGGEST)
    .fetch_all(&books.pool)
    .await
}

async fn with_saved(books: &Books, rows: Vec<Row>, is_shared: bool) -> sqlx::Result<Vec<Idea>> {
    let talks: Vec<_> = rows.iter().map(|row| row.conversation_id).collect();
    let mut saved = saved::in_all(books, &talks).await?;
    let mut show = |row: Row| {
        let saved = saved.remove(&row.conversation_id).unwrap_or_default();
        row.shown(is_shared, saved)
    };
    Ok(rows.into_iter().map(&mut show).collect())
}

/// Whether people wanted nearly everything that it suggested lately.
fn has_earned_more(account: &Account, latest: &[Row]) -> bool {
    let (wanted, of) = EARNED;
    let answered = latest.iter().filter(|row| !row.title.is_empty()).filter_map(Row::outcome);
    let is_welcome = |outcome: IdeaOutcome| outcome == IdeaOutcome::Wanted;
    // The owner's limit is for what people have for themselves.
    let is_allowed =
        matches!(account.works_for, WorksFor::Home) || account.hub.settings.household().most >= Autonomy::HelpsOut;
    is_allowed
        && account.chosen_autonomy().level == Autonomy::Suggests
        && answered.take(of).filter(|one| is_welcome(*one)).count() >= wanted
}

/// What this person sees: what is about their own things, and what is about the household.
pub async fn ideas(account: &Account) -> anyhow::Result<Ideas> {
    let own = list(&account.books).await?;
    let has_earned_more = has_earned_more(account, &own);
    let mut household_has_earned_more = false;
    let mut is_looking = account.looking_around.try_lock().is_err();
    let mut ideas = with_saved(&account.books, own, false).await?;
    if let Some(keeper) = account.hub.post.keeper().await {
        let shared = list(&keeper.books).await?;
        household_has_earned_more = self::has_earned_more(&keeper, &shared);
        is_looking |= keeper.looking_around.try_lock().is_err();
        ideas.extend(with_saved(&keeper.books, shared, true).await?);
        ideas.sort_by_key(|idea| std::cmp::Reverse(idea.at));
    }
    Ok(Ideas {
        autonomy: account.chosen_autonomy(),
        household: account.hub.settings.household(),
        is_looking,
        has_earned_more,
        household_has_earned_more,
        ideas,
    })
}

/// Looks for something for this person, and for the household before that, so that both do not find the same.
pub async fn look_around(account: &Arc<Account>) -> anyhow::Result<bool> {
    let mut found = false;
    if let Some(keeper) = account.hub.post.keeper().await
        && keeper.autonomy() > Autonomy::OnlyWhenAsked
    {
        found = initiative::look_around(&keeper).await?;
    }
    Ok(initiative::look_around(account).await? || found)
}

pub async fn choose(account: &Account, settings: &AutonomySettings) -> sqlx::Result<()> {
    account.choose_autonomy(settings).await
}

/// The same for one area or mailbox.
pub async fn choose_level(account: &Account, ChooseLevel { topic, level }: ChooseLevel) -> sqlx::Result<()> {
    let mut settings = account.chosen_autonomy();
    settings.choose(topic, level);
    account.choose_autonomy(&settings).await
}

/// The owner decides for everyone.
pub fn choose_for_the_household(hub: &Shared, household: HouseholdAutonomy) -> Result<(), String> {
    hub.settings.set_household(household)?;
    hub.post.emit_to_everyone(&AiEvent::IdeasChanged);
    // The most that people can choose may be another one now.
    hub.post.people().iter().for_each(|account| account.levels_changed());
    Ok(())
}

/// The account in whose books an idea stands that this person can see.
pub async fn whose(account: &Arc<Account>, id: Uuid) -> sqlx::Result<Option<Arc<Account>>> {
    let has_it = async |books: &Books| -> sqlx::Result<bool> {
        sqlx::query_scalar("select exists (select from ideas where id = $1)").bind(id).fetch_one(&books.pool).await
    };
    if has_it(&account.books).await? {
        return Ok(Some(account.clone()));
    }
    match account.hub.post.keeper().await {
        Some(keeper) if has_it(&keeper.books).await? => Ok(Some(keeper)),
        _ => Ok(None),
    }
}

/// Answers a suggestion. False if it does not wait for an answer any more.
pub async fn answer(account: &Arc<Account>, id: Uuid, answer: &Answer) -> anyhow::Result<bool> {
    let call: Option<Uuid> = sqlx::query_scalar(
        "select c.id from calls c join ideas i on i.conversation_id = c.conversation_id
         where i.id = $1 and c.name = $2 and c.state = 'waiting' and c.answer is null",
    )
    .bind(id)
    .bind(SUGGEST)
    .fetch_optional(&account.books.pool)
    .await?;
    let Some(call) = call else { return Ok(false) };
    let Some(talk) = account.books.answer_call(call, &serde_json::to_value(answer)?).await? else { return Ok(false) };
    account.nudge(talk);
    Ok(true)
}

/// Shows people what the AI suggests and did, next to everything else that the hub noticed.
struct Latest(Weak<Inner>);

pub(crate) fn add_to(agents: &Agents) {
    agents.notices().add(Latest(Arc::downgrade(&agents.0)));
}

/// None for somebody who has never used the AI.
pub(crate) async fn account_of(agents: &Weak<Inner>, asked: &Asked) -> Result<Option<Arc<Account>>, String> {
    let Some(inner) = agents.upgrade() else { return Ok(None) };
    let account = async {
        if !inner.books.is_there(asked.user).await? {
            return Ok(None);
        }
        Agents(inner).account(asked.user, asked.person).await.map(Some)
    };
    account.await.map_err(|error: anyhow::Error| error.to_string())
}

impl Latest {
    async fn keeper(&self) -> Option<Arc<Account>> {
        self.0.upgrade()?.shared.post.keeper().await
    }

    /// The account in whose books this idea stands.
    async fn whose(&self, asked: &Asked, id: Uuid) -> Result<Option<Arc<Account>>, String> {
        match account_of(&self.0, asked).await? {
            Some(account) => whose(&account, id).await.map_err(|error| error.to_string()),
            None => Ok(self.keeper().await),
        }
    }

    /// Whether they decide for everyone at home.
    async fn is_in_charge(&self, asked: &Asked) -> Result<bool, String> {
        let Some(inner) = self.0.upgrade() else { return Ok(false) };
        let everybody = (inner.shared.people)().await.map_err(|error| error.to_string())?;
        let role = everybody.iter().find(|one| one.person.id == asked.person).and_then(|one| one.account.as_ref());
        Ok(role.is_some_and(|account| account.role.is_in_charge()))
    }

    /// Chooses how much it does without being asked, as the settings do. Returns what it was.
    async fn set_level(&self, asked: &Asked, is_shared: bool, level: Autonomy) -> Result<Autonomy, String> {
        let account = account_of(&self.0, asked).await?.ok_or("This is no longer available")?;
        if !is_shared {
            let settings = account.chosen_autonomy();
            let chosen = AutonomySettings { level, ..settings.clone() };
            choose(&account, &chosen).await.map_err(|error| error.to_string())?;
            return Ok(settings.level);
        }
        if !self.is_in_charge(asked).await? {
            return Err("Only an administrator can change this".into());
        }
        let mut household = account.hub.settings.household();
        let before = std::mem::replace(&mut household.shared.level, level);
        choose_for_the_household(&account.hub, household)?;
        Ok(before)
    }
}

/// The first sentence, and the rest. If the first one is too long for a title, the text has all of it again.
fn headline(words: &str) -> (String, String) {
    const LONGEST: usize = 100;
    let words = words.trim();
    let (first, rest) = words.split_at(sentences::end_of_first(words));
    let title = shortened(first.trim().trim_end_matches('.'), LONGEST);
    let rest = if first.trim().chars().count() > LONGEST { words } else { rest };
    (title, rest.trim().to_owned())
}

/// Offers to do such things without asking.
fn offer(is_shared: bool) -> Notice {
    let whose = if is_shared { "Shared" } else { "Personal" };
    let text = format!("You accepted most of the latest suggestions. “Allow” sets “{whose}” under Autonomy to ");
    Notice {
        id: if is_shared { MORE_FOR_ALL } else { MORE_FOR_THEM }.into(),
        kind: "autonomy".into(),
        icon: "✨".into(),
        title: "Make changes like these without asking?".into(),
        text: format!("{text}“{}”.", Autonomy::HelpsOut.name()),
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: false,
        about: None,
        opens: None,
        presses: vec![Press { label: "Allow".into(), does: Does::Touch(json!({ "level": Autonomy::HelpsOut })) }],
    }
}

fn notice(row: Row, is_shared: bool, now: Timestamp) -> Option<Notice> {
    let is_new = row.ended_at.is_some_and(|ended| now.duration_since(ended.to_jiff()) < IS_NEWS);
    let (result, can_go_back) = (row.result.clone(), row.can_undo);
    let undo = |id: Uuid| Press { label: "Undo".into(), does: Does::Touch(json!({ "undo": id })) };
    let Idea { id, conversation, suggestion, report, outcome, about, .. } = row.shown(is_shared, Vec::new());
    let (kind, title, text, press) = match (suggestion, report) {
        (Some(Suggestion { title, text, button, call: Some(_) }), _) => {
            ("suggestion", title, text, Some(Press { label: button, does: Does::Touch(json!({ "yes": id })) }))
        }
        (_, Some(Report { title, text, can_undo, .. })) if is_new && outcome == Some(IdeaOutcome::Done) => {
            ("report", title, text, can_undo.then(|| undo(id)))
        }
        // They said yes. Where they see what it is about, they also see what becomes of it. Everyone else gets a
        // notification.
        (Some(Suggestion { button, .. }), _) if is_new && about.is_some() && outcome == Some(IdeaOutcome::Wanted) => {
            match result.as_deref().map(str::trim) {
                None => ("suggestion", button, IS_AT_IT.into(), None),
                Some("") => return None,
                Some(words) => {
                    let (title, text) = headline(words);
                    ("report", title, text, can_go_back.then(|| undo(id)))
                }
            }
        }
        _ => return None,
    };
    Some(Notice {
        id: id.to_string(),
        kind: kind.into(),
        icon: if kind == "report" { "✅" } else { "✨" }.into(),
        title,
        text,
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: !is_shared,
        about,
        // The one about the household belongs to nobody in particular.
        opens: (!is_shared).then(|| Thing::new(ThingKind::Chat, conversation)),
        presses: press.into_iter().collect(),
    })
}

impl Lookout for Latest {
    fn id(&self) -> &'static str {
        "assistant"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Noticed<'a, Vec<Notice>> {
        Box::pin(async {
            let (mut rows, mut offers) = (Vec::new(), Vec::new());
            if let Some(account) = account_of(&self.0, asked).await? {
                let own = list(&account.books).await.map_err(|error| error.to_string())?;
                if has_earned_more(&account, &own) {
                    offers.push(offer(false));
                }
                rows.extend(own.into_iter().map(|row| (row, false)));
            }
            if let Some(keeper) = self.keeper().await {
                let shared = list(&keeper.books).await.map_err(|error| error.to_string())?;
                if has_earned_more(&keeper, &shared) && self.is_in_charge(asked).await? {
                    offers.push(offer(true));
                }
                let is_for_them = |row: &Row| row.who.is_empty() || row.who.contains(&asked.person);
                rows.extend(shared.into_iter().filter(is_for_them).map(|row| (row, true)));
            }
            let all = rows.into_iter().filter_map(|(row, is_shared)| notice(row, is_shared, asked.now));
            Ok(all.chain(offers).collect())
        })
    }

    fn press<'a>(&'a self, asked: &'a Asked, notice: &'a Notice, with: &'a Value) -> Noticed<'a, Pressed> {
        Box::pin(async move {
            let gone = || "This is no longer available".to_owned();
            if [MORE_FOR_THEM, MORE_FOR_ALL].contains(&notice.id.as_str()) {
                let before = self.set_level(asked, notice.id == MORE_FOR_ALL, Autonomy::HelpsOut).await?;
                let said = format!("Autonomy is now “{}”", Autonomy::HelpsOut.name());
                let back = json!({ "of": notice.id, "level": before });
                return Ok(Pressed { said: Some(said), back: Some(back) });
            }
            let id: Uuid = notice.id.parse().map_err(|_| gone())?;
            let account = self.whose(asked, id).await?.ok_or_else(gone)?;
            if with["undo"].is_string() {
                let undone = undo(&account, id).await.map_err(|error| error.to_string())?.ok_or_else(gone)?;
                return Ok(Pressed { said: Some(undone.in_words()), back: None });
            }
            let button = notice.presses.first().map(|press| press.label.clone()).unwrap_or_default();
            let is_open = answer(&account, id, &Answer::Text { text: button }).await;
            if !is_open.map_err(|error| error.to_string())? {
                return Err(gone());
            }
            Ok(Pressed { said: Some("I'll do it".into()), back: None })
        })
    }

    fn take_back<'a>(&'a self, asked: &'a Asked, with: &'a Value) -> Noticed<'a, ()> {
        Box::pin(async move {
            let Ok(level) = serde_json::from_value(with["level"].clone()) else {
                return Err("This can't be undone".to_owned());
            };
            self.set_level(asked, with["of"] == MORE_FOR_ALL, level).await.map(|_| ())
        })
    }

    fn reacted<'a>(&'a self, asked: &'a Asked, notice: &'a Notice, reaction: Reaction) -> Noticed<'a, ()> {
        Box::pin(async move {
            if [MORE_FOR_THEM, MORE_FOR_ALL].contains(&notice.id.as_str()) {
                return Ok(());
            }
            // The question stays open for a day, in case they change their mind.
            let outcome = match reaction {
                Reaction::WavedOff => Some(word(IdeaOutcome::NotWanted)),
                Reaction::BroughtBack => None,
                Reaction::Pressed => return Ok(()),
            };
            let id: Uuid = notice.id.parse().map_err(|_| "There is no such suggestion".to_owned())?;
            let Some(account) = self.whose(asked, id).await? else { return Ok(()) };
            // When one of them does not want what is for everyone, others still may.
            if matches!(account.works_for, WorksFor::Home) {
                return Ok(());
            }
            let done = sqlx::query(
                "update ideas set outcome = $2, ended_at = case when $2 is null then null else now() end
                 where id = $1 and coalesce(outcome, 'not_wanted') = 'not_wanted'",
            );
            let done = done.bind(id).bind(outcome).execute(&account.books.pool).await;
            done.map_err(|error| error.to_string())?;
            account.emit(AiEvent::IdeasChanged);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_sentence_says_what_came_of_it() {
        let parts = |words| {
            let (title, text) = headline(words);
            format!("{title}|{text}")
        };
        assert_eq!(parts("Oat milk is on the shopping list."), "Oat milk is on the shopping list|");
        assert_eq!(parts("It's on the list. Anna is at the store."), "It's on the list|Anna is at the store.");
        assert_eq!(
            parts("Done\n\nThere were two lists. I took the first."),
            "Done|There were two lists. I took the first."
        );
        assert_eq!(
            parts("Leo sees Dr. Holm on Monday. The form is in the red folder."),
            "Leo sees Dr. Holm on Monday|The form is in the red folder."
        );
        assert_eq!(parts("Timen er 11. januar kl. 14. Husk skjemaet."), "Timen er 11. januar kl. 14|Husk skjemaet.");
        let long = format!(
            "The visit is in the calendar, with a note that {}. Undo it here.",
            "someone has to be at home ".repeat(4).trim()
        );
        let (title, text) = headline(&long);
        assert!(title.ends_with('…') && text == long, "nothing of it is lost: {title}|{text}");
    }
}
