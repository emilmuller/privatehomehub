//! The loop: the model answers, its tools run, their results go back to it, until it has nothing left to do.
//!
//! Every step looks at the books to find out what comes next and writes down what it did. Nothing that matters is only
//! in memory, so after a restart the loop simply starts again and continues.

use std::{
    collections::HashSet,
    panic::AssertUnwindSafe,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::FutureExt;
use hub_ai::{Error, Message, Model, Part, Piece, Reply, Request, Stop, Usage};
use hub_connectors::{Said, Then};
use hub_home::{Applied, Entry as Happened, HomeError};
use hub_protocol::ai::{
    Absence, AiEvent, AiUse, Answer, Computer, Conversation, ConversationKind, ConversationState, Instead,
    LIMIT_REACHED, Made, RunsOn, STOPPED, WaitsFor,
    computers::{ComputerCall, ComputerEvent, ComputerResult, THE_HUB},
    record::Record,
    signed_out_of,
};
use hub_protocol::connectors::Form;
use hub_words::shortened;
use jiff::{SignedDuration, Timestamp};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    answer::Composer,
    backs::Back,
    begun,
    books::{
        self, Body, Books, CallState, Entry, Extras, Letter, NewLetter, Origin, Run, RunState, StoredCall, Talk,
        text_of,
    },
    children::{self, key_of_call},
    claims,
    context::{self, Notes, Scene, Seen},
    danger,
    finds::CONVERSATIONS,
    halfway, handling, hidden, ideas, initiative, journal,
    previews::consequences,
    recorder::Recorder,
    replaced, saved,
    secrecy::Secrecy,
    show::{self, Ending},
    spending,
    standins::{self, Candidate, Turn},
    stuck::{self, Look},
    tasks, tidy,
    tools::{
        self, AnswerFor, AskWhoSees, BrowserTakeOver, Done, Failure, VisitSite, Work,
        consent::SAID_NO,
        other_folder::{self, other_folder},
        served::is_served,
    },
    workspace,
};

/// Longer than any sensible task. A person can let it go on.
const MOST_STEPS: i32 = 300;

/// The same call with the same result this many times means that the model is stuck.
const MOST_REPEATS: usize = 3;
/// After so many failures in a row, a provider has not been there for four minutes.
const A_FEW_MINUTES: i32 = 7;
/// How often a call is started that never comes to an end, because the hub stops.
const MOST_STARTS: i16 = 3;
/// What it is told then. If that does not help either, the work ends, because every further step costs money.
const STUCK: &str = "You have made exactly this call several times already with the same result. Do something else.";
/// What people read then.
const REPEATS_ITSELF: &str = "I got stuck repeating the same step, so I stopped";

const LONGEST_RESULT: usize = 30_000;
/// And of what a helper has found out, which is the only thing that is left of its work.
const LONGEST_REPORT: usize = 60_000;

/// What the AI hears when somebody stops a single helper.
const HELPER_STOPPED: &str = "Someone stopped it before it was done. What it did until then stays. Go on with what you have, \
and only give this to a helper again when they ask for it.";
/// How much is kept of what somebody said yes to.
const LONGEST_ALLOWED: usize = 1_500;

const CALL_CUT_OFF: &str = "Your answer became too long while you were writing this call, so it did not run. Do it in \
                            smaller steps.";
/// For a child, whose message the provider has declined. It is the same after every such message, so it gives nothing away.
const WITHOUT_AN_ANSWER: &str = "If you're in danger or someone hurts you, talk to an adult you trust, or call the \
                                 emergency services.";
pub const CUT_OFF: &str = "Your last answer was cut off because it was too long. Go on exactly where it stopped.";
pub const SAID_NOTHING: &str =
    "Your last answer was empty. Finish what you were doing, then tell the person the result.";

type Result<T> = anyhow::Result<T>;

enum Next {
    /// Look at the books again.
    Again,
    /// There is nothing to do until something new is written into them.
    Rest,
}

/// Works on a conversation until there is nothing left to do.
pub async fn work(account: &Arc<Account>, id: Uuid, news: &mut watch::Receiver<()>) {
    /// How often it looks for a database that has gone away, which is a few minutes in all.
    const MOST_LOOKS: u32 = 10;
    let anew = || Thread { account: account.clone(), path: None, told: None, replaced: None, shift: Shift::default() };
    let mut thread = anew();
    let mut looks = 0;
    loop {
        if account.hub.is_stopping() {
            return;
        }
        news.mark_unchanged();
        let error = match AssertUnwindSafe(thread.step(id, news)).catch_unwind().await {
            Ok(Ok(Next::Again)) => {
                looks = 0;
                continue;
            }
            Ok(Ok(Next::Rest)) => return,
            Ok(Err(error)) => error,
            Err(_) => anyhow::anyhow!("a step crashed, see above"),
        };
        if account.hub.is_stopping() {
            return;
        }
        // It may have written down more than it knows.
        thread = anew();
        if is_without_database(&error) && looks < MOST_LOOKS {
            tracing::warn!("The AI's work waits for the database: {error:#}");
            tokio::time::sleep(Duration::from_secs(1 << looks.min(6))).await;
            looks += 1;
            continue;
        }
        tracing::error!("The AI's work was interrupted by a problem: {error:#}");
        if let Err(error) = thread.give_up(id, "Something went wrong on the hub").await {
            tracing::error!("That could not be written down either: {error:#}");
        }
        return;
    }
}

/// Whether the database has gone away in the middle of something. It comes back by itself, and knows everything that was
/// written down until then.
fn is_without_database(error: &anyhow::Error) -> bool {
    let of_the_home = error.chain().filter_map(|cause| match cause.downcast_ref()? {
        HomeError::Database(error) => Some(error),
        _ => None,
    });
    let mut all = error.chain().filter_map(|cause| cause.downcast_ref()).chain(of_the_home);
    all.any(|error| match error {
        sqlx::Error::Io(_) | sqlx::Error::PoolTimedOut => true,
        // It stops, begins or has no room for more.
        sqlx::Error::Database(error) => {
            error.code().is_some_and(|code| ["08", "53", "57P"].iter().any(|class| code.starts_with(class)))
        }
        _ => false,
    })
}

struct Thread {
    account: Arc<Account>,
    /// The conversation as it is in the books. Only this task adds to it.
    path: Option<Vec<Entry>>,
    /// Who may know the conversation and which tools were open when the AI last heard what it should have in mind.
    told: Option<(Secrecy, HashSet<String>)>,
    /// What the next entries replace, with everything after it.
    replaced: Option<Uuid>,
    shift: Shift,
}

/// Who works on a run.
#[derive(Default)]
struct Shift {
    run: Option<Uuid>,
    /// Whoever steps in goes on until the run is over, because the next one would have to read everything again.
    standin: Option<(String, Instead)>,
    /// Those who cannot do something with this conversation, such as a model that knows no pictures.
    failed: HashSet<String>,
    /// Those who only hear that there is a picture, because nobody could be asked who can look at it.
    blind: HashSet<String>,
    /// Those whose service refused the conversation, so that they get it in words.
    in_words: HashSet<String>,
    /// Whether the AI writes something in this run that goes on without it, see [`AiUse::Building`].
    builds: bool,
    /// See [`Thread::deed`].
    deed: Option<Uuid>,
    /// After how many steps somebody last looked whether the work gets further, see [`stuck`].
    looked_at: Option<usize>,
}

impl Thread {
    async fn step(&mut self, id: Uuid, news: &mut watch::Receiver<()>) -> Result<Next> {
        let books = self.account.books.clone();
        let Some(talk) = books.talk(id).await? else { return Ok(Next::Rest) };
        let letters = books.letters(id).await?;
        let run = match books.run(id).await? {
            Some(run) => run,
            None => {
                let Some(first) = letters.iter().find(|letter| !letter.quiet) else { return Ok(Next::Rest) };
                books.start_run(id, first.origin()).await?
            }
        };
        if run.stop {
            return self.stop(&talk, &run).await;
        }
        let calls = books.calls(id).await?;
        if !calls.is_empty() {
            return self.handle_calls(&talk, &run, calls, &letters, news).await;
        }
        if talk.shown.state != ConversationState::Working {
            self.account.show(books.set_state(id, ConversationState::Working, None).await?.shown);
        }
        if self.path.is_none() {
            self.path = Some(books.path(talk.head).await?);
        }

        let is_my_turn = match context::last_said(self.path()) {
            Some(Body::Ai { reply, .. }) => reply.stop == Stop::Pause,
            Some(Body::Result { .. }) => !tools::is_end(self.path()),
            Some(_) => true,
            None => false,
        };
        // News from the hub can wait until the provider is done with its own search, which would be lost otherwise.
        let is_searching = self.path().iter().rev().find_map(|entry| match &entry.body {
            Body::Ai { reply, .. } => Some(reply.waits_for_provider()),
            Body::Person { .. } | Body::Notice { .. } => Some(false),
            _ => None,
        });
        let is_searching = is_my_turn && is_searching == Some(true);
        let is_due = |letter: &&Letter| !is_my_turn || letter.interrupts() || !(letter.later || is_searching);
        let now: Vec<_> = letters.iter().filter(is_due).cloned().collect();
        // Quiet ones only join when it goes on anyway.
        if now.iter().any(|letter| is_my_turn || !letter.quiet) {
            return self.open_letters(&talk, &run, now).await;
        }
        if let Some(at) = run.retry_at.0.filter(|at| *at > Timestamp::now()) {
            let pause = at.duration_since(Timestamp::now()).unsigned_abs();
            let _ = tokio::time::timeout(pause, news.changed()).await;
            return Ok(Next::Again);
        }
        if !is_my_turn {
            let mut remark = danger::remark(&self.account, &talk, self.path()).await;
            if remark.is_none() {
                remark = halfway::remark(&self.account, &talk, self.path()).await;
            }
            if remark.is_none() {
                remark = claims::remark(&self.account, &talk, self.path()).await;
            }
            if let Some(text) = remark {
                let remark = Body::from_the_hub(text, String::new());
                self.append(&talk, vec![remark], async |_| Ok(())).await?;
                return Ok(Next::Again);
            }
            return self.finish(&talk, &run).await;
        }
        self.think(&talk, &run, news).await
    }

    fn begin_shift(&mut self, run: &Run) {
        if self.shift.run != Some(run.id) {
            self.shift = Shift { run: Some(run.id), builds: context::is_building(self.path()), ..Shift::default() };
        }
    }

    /// Whether somebody else goes on from here, because what the AI begins to write is for the best model. They see what was
    /// said and looked up, and write all of it themselves.
    async fn hands_over(&self, talk: &Talk, who: &Candidate) -> Result<bool> {
        let line = self.account.line_to_build(&talk.shown).await?;
        let is_there = |one: &&Candidate| self.absence(one).is_none();
        Ok(line.iter().find(is_there).is_some_and(|best| best.choice.name != who.choice.name))
    }

    fn absence(&self, candidate: &Candidate) -> Option<Absence> {
        match self.shift.failed.contains(&candidate.choice.name) {
            true => Some(Absence::Failed),
            false => self.account.hub.absence(candidate),
        }
    }

    /// Whose turn it is. None when nobody of the line is there.
    fn turn<'a>(&mut self, line: &'a [Candidate]) -> Option<Turn<'a>> {
        let absence = |candidate: &Candidate| self.absence(candidate);
        let size = Seen::of(self.path()).size();
        let fits = |model: &Model| context::most(model, false) >= size;
        if let Some((name, instead)) = &self.shift.standin
            && let Some(who) = line.iter().find(|one| one.choice.name == *name)
            && absence(who).is_none()
        {
            return Some(Turn { who, instead: Some(instead.clone()) });
        }
        let turn = standins::next(line, absence, fits)?;
        self.shift.standin = turn.instead.clone().map(|instead| (turn.who.choice.name.clone(), instead));
        Some(turn)
    }

    fn path(&self) -> &[Entry] {
        self.path.as_deref().unwrap_or_default()
    }

    fn head(&self) -> Option<Uuid> {
        self.path().last().map(|entry| entry.id)
    }

    /// Adds to the conversation together with whatever else has to happen at the same moment.
    async fn append(
        &mut self,
        talk: &Talk,
        bodies: Vec<Body>,
        also: impl AsyncFnOnce(&mut sqlx::PgConnection) -> sqlx::Result<()>,
    ) -> Result<()> {
        let mut tx = self.account.books.pool.begin().await?;
        let entries = Books::append(&mut tx, talk.shown.id, self.head(), bodies).await?;
        also(&mut tx).await?;
        tx.commit().await?;
        if let Some(entry) = self.replaced.take() {
            self.account.emit(AiEvent::Replaced { conversation: talk.shown.id, entry });
        }
        for entry in &entries {
            if let Some(entry) = show::entry(entry) {
                self.account.emit(AiEvent::Entry { conversation: talk.shown.id, entry });
            }
        }
        self.path.get_or_insert_default().extend(entries);
        self.account.changed(CONVERSATIONS, talk.shown.id);
        Ok(())
    }

    /// Puts what people and the hub wrote into the conversation.
    async fn open_letters(&mut self, talk: &Talk, run: &Run, letters: Vec<Letter>) -> Result<Next> {
        let account = self.account.clone();
        let id = talk.shown.id;
        // Everything up to a message that replaces an earlier one is replaced with it.
        let replacing = letters.iter().rposition(|letter| letter.replaces.is_some());
        let letters = &letters[replacing.unwrap_or(0)..];
        let (mut what_it_did, mut gone) = (None, None);
        if let Some(replaced) = letters.first().and_then(|letter| letter.replaces) {
            let path = self.path.get_or_insert_default();
            if let Some(at) = path.iter().position(|entry| entry.id == replaced) {
                gone = path.last().map(|last| (replaced, last.id));
                path.truncate(at);
                what_it_did = replaced::settle(&account, id, replaced, path, letters[0].undo).await?;
                self.replaced = Some(replaced);
            }
        }
        let ids: Vec<_> = letters.iter().map(|letter| letter.id).collect();
        let last = ids.last().copied();
        let scene = Scene::of(&account, talk).await?;
        let setup = context::setup(&account, talk, &scene).await?;
        let of_the_letters = Secrecy::from(letters.iter().any(|letter| letter.private));
        let secrecy = talk.secrecy.clone().and(scene.secrecy()).and(of_the_letters);

        let mut bodies = Vec::new();
        if context::differs(self.path(), &setup) {
            bodies.push(setup);
        }
        let in_use = context::in_use(self.path());
        bodies.extend(context::news(&account, talk, &secrecy, &scene, self.path(), &in_use).await?);
        self.told = Some((secrecy.clone(), in_use));
        let (now, zone) = (Timestamp::now(), account.time_zone().await?);
        let devices = match letters.iter().any(|letter| letter.written_on.is_some()) {
            true => account.names_of_devices().await?,
            false => Default::default(),
        };
        bodies.extend(what_it_did.map(|text| Body::from_the_hub(text, context::note(now, &zone, None))));
        let is_helper = talk.shown.kind == ConversationKind::Helper;
        bodies.extend(letters.iter().map(|letter| {
            let written_on = letter.written_on.and_then(|device| devices.get(&device));
            let (note, content) = (context::note(now, &zone, written_on), &letter.content);
            match letter.notice {
                true => Body::Notice {
                    text: text_of(content),
                    note,
                    effects: letter.effects(),
                    written_by: letter.written_by,
                },
                false => {
                    let note = if is_helper { format!("{note}\n{}", show::WRITTEN_TO_A_HELPER) } else { note };
                    Body::Person { content: content.clone(), note, pressed: letter.pressed.clone() }
                }
            }
        }));
        // From here on somebody is waiting for the answer.
        let for_person = letters.iter().any(|letter| letter.origin() == Origin::Person);
        // Anybody near the screen can read the list of chats, and a child may not think of that when it writes.
        let title = match account.is_for_a_child().await? {
            true => None,
            false => letters.iter().find(|letter| !letter.notice).map(|one| provisional_title(&text_of(&one.content))),
        };
        let mut is_taken_back = false;
        let added = self.append(talk, bodies, async |tx| {
            let query =
                "delete from inbox where conversation_id = $1 and (id = any($2) or ($3 and id < $4)) returning id";
            let opened: Vec<Uuid> = sqlx::query_scalar(query)
                .bind(id)
                .bind(&ids)
                .bind(replacing.is_some())
                .bind(last)
                .fetch_all(&mut *tx)
                .await?;
            // Whoever took one back a moment ago has it in front of them again, so it must not be here as well.
            is_taken_back = !ids.iter().all(|id| opened.contains(id));
            if is_taken_back {
                return Err(sqlx::Error::RowNotFound);
            }
            sqlx::query(
                "update runs set retry_at = null, failures = 0, origin = case when $2 then 'person' else origin end
                 where id = $1",
            )
            .bind(run.id)
            .bind(for_person)
            .execute(&mut *tx)
            .await?;
            if let Some((first, last)) = gone {
                sqlx::query("update entries set replaced = true where conversation_id = $1 and id between $2 and $3")
                    .bind(id)
                    .bind(first)
                    .bind(last)
                    .execute(&mut *tx)
                    .await?;
            }
            books::mark(tx, id, &secrecy).await?;
            sqlx::query(
                "update conversations set problem = null,
                     title = case when title = '' then coalesce($2, '') else title end where id = $1",
            )
            .bind(id)
            .bind(title)
            .execute(&mut *tx)
            .await?;
            Ok(())
        });
        let added = added.await;
        if is_taken_back {
            (self.path, self.told, self.replaced) = (None, None, None);
            return Ok(Next::Again);
        }
        added?;
        account.show_queue(id).await?;
        if let Some(talk) = account.books.talk(id).await? {
            let mut entry = account.work_in(&talk.shown).running();
            if talk.shown.kind != ConversationKind::Helper {
                entry.reason = self.reason(&talk, letters).await?;
            }
            account.note(entry).await;
            account.show(talk.shown);
        }
        Ok(Next::Again)
    }

    /// Why it works on this now, for people.
    async fn reason(&self, talk: &Talk, letters: &[Letter]) -> Result<Option<String>> {
        let is_from = |origin| letters.iter().rev().find(|letter| letter.origin() == origin);
        Ok(match talk.shown.kind {
            _ if self.account.chat().is_some() => None,
            ConversationKind::Idea => ideas::lead(&self.account, talk.shown.id).await?,
            ConversationKind::Tidying if talk.shown.title != tidy::TITLE => {
                Some("A step didn't work, or something was corrected".into())
            }
            ConversationKind::Tidying => Some("Runs automatically when there is something new to remember".into()),
            _ => match is_from(Origin::Person) {
                // Activity is a list like that of the chats, so it keeps the words of a child to itself as well.
                Some(_) if self.account.is_for_a_child().await? => Some("You asked".into()),
                Some(letter) => {
                    let words = shortened(&hidden::text(&text_of(&letter.content)), 200);
                    Some(if words.is_empty() { "You asked".into() } else { format!("You asked: “{words}”") })
                }
                None => is_from(Origin::Schedule).and_then(|letter| show::reason(&text_of(&letter.content))),
            },
        })
    }

    /// Asks the model what to do next.
    async fn think(&mut self, talk: &Talk, run: &Run, news: &mut watch::Receiver<()>) -> Result<Next> {
        let account = self.account.clone();
        let (hub, books, id) = (&account.hub, &account.books, talk.shown.id);
        self.begin_shift(run);
        let builds = self.shift.builds;
        let line = if builds { account.line_to_build(&talk.shown).await? } else { account.line(&talk.shown).await? };
        let Some(chosen) = line.first() else {
            let problem = match account.chosen_for_websites(id).await? {
                None if let Some(name) = account.gone_from_home(&talk.shown).await? => format!(
                    "{name} is no longer available, and no other AI model runs at home. Choose another model above the chat"
                ),
                Some(name) => format!(
                    "{name}, the AI that you chose for a website, isn't available any more. Choose another one in Settings \
                     > Assistant > Websites"
                ),
                None => "No AI model is set up yet. An administrator can add one in the AI settings".into(),
            };
            return self.fail(talk, run, &problem).await;
        };
        if run.steps >= MOST_STEPS {
            return self.fail(talk, run, "This took too many steps, so I stopped").await;
        }
        if self.is_going_in_circles() {
            return self.fail(talk, run, REPEATS_ITSELF).await;
        }
        if let Some((steps, is_last_chance)) =
            stuck::is_due(self.path()).filter(|due| self.shift.looked_at != Some(due.0))
        {
            self.shift.looked_at = Some(steps);
            match stuck::look(&account, &talk.shown, self.path(), is_last_chance).await {
                Look::Onward => {}
                Look::InCircles => {
                    let remark = Body::from_the_hub(show::in_circles(), String::new());
                    self.append(talk, vec![remark], async |_| Ok(())).await?;
                }
                Look::Stuck => return self.fail(talk, run, REPEATS_ITSELF).await,
            }
        }
        // When nobody is there, the chosen one says what is wrong.
        let Turn { who, instead } = self.turn(&line).unwrap_or(Turn { who: chosen, instead: None });
        let model = &who.model;
        if hub.absence(who) == Some(Absence::LimitReached) {
            return match run.origin() {
                Origin::Person => self.fail(talk, run, LIMIT_REACHED).await,
                Origin::Schedule => self.wait_for_room(talk, run, &MONTH).await,
            };
        }
        if run.origin() != Origin::Person && books.tokens_today().await? >= hub.settings.daily_tokens() {
            return self.wait_for_room(talk, run, &DAY).await;
        }
        let now = (talk.secrecy.clone(), context::in_use(self.path()));
        if !talk.is_in_a_folder && self.told.as_ref() != Some(&now) {
            let scene = Scene::of(&account, talk).await?;
            let news = context::news(&account, talk, &talk.secrecy, &scene, self.path(), &now.1).await?;
            if let Some(news) = news {
                self.append(talk, vec![news], async |_| Ok(())).await?;
            }
            self.told = Some(now);
        }

        if let Some(team) = context::team(&account, talk, self.path()).await? {
            self.append(talk, vec![team], async |_| Ok(())).await?;
        }

        let pause = context::pause(self.path(), Timestamp::now());
        let after_a_pause = pause.is_some();
        if let Some(pause) = pause {
            self.append(talk, vec![pause], async |_| Ok(())).await?;
        }

        let mut seen = Seen::of(self.path());
        if self.shift.blind.contains(&who.choice.name) {
            seen.leave_out_pictures();
        }
        if self.shift.in_words.contains(&who.choice.name) {
            seen.put_in_words();
        }
        let just_shortened = context::is_just_shortened(self.path());
        // There is a tool for it. With the provider's own, everything else would have to carry that along.
        let who = Candidate { model: Model { web_search: false, ..model.clone() }, ..who.clone() };
        // The provider finds the beginning of a helper that knows everything where it has that of the other one.
        let conversation = talk.shown.parent.filter(|_| talk.knows_until.is_some()).unwrap_or(id).to_string();
        if seen.size() > context::most(model, after_a_pause) && !just_shortened {
            let how = if after_a_pause || self.shift.blind.contains(&who.choice.name) {
                Notes::Told { in_short: after_a_pause }
            } else {
                Notes::Itself { conversation: &conversation, in_chat: account.chat().is_some() }
            };
            if self.shorten(talk, run, &who, how).await? {
                return Ok(Next::Again);
            }
        }

        let job = match talk.shown.kind {
            _ if builds => "building",
            _ if account.chat().is_some() => "chat",
            _ if account.work_of(&talk.shown) == AiUse::Coding => "coding",
            ConversationKind::Chat => "answer",
            ConversationKind::Task => "task",
            ConversationKind::Helper => "helper",
            ConversationKind::Tidying => "tidying",
            ConversationKind::Idea => "idea",
        };
        // In a chat others see what it thinks about, and nobody can open its thoughts.
        let request = seen.request(job, &conversation, account.chat().is_some());
        let draft = parking_lot::Mutex::new(String::new());
        let is_calling = std::sync::atomic::AtomicBool::new(false);
        // How much it has written so far, or thought, once it has begun.
        let output = parking_lot::Mutex::new(None);
        let mut words = None;
        // What it writes for a tool that builds something, until the code begins.
        let mut plan = None;
        let begins_to_build = Notify::new();
        let on_piece = |piece| {
            let long = match &piece {
                Piece::Thinking(text) | Piece::Text(text) | Piece::Input(text) => context::tokens(text) as u64,
                Piece::Call(_) | Piece::Web(_) => 0,
            };
            *output.lock().get_or_insert_default() += long;
            match piece {
                Piece::Thinking(text) => {
                    account.think(id, text);
                }
                Piece::Text(text) => {
                    draft.lock().push_str(&text);
                    account.write(id, text);
                }
                Piece::Call(name) => {
                    is_calling.store(true, std::sync::atomic::Ordering::Relaxed);
                    words = (name == tools::SHOW).then(tools::Words::default);
                    plan =
                        Some((tools::builds(&name), String::new())).filter(|(fields, _)| !builds && !fields.is_empty());
                }
                Piece::Input(bit) => {
                    if let Some((fields, input)) = &mut plan {
                        input.push_str(&bit);
                        if tools::has_begun(fields, input) {
                            plan = None;
                            begins_to_build.notify_one();
                        }
                    }
                    if let Some(text) = words.as_mut().and_then(|words| words.hear(&bit)) {
                        account.write(id, text);
                    }
                }
                Piece::Web(_) => {}
            }
        };
        let began = Instant::now();
        let made = |usage, is_building: bool| Made {
            instead: instead.clone(),
            work: is_building.then_some(AiUse::Building),
            ..journal::made(&who, &request, usage, began.elapsed().as_millis() as u64)
        };
        let (mut is_building, mut hands_over) = (builds, false);
        let mut answer = {
            let answer = hub.reply(&who, &request, on_piece);
            tokio::pin!(answer);
            loop {
                tokio::select! {
                    answer = &mut answer => break Some(answer),
                    () = begins_to_build.notified() => {
                        is_building = true;
                        hands_over = self.hands_over(talk, &who).await?;
                        if hands_over {
                            break None;
                        }
                    }
                    Ok(()) = news.changed() => {
                        if hub.is_stopping() {
                            return Ok(Next::Rest);
                        }
                        let stop = books.run(id).await?.is_none_or(|run| run.stop);
                        // A tool call that is half written is worth waiting for.
                        let calling = is_calling.load(std::sync::atomic::Ordering::Relaxed);
                        let interrupts = books.letters(id).await?.iter().any(Letter::interrupts);
                        if stop || (interrupts && !calling) {
                            break None;
                        }
                    }
                }
            }
        };
        let written = std::mem::take(&mut *draft.lock());
        if let Some(Ok(reply)) = &mut answer {
            tell_apart(self.path(), reply);
            understand(&request, reply);
            // Not every provider shows a call while it is written.
            if !is_building && tools::is_building(reply) {
                is_building = true;
                hands_over = self.hands_over(talk, &who).await?;
            }
        }
        if hands_over {
            // Nothing of it has happened yet. The best model reads all that there is, and writes this itself.
            let usage = match &answer {
                Some(Ok(reply)) => reply.usage,
                _ => Usage { output: output.lock().take().unwrap_or_default(), ..spending::asked(&request) },
            };
            let running = account.work_in(&talk.shown).running();
            account.note(Happened { models: vec![made(usage, false)], ..running }).await;
            account.drop_draft(id);
            (self.shift.builds, self.shift.standin) = (true, None);
            return Ok(Next::Again);
        }
        match answer {
            Some(Ok(reply)) => {
                let made = made(reply.usage, is_building);
                self.shift.builds = is_building;
                self.take_answer(talk, run, reply, made).await?;
            }
            Some(Err(error)) => {
                account.drop_draft(id);
                return self.handle_error(talk, run, &line, &who, error).await;
            }
            None => {
                // The provider wants to be paid for what it has done until now.
                let output = output.lock().take();
                let usage = output.map(|output| Usage { output, ..spending::asked(&request) });
                let made = usage.map(|usage| made(usage, is_building));
                if let Some(made) = &made {
                    let running = account.work_in(&talk.shown).running();
                    account.note(Happened { models: vec![made.clone()], ..running }).await;
                }
                let parts = match written.trim() {
                    "" => vec![],
                    text => vec![Part::Text { text: text.into() }],
                };
                account.drop_draft(id);
                if !parts.is_empty() {
                    let reply =
                        Reply { parts, stop: Stop::Interrupted, usage: usage.unwrap_or_default(), original: None };
                    self.append(talk, vec![Body::Ai { reply, made }], async |_| Ok(())).await?;
                }
            }
        }
        Ok(Next::Again)
    }

    async fn take_answer(&mut self, talk: &Talk, run: &Run, mut reply: Reply, made: Made) -> Result<()> {
        let begun = reply.cut_off().and_then(|call| begun::usable(&call.name, call.input.as_str()?));
        if let Some(input) = begun {
            reply.complete(input);
        }
        let cut_off = reply.cut_off().map(|call| call.id.clone());
        let calls: Vec<_> = reply.calls().cloned().collect();
        let (stop, spent) = (reply.stop, spent(reply.usage));
        // Its answer was complete already, and it has seen what else there was.
        let may_be_empty = tools::has_ended(self.path())
            || context::is_only_told(self.path())
            || matches!(context::last_said(self.path()), Some(Body::Notice { text, .. }) if show::is_remark(text));
        let is_silent = reply.is_empty() && !may_be_empty;
        self.account.note(Happened { models: vec![made.clone()], ..self.account.work_in(&talk.shown).running() }).await;
        let mut bodies = vec![Body::Ai { reply, made: Some(made) }];
        // Once is enough. If it happens again, going on would not help.
        let told = |text: &str| matches!(context::last_said(self.path()), Some(Body::Notice { text: last, .. }) if last == text);
        let remark = match stop {
            Stop::Length if calls.is_empty() && !told(CUT_OFF) => Some(CUT_OFF),
            Stop::Done if is_silent && !told(SAID_NOTHING) => Some(SAID_NOTHING),
            _ => None,
        };
        if let Some(text) = remark {
            bodies.push(Body::from_the_hub(text.into(), String::new()));
        }
        let id = talk.shown.id;
        self.append(talk, bodies, async |tx| {
            for (position, call) in calls.iter().enumerate() {
                Books::add_call(tx, id, position, call).await?;
            }
            if let Some(call) = cut_off {
                sqlx::query(
                    "update calls set state = 'done', failed = true, output = $3
                     where conversation_id = $1 and call_id = $2",
                )
                .bind(id)
                .bind(call)
                .bind(CALL_CUT_OFF)
                .execute(&mut *tx)
                .await?;
            }
            sqlx::query(
                "update runs set steps = steps + 1, tokens = tokens + $2, failures = 0, retry_at = null where id = $1",
            )
            .bind(run.id)
            .bind(spent)
            .execute(tx)
            .await?;
            Ok(())
        })
        .await?;
        // The finished entry has replaced it in the apps.
        self.account.forget_draft(id);
        if talk.shown.problem.is_some() {
            self.account.show(self.account.books.set_state(id, ConversationState::Working, None).await?.shown);
        }
        if stop == Stop::Refused {
            const DECLINED: &str = "The AI provider declined to answer this";
            // It could have been about a danger. Only the chat says so, because anyone near the screen reads the rest.
            let in_chat = match self.account.is_for_a_child().await.unwrap_or(false) {
                true => &format!("{DECLINED}. {WITHOUT_AN_ANSWER}"),
                false => DECLINED,
            };
            self.fail_with(talk, run, DECLINED, in_chat).await?;
        }
        Ok(())
    }

    /// Finds out what to do when `who` did not answer: somebody else goes on at once, or everybody waits a moment.
    async fn handle_error(
        &mut self,
        talk: &Talk,
        run: &Run,
        line: &[Candidate],
        who: &Candidate,
        error: Error,
    ) -> Result<Next> {
        tracing::warn!(model = who.choice.name, "The model didn't respond: {error}");
        if matches!(error, Error::TooLong)
            && !context::is_just_shortened(self.path())
            && self.shorten(talk, run, who, Notes::Told { in_short: false }).await?
        {
            return Ok(Next::Again);
        }
        if matches!(error, Error::TooLong | Error::Rejected(_)) {
            self.shift.failed.insert(who.choice.name.clone());
        }
        if self.turn(line).is_some_and(|turn| turn.who.choice.name != who.choice.name) {
            self.account.books.try_again_at(run.id, Timestamp::now(), false).await?;
            return Ok(Next::Again);
        }
        // Perhaps it was only about the pictures.
        if matches!(error, Error::Rejected(_))
            && !self.shift.blind.contains(&who.choice.name)
            && Seen::of(self.path()).has_pictures()
        {
            self.shift.blind.extend(self.shift.failed.drain());
            return Ok(Next::Again);
        }
        // Or about something in what was said before. That stays there, so nobody could ever go on with it.
        if matches!(error, Error::Rejected(_))
            && !self.shift.in_words.contains(&who.choice.name)
            && Seen::of(self.path()).has_answers()
        {
            tracing::warn!(model = who.choice.name, "The conversation was refused, so it is tried in words: {error}");
            self.shift.in_words.extend(self.shift.failed.drain());
            return Ok(Next::Again);
        }
        let provider = &who.choice.provider;
        let (problem, pause) = match error {
            Error::TooLong => return self.fail(talk, run, "The message is too long for this AI model").await,
            Error::Rejected(_) | Error::LimitReached => return self.fail(talk, run, &error.to_string()).await,
            Error::NoCredit(_) if who.choice.plan => {
                (format!("Your {provider} plan has reached its usage limit"), None)
            }
            Error::NoCredit(_) => (format!("{provider} is out of credit"), None),
            Error::NotAllowed(_) if who.choice.plan => (signed_out_of(provider), None),
            Error::NotAllowed(_) => (format!("{provider} rejected the API key"), None),
            Error::Unreachable(_) => (format!("{provider} can't be reached"), Some(None)),
            Error::Unavailable { message, retry_after } => {
                (format!("{} isn't responding: {message}", who.choice.name), Some(retry_after))
            }
        };
        let (is_awaited, in_a_chat) = (run.origin() == Origin::Person, self.account.chat().is_some());
        let Some(pause) = next_try(run.failures, pause, is_awaited, in_a_chat) else {
            return self.fail(talk, run, &problem).await;
        };
        let at = Timestamp::now() + SignedDuration::try_from(pause)?;
        self.account.books.try_again_at(run.id, at, true).await?;
        if run.failures >= 1 || !is_awaited {
            self.account.note(self.account.work_in(&talk.shown).waiting(&problem).next(at)).await;
            let trying = format!("{problem}. Trying again.");
            let talk = self.account.books.set_state(talk.shown.id, ConversationState::Working, Some(&trying)).await?;
            self.account.show(talk.shown);
        }
        // Whoever waits wants to know after a few minutes.
        let id = talk.shown.parent.unwrap_or(talk.shown.id);
        if run.failures == A_FEW_MINUTES && is_awaited && !in_a_chat && !self.account.is_in_view(id) {
            let text = format!("{problem}. The assistant will continue automatically.");
            self.account.point_to(id, &about_a_problem(&talk.shown.title), &text, false).await?;
        }
        Ok(Next::Again)
    }

    async fn wait_for_room(&mut self, talk: &Talk, run: &Run, limit: &Limit) -> Result<Next> {
        let books = &self.account.books;
        let at = Timestamp::now() + SignedDuration::from_mins(30);
        books.try_again_at(run.id, at, false).await?;
        let problem = limit.problem;
        self.account.note(self.account.work_in(&talk.shown).waiting(problem).next(at)).await;
        self.account.show(books.set_state(talk.shown.id, ConversationState::Working, Some(problem)).await?.shown);
        let first_time = sqlx::query(
            "update settings set limit_told_at = now() where limit_told_at is null or limit_told_at < now() - \
             interval '1 day'",
        )
        .execute(&books.pool)
        .await?;
        if first_time.rows_affected() > 0 {
            self.account.notify(None, limit.title, limit.text, false).await?;
        }
        Ok(Next::Again)
    }

    /// Makes room in a long conversation. Returns whether that was possible.
    async fn shorten(&mut self, talk: &Talk, run: &Run, who: &Candidate, how: Notes<'_>) -> Result<bool> {
        let began = Instant::now();
        let summary = context::summarise(&self.account.hub, who, self.path(), how).await;
        let (body, reply) = match summary {
            Ok(Some(summary)) => summary,
            Ok(None) => return Ok(false),
            Err(error) => {
                tracing::warn!("A long conversation could not be summarised: {error}");
                return Ok(false);
            }
        };
        let made = journal::made(who, &Request::default(), reply.usage, began.elapsed().as_millis() as u64);
        let part = self.account.part(&talk.shown, "Summarized a long conversation");
        self.account.note(Happened { models: vec![made], ..part }).await;
        let mut bodies = vec![body];
        // The older part contained the background, and with it everything the AI should have in mind.
        let scene = Scene::of(&self.account, talk).await?;
        let in_use = context::in_use(self.path());
        bodies.extend(context::news(&self.account, talk, &talk.secrecy, &scene, &[], &in_use).await?);
        bodies.extend(context::plan(self.path()));
        let id = run.id;
        self.append(talk, bodies, async |tx| {
            sqlx::query("update runs set tokens = tokens + $2 where id = $1")
                .bind(id)
                .bind(spent(reply.usage))
                .execute(tx)
                .await?;
            Ok(())
        })
        .await?;
        Ok(true)
    }

    async fn finish(&mut self, talk: &Talk, run: &Run) -> Result<Next> {
        let account = self.account.clone();
        account.hub.browsers.take_back(talk.shown.id).await;
        // Whoever waits for an answer stops waiting as soon as the work is over, so this has to be known before.
        let is_awaited = account.chat().is_some_and(|chat| chat.is_awaited());
        let answer = context::answer(self.path());
        if talk.shown.task.is_some() {
            tasks::sum_up(&account, talk, &answer).await?;
        }
        account.books.set_run_state(run.id, RunState::Done).await?;
        account.show(account.books.set_state(talk.shown.id, ConversationState::Idle, None).await?.shown);
        let mut entry = account.work_in(&talk.shown);
        if let Some(chat) = account.chat().filter(|_| answer.trim() == crate::chat::QUIET) {
            entry.title = format!("Read new messages in {}", chat.called());
        }
        account.note(entry).await;
        let is_beside = self.is_beside(talk, run).await?;
        // Another helper has told it something, and it stays with the answer that it has given.
        let has_reported = answer.trim().is_empty() && context::is_only_told(self.path());
        if !has_reported {
            self.report(talk, run, Ending::Finished, &context::report(self.path())).await?;
        }
        if talk.shown.kind == ConversationKind::Idea {
            ideas::finished(&account, talk.shown.id, &answer).await?;
        }
        if talk.shown.kind == ConversationKind::Task {
            ideas::came_of(&account, talk.shown.id, &answer).await?;
        }
        if talk.shown.task.is_some() {
            tasks::finished(&account, talk).await?;
        }
        if talk.shown.kind == ConversationKind::Tidying {
            tidy::finished(&account, talk.shown.id, true).await?;
        }

        let is_chat = talk.shown.kind == ConversationKind::Chat;
        if let Some(chat) = account.chat() {
            // Whoever waits for an answer gets it from there.
            if is_chat && !is_awaited {
                let composer = Composer::of_the_last_turn(account.clone(), talk.shown.id, self.path());
                match composer.finish(None).await {
                    Ok(answer) => answer.into_iter().for_each(|answer| chat.say(answer)),
                    Err(error) => tracing::error!("Something the AI said in a chat is lost: {error:#}"),
                }
            }
            return Ok(Next::Again);
        }
        // Another chat wanted something here and got its answer. The person waits for that one.
        let is_awaited = match talk.shown.kind {
            ConversationKind::Chat => !context::is_only_told(self.path()) || tools::has_told(self.path()),
            // Nobody waits for a helper, unless a person has asked it something.
            ConversationKind::Helper => is_beside,
            _ => false,
        };
        if is_awaited && run.origin() == Origin::Person && !account.is_in_view(talk.shown.id) && !answer.is_empty() {
            // It gets its name from the first answer.
            let (title, text) = match talk.shown.title.as_str() {
                _ if self.is_about_danger() => ("New answer", "Open the chat to read it.".into()),
                "" => ("New answer", shortened(&answer, 240)),
                title => (title, shortened(&answer, 240)),
            };
            account.point_to(talk.shown.id, title, &text, false).await?;
        }
        let answers = self.path().iter().filter(|entry| matches!(entry.body, Body::Person { .. })).count();
        if is_chat && answers == 1 && !self.is_about_danger() {
            let said = self.path().iter().find_map(|entry| match &entry.body {
                Body::Person { content, .. } => Some(text_of(content)),
                _ => None,
            });
            account.beside(find_title(account.clone(), talk.shown.id, said.unwrap_or_default(), self.shortened()));
        }
        Ok(Next::Again)
    }

    /// Ends the work because of a problem that somebody has to know about.
    async fn fail(&mut self, talk: &Talk, run: &Run, problem: &str) -> Result<Next> {
        self.fail_with(talk, run, problem, problem).await
    }

    /// `in_chat` is what the conversation itself says about the problem.
    async fn fail_with(&mut self, talk: &Talk, run: &Run, problem: &str, in_chat: &str) -> Result<Next> {
        let books = &self.account.books;
        books.set_run_state(run.id, RunState::Failed).await?;
        self.account.show(books.set_state(talk.shown.id, ConversationState::Failed, Some(in_chat)).await?.shown);
        self.account.note(self.account.work_in(&talk.shown).failed(problem)).await;
        self.report(talk, run, Ending::Failed, problem).await?;
        // Nobody waits for helpers, and what could not be put in order now has time.
        let is_idea = talk.shown.kind == ConversationKind::Idea;
        if is_idea {
            ideas::finished(&self.account, talk.shown.id, "").await?;
        }
        if talk.shown.kind == ConversationKind::Task {
            ideas::came_of(&self.account, talk.shown.id, "").await?;
        }
        if talk.shown.task.is_some() {
            self.account.emit(AiEvent::SchedulesChanged);
        }
        if talk.source.is_some() {
            handling::finished(&self.account, talk, Some(problem)).await?;
            return Ok(Next::Again);
        }
        if talk.shown.kind == ConversationKind::Tidying {
            tidy::finished(&self.account, talk.shown.id, false).await?;
        }
        let matters = !is_idea && !matches!(talk.shown.kind, ConversationKind::Helper | ConversationKind::Tidying);
        // A chat between people is no place for problems of the hub.
        let matters = matters && self.account.chat().is_none();
        if matters && !self.account.is_in_view(talk.shown.id) {
            let title = about_a_problem(&talk.shown.title);
            match talk.shown.kind {
                ConversationKind::Chat => self.account.point_to(talk.shown.id, &title, problem, false).await?,
                // Nobody looks at the work itself.
                _ => self.account.notify(Some(talk.shown.id), &title, problem, false).await?,
            }
        }
        Ok(Next::Again)
    }

    /// The way out when the books themselves cause trouble.
    async fn give_up(&mut self, id: Uuid, problem: &str) -> Result<()> {
        let books = self.account.books.clone();
        if let (Some(talk), Some(run)) = (books.talk(id).await?, books.run(id).await?) {
            self.fail(&talk, &run, problem).await?;
        }
        Ok(())
    }

    /// Tells the conversation a helper works for how it went.
    async fn report(&self, talk: &Talk, run: &Run, ending: Ending, answer: &str) -> Result<()> {
        let Some(parent) = talk.shown.parent.filter(|_| talk.shown.kind == ConversationKind::Helper) else {
            return Ok(());
        };
        let mut said = tools::cut(answer, LONGEST_REPORT);
        if said.len() != answer.len() {
            said += "\nIf the rest matters, give the same helper the task to say it in parts.";
        }
        let words = context::said_since(self.path(), run.started_at);
        let is_beside = self.is_beside(talk, run).await?;
        let text = match (is_beside, words.is_empty()) {
            (true, _) => show::beside(&talk.shown.title, &words, &said),
            (false, true) => show::report(&talk.shown.title, ending, &said),
            (false, false) => show::report(&talk.shown.title, ending, &show::with_words(&words, &said)),
        };
        let secrecy = self.account.books.talk(talk.shown.id).await?.map_or(Secrecy::Own, |talk| talk.secrecy);
        self.account.books.mark(parent, &secrecy).await?;
        let effects = saved::effects(&self.account.books, run.id).await?;
        let letter = NewLetter::notice(run.origin(), text, secrecy == Secrecy::Own).written_by(talk.shown.id);
        let letter = NewLetter { effects, quiet: is_beside, ..letter };
        Books::post(&mut *self.account.books.pool.acquire().await?, parent, &letter).await?;
        self.account.nudge(parent);
        Ok(())
    }

    /// Whether this is only between a person and a helper whose task was done already. Whoever it works for doesn't wait for
    /// this, and hears of it when it goes on.
    async fn is_beside(&self, talk: &Talk, run: &Run) -> Result<bool> {
        if talk.shown.kind != ConversationKind::Helper || !context::is_from_people(self.path(), run.started_at) {
            return Ok(false);
        }
        let is_order = |entry: &&Entry| matches!(&entry.body, Body::Notice { written_by: Some(by), .. } if Some(*by) == talk.shown.parent);
        let order = self.path().iter().rfind(is_order).map_or(talk.shown.created_at, |order| order.created_at);
        Ok(self.account.books.was_done_since(talk.shown.id, order).await?)
    }

    /// Somebody asked to stop.
    async fn stop(&mut self, talk: &Talk, run: &Run) -> Result<Next> {
        let account = self.account.clone();
        let (books, id) = (&account.books, talk.shown.id);
        if self.path.is_none() {
            self.path = Some(books.path(talk.head).await?);
        }
        for call in books.calls(id).await?.iter().filter(|call| call.state != CallState::Done) {
            self.cancel(call);
            books.call_done(call.id, STOPPED, true, &Extras::default()).await?;
            self.is_over_for_carers(call).await;
        }
        self.file_results(talk).await?;
        account.hub.browsers.take_back(id).await;
        books.set_run_state(run.id, RunState::Stopped).await?;
        account.note(Happened { status: Some("Stopped".into()), ..account.work_in(&talk.shown) }).await;
        account.show(books.set_state(id, ConversationState::Idle, None).await?.shown);
        // Whoever it works for waits for it, unless all of the work was stopped.
        if let Some(parent) = talk.shown.parent
            && !books.was_stopped(parent).await?
        {
            self.report(talk, run, Ending::Stopped, HELPER_STOPPED).await?;
        }
        // Whoever stops a task does not want its helpers to go on either.
        let helpers: Vec<Uuid> = sqlx::query_scalar(
            "update runs set stop = true from conversations c
             where c.id = conversation_id and c.parent_id = $1 and runs.state in ('working', 'waiting') returning c.id",
        )
        .bind(id)
        .fetch_all(&books.pool)
        .await?;
        helpers.into_iter().for_each(|helper| account.nudge(helper));
        Ok(Next::Again)
    }

    /// Nobody has to say yes to this call any more, and a yes doesn't count for another one.
    async fn is_over_for_carers(&self, call: &StoredCall) {
        if let Some(area) = tools::find(&self.account, &call.call.name).and_then(|tool| tool.care_area()) {
            self.account.is_over_for_carers(area, &key_of_call(call.id)).await;
        }
    }

    fn cancel(&self, call: &StoredCall) {
        // A server that waits for an answer hears that there is none.
        self.account.open_calls.lock().remove(&call.id);
        if let Some(WaitsFor::Computer { device_id, .. }) = call.waits_for {
            self.account.tell_computer(device_id, &ComputerEvent::Cancel { id: call.id });
        }
    }

    /// Moves the results of a finished round of calls into the conversation.
    async fn file_results(&mut self, talk: &Talk) -> Result<()> {
        let id = talk.shown.id;
        let calls = self.account.books.calls(id).await?;
        if calls.is_empty() {
            return Ok(());
        }
        if self.path.is_none() {
            self.path = Some(self.account.books.path(talk.head).await?);
        }
        let wanted = calls.iter().find(|call| call.call.name == tools::SUGGEST && ideas::is_wanted(&call.output));
        let plan = wanted.map(|call| ideas::plan(self.path(), &call.call.input));
        let mut rules = Vec::new();
        let results = calls.into_iter().map(|mut call| {
            call.extras.record.waited = Some(call.waited).filter(|waited| *waited > 0);
            let place = tools::place_of(&talk.shown, &call.call.input);
            rules.extend(call.extras.rules.drain(..).map(|rules| workspace::rules(&talk.shown, place, &rules)));
            Body::Result {
                call: call.call.id,
                name: call.call.name,
                output: call.output,
                failed: call.failed,
                extras: call.extras,
            }
        });
        let mut bodies: Vec<_> = results.collect();
        bodies.extend(context::rules_on_the_way(self.path(), rules));
        if let Some(plan) = plan {
            // Everything it has read by then would have to be read again, and what matters of it stands in the plan.
            bodies.push(Body::Summary { text: plan, keeps_from: None });
            let scene = Scene::of(&self.account, talk).await?;
            let in_use = context::in_use(self.path());
            bodies.extend(context::news(&self.account, talk, &talk.secrecy, &scene, &[], &in_use).await?);
        }
        self.append(talk, bodies, async |tx| {
            sqlx::query("delete from calls where conversation_id = $1").bind(id).execute(tx).await?;
            Ok(())
        })
        .await
    }

    /// Everything that comes of one question is one change, so that people can undo it at once. What the AI does after
    /// somebody has undone it is another one.
    fn deed(&mut self, run: &Run) -> Uuid {
        let deed = self.shift.deed.unwrap_or(run.id);
        let is_undone = self.account.hub.undone.lock().contains(&deed);
        let deed = if is_undone { Uuid::now_v7() } else { deed };
        self.shift.deed = Some(deed);
        deed
    }

    async fn handle_calls(
        &mut self,
        talk: &Talk,
        run: &Run,
        calls: Vec<StoredCall>,
        letters: &[Letter],
        news: &mut watch::Receiver<()>,
    ) -> Result<Next> {
        if self.path.is_none() {
            self.path = Some(self.account.books.path(talk.head).await?);
        }
        let speaks_up = letters.iter().any(Letter::interrupts);
        let mut work = Work::new(self.account.clone(), talk.clone(), run.origin());
        work.doer.deed = self.deed(run);
        if speaks_up {
            // What takes long there goes on in the background, so that the AI can listen.
            let hurry = ComputerEvent::Hurry { conversation: talk.shown.id };
            talk.shown.places().for_each(|place| self.account.tell_computer(place.device_id, &hurry));
        }
        if self.get_places(&work, &calls).await? {
            return Ok(Next::Again);
        }
        let held = held(&calls, &talk.shown, |call| tools::changes(&self.account, &call.call.name));
        let mut is_new = false;
        for (call, held) in calls.iter().zip(&held) {
            is_new |= self.look_at_question(&work, call, *held).await?;
        }
        if is_new {
            return Ok(Next::Again);
        }
        let is_ready = |(call, held): &(&StoredCall, &bool)| match call.state {
            CallState::New | CallState::Started => !**held,
            CallState::Waiting if call.answer.is_some() => !**held,
            // The computer may be off for days, and it finishes on its own if it is on.
            CallState::Waiting => speaks_up && !self.computer_is_busy(call),
            CallState::Done => false,
        };
        let ready: Vec<_> = calls.iter().zip(&held).filter(is_ready).map(|(call, _)| call).collect();
        if !ready.is_empty() {
            if run.is_waiting() || talk.shown.state != ConversationState::Working {
                let books = &self.account.books;
                books.set_run_state(run.id, RunState::Working).await?;
                self.account.show(books.set_state(talk.shown.id, ConversationState::Working, None).await?.shown);
            }
            // The computer gets its calls in the order the model wrote them, and keeps to it.
            let (there, here): (Vec<_>, Vec<_>) = ready.into_iter().partition(|call| is_about_the_computer(call));
            let one_by_one = async {
                for call in &there {
                    self.handle_call(&work, call, speaks_up).await?;
                }
                Ok::<_, anyhow::Error>(())
            };
            let at_once = here.iter().map(|call| self.handle_call(&work, call, speaks_up));
            let all = futures::future::try_join(one_by_one, futures::future::try_join_all(at_once));
            tokio::pin!(all);
            loop {
                tokio::select! {
                    done = &mut all => {
                        done?;
                        return Ok(Next::Again);
                    }
                    Ok(()) = news.changed() => {
                        // Dropping the calls stops them. When the hub stops, they have a moment to finish.
                        if self.account.books.run(talk.shown.id).await?.is_none_or(|run| run.stop) {
                            return Ok(Next::Again);
                        }
                    }
                }
            }
        }
        if calls.iter().all(|call| call.state == CallState::Done) {
            self.file_results(talk).await?;
            return Ok(Next::Again);
        }
        if self.go_on_without(&work, &calls).await? {
            return Ok(Next::Again);
        }
        self.wait(talk, run, &calls).await?;
        Ok(Next::Rest)
    }

    /// With more than one computer, the AI doesn't wait for one that is off. It can do something else, or tell the person,
    /// and hears when that computer is back. Returns whether it goes on.
    async fn go_on_without(&self, work: &Work, calls: &[StoredCall]) -> Result<bool> {
        let (account, id) = (&self.account, work.talk.shown.id);
        if work.talk.shown.places().count() < 2 {
            return Ok(false);
        }
        let mut goes_on = false;
        for call in calls.iter().filter(|call| call.state == CallState::Waiting && call.answer.is_none()) {
            let Some(WaitsFor::Computer { device_id, .. }) = call.waits_for else { continue };
            if account.is_connected(device_id) {
                continue;
            }
            let since = match account.is_off_since(device_id) {
                Ok(since) => since,
                Err(rest) => {
                    let account = account.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(rest).await;
                        account.nudge(id);
                    });
                    continue;
                }
            };
            let name = work.talk.shown.place_on(device_id).map_or("The computer", |place| place.name.as_str());
            let (away, back) = (
                format!("“{name}” is off, or the hub's app isn't open there"),
                "You hear when it's back. Go on with what doesn't need it, and tell the person if something has to wait for it.",
            );
            let why = match call.began_at.is_some_and(|began| began < since) {
                true => format!("{away}. It went away in the middle of this, so there is no result yet. {back}"),
                false => format!("{away}, so nothing was done there. {back}"),
            };
            account.books.leave_behind(call, device_id, &tools::title(&call.call.name, &call.call.input)).await?;
            self.end_call(work, call, &why).await?;
            goes_on = true;
        }
        Ok(goes_on)
    }

    /// Nothing came of a call, for a reason that has nothing to do with it.
    async fn end_call(&self, work: &Work, call: &StoredCall, why: &str) -> Result<()> {
        let extras = Extras::default();
        self.account.books.call_done(call.id, why, true, &extras).await?;
        let result = Some(show::result(&call.call.id, why, true, &extras));
        let (conversation, call) = (work.talk.shown.id, call.call.id.clone());
        self.account.emit(AiEvent::CallDone { conversation, call, result });
        Ok(())
    }

    /// Whoever wants to do something on a computer gets a place there first. Returns whether something changed.
    async fn get_places(&self, work: &Work, calls: &[StoredCall]) -> Result<bool> {
        let is_missing = |call: &&StoredCall| {
            let (is_new, input) = (call.state == CallState::New, &call.call.input);
            is_new
                && is_on_the_computer(call)
                && tools::place_of(&work.talk.shown, input).is_none()
                && self.makes_sense(work, call)
        };
        // One at a time, because the others may be about the same computer.
        let Some(call) = calls.iter().find(is_missing) else { return Ok(false) };
        // Nothing that comes later should begin on another computer in the meantime.
        if calls.iter().take_while(|one| one.id != call.id).any(|one| one.state != CallState::Done && gets_a_place(one))
        {
            return Ok(false);
        }
        let works_on_the_hub = tools::ON_THE_HUB.contains(&&*call.call.name);
        let why = match tools::wanted_computer(work, &call.call.input).await {
            Ok(on) => match self.account.give_folder_for(&work.talk, on, works_on_the_hub).await {
                Ok(_) => return Ok(true),
                Err(why) => why.to_string(),
            },
            Err(Failure(why)) => why,
        };
        self.end_call(work, call, &why).await?;
        Ok(true)
    }

    /// Asks for a permission as soon as it is known to be missing, also for calls whose turn has not come, so that
    /// people can answer everything at once. Nobody has to answer any more once it is not missing, because they allowed
    /// something else for good. Returns whether something changed.
    async fn look_at_question(&self, work: &Work, call: &StoredCall, held: bool) -> Result<bool> {
        let is_open = matches!(call.waits_for, Some(WaitsFor::Approval { .. })) && call.answer.is_none();
        if !(is_open || held && call.state == CallState::New) || !self.makes_sense(work, call) {
            return Ok(false);
        }
        match self.question(work, call).await {
            Ok(None) if is_open => {
                self.account.books.answer_call(call.id, &serde_json::to_value(Answer::AllowOnce)?).await?;
                Ok(true)
            }
            Ok(Some(question)) if !is_open => {
                self.wait_for(work, call, question).await?;
                Ok(true)
            }
            // What is wrong with it is told when its turn has come.
            _ => Ok(false),
        }
    }

    /// Nothing goes on before somebody answers.
    async fn wait(&self, talk: &Talk, run: &Run, calls: &[StoredCall]) -> Result<()> {
        let (account, books) = (&self.account, &self.account.books);
        let waiting = calls.iter().filter_map(|call| call.waits_for.as_ref());
        let mut problem = None;
        let mut away = None;
        let mut question = None;
        // The hub asks whoever manages a child, and the child has nothing to do.
        let mut for_carers = None;
        let mut sign_in = None;
        for waits_for in waiting {
            match waits_for {
                WaitsFor::Computer { device_id, .. } if !account.is_connected(*device_id) => {
                    problem = Some(account.why_away(*device_id).await?);
                    away = Some(*device_id);
                }
                waits_for => {
                    let question = if waits_for.decided_by().is_empty() { &mut question } else { &mut for_carers };
                    *question = question.take().or(waits_for.asks());
                    if let WaitsFor::SignIn(asked) = waits_for {
                        sign_in.get_or_insert(asked);
                    }
                }
            }
        }
        let is_theirs = question.is_some();
        let question = question.or(for_carers);
        // As long as the computer is busy, nobody has to do anything.
        let state = match problem.is_none() && question.is_none() {
            true => ConversationState::Working,
            false => ConversationState::Waiting,
        };
        let is_new = !run.is_waiting();
        if !is_new && talk.shown.state == state && talk.shown.problem == problem {
            return Ok(());
        }
        books.set_run_state(run.id, RunState::Waiting).await?;
        account.show(books.set_state(talk.shown.id, state, problem.as_deref()).await?.shown);
        if let Some(what_for) = problem.as_deref().or(question.as_deref()) {
            account.note(account.work_in(&talk.shown).waiting(what_for)).await;
        }
        if talk.shown.task.is_some() {
            account.emit(AiEvent::SchedulesChanged);
        }
        if talk.source.is_some() {
            handling::may_go_on(account, talk).await?;
        }
        if account.chat().is_some() {
            return Ok(()); // The question is what the AI says next, see `chat`.
        }
        if let Some(call) = calls.iter().find(|call| call.call.name == tools::SUGGEST) {
            return ideas::suggested(account, talk.shown.id, &call.call.input).await;
        }
        if let Some(computer) = away {
            account.waits_long_for(talk.shown.id, computer);
        }
        let for_another = calls.iter().any(|call| call.call.name == tools::ANSWER_FOR);
        let is_seen = account.is_in_view(talk.shown.id) && !for_another;
        // One sign-in is enough for everything that waits for it, so they hear of it once.
        let is_asked = match sign_in.filter(|sign_in| !sign_in.site.is_empty()) {
            Some(sign_in) => {
                let waiting = books.waiting_sign_ins().await?;
                waiting.iter().filter(|call| call.site == sign_in.site).count() > 1
            }
            None => false,
        };
        if let Some(question) = question.as_deref().filter(|_| !is_seen && !is_asked && is_theirs) {
            let is_helper = talk.shown.kind == ConversationKind::Helper;
            let has_a_name = for_another || is_helper || talk.shown.task.is_some();
            let title = match sign_in {
                Some(sign_in) => sign_in.question(),
                None if has_a_name => talk.shown.title.clone(),
                None => "I need an answer from you".into(),
            };
            account.point_to(talk.shown.id, &title, question, true).await?;
        }
        Ok(())
    }

    async fn handle_call(&self, work: &Work, call: &StoredCall, speaks_up: bool) -> Result<()> {
        let books = &self.account.books;
        let (mut pictures, mut changes, mut rules, mut deed, mut allowed) = (vec![], vec![], vec![], None, None);
        let mut changed_in = None;
        let mut record = Record::default();
        let result = match (call.state, &call.waits_for, &call.answer) {
            (CallState::Waiting, Some(waits_for), answer) => {
                let answer = answer.clone().and_then(|answer| serde_json::from_value::<Answer>(answer).ok());
                match (waits_for, answer) {
                    (WaitsFor::Computer { device_id, .. }, _) => {
                        if speaks_up && call.answer.is_none() {
                            self.cancel(call);
                            Err(Failure("The person wrote something before their computer did this.".into()))
                        } else {
                            let result = call.answer.clone().unwrap_or_default();
                            let result: ComputerResult = serde_json::from_value(result)?;
                            // Files on somebody's own computer are as private as it gets, unless the AI has made them here.
                            // On the hub, only the AI puts anything there, and what that is was marked then.
                            if !result.is_all_own && *device_id != THE_HUB {
                                work.mark(Secrecy::Own).await?;
                            }
                            (pictures, changes, rules) = (result.pictures, result.changes, result.rules);
                            changed_in = result.changed_in;
                            let took = call.began_at.map(|began| Timestamp::now().duration_since(began).as_millis());
                            record.milliseconds = took.and_then(|took| took.try_into().ok());
                            if result.failed { Err(Failure(result.output)) } else { Ok(result.output) }
                        }
                    }
                    (
                        WaitsFor::Approval { question, details, code, .. },
                        Some(answer @ (Answer::AllowOnce | Answer::AllowInConversation | Answer::AllowAlways)),
                    ) => {
                        self.remember_permission(work, call, &answer).await?;
                        allowed = Some(tools::cut(&format!("{question}\n{details}\n{code}"), LONGEST_ALLOWED));
                        match self.perform(work, call, true, &mut record).await? {
                            Some(result) => result,
                            None => return Ok(()),
                        }
                    }
                    (WaitsFor::Question { .. }, Some(Answer::Text { text } | Answer::Deny { text }))
                        if call.call.name == tools::ANSWER_FOR =>
                    {
                        let text = if text.trim().is_empty() { "No answer" } else { text.trim() };
                        AnswerFor::take(work, text).await
                    }
                    (WaitsFor::Question { .. }, answer) if call.call.name == tools::SUGGEST => {
                        Ok(ideas::answered(&self.account, work.talk.shown.id, answer.as_ref()).await?.to_owned())
                    }
                    (WaitsFor::Preview { preview, .. }, answer) => {
                        let said = match answer {
                            Some(Answer::AllowOnce) => {
                                deed = Some(work.doer.deed);
                                allowed = Some(tools::title(&call.call.name, &call.call.input));
                                self.apply(work, call).await?
                            }
                            Some(Answer::Deny { text } | Answer::Text { text }) if !text.trim().is_empty() => {
                                let text = text.trim();
                                Ok(format!("Nothing was changed. The person saw the preview and wrote: {text}"))
                            }
                            Some(_) => Ok("Nothing was changed. The person saw the preview and chose Discard.".into()),
                            None => {
                                let text = "Nothing was changed. The person saw the preview and wrote something else, \
                                            see below.";
                                Ok(text.into())
                            }
                        };
                        if preview.is_private() {
                            work.mark(Secrecy::Own).await?;
                        }
                        // They may talk about what they have seen there.
                        said.map(|said| format!("{said}\n{}", consequences(preview, true)).trim_end().to_owned())
                    }
                    (WaitsFor::TakeOver { .. } | WaitsFor::SignIn(_), answer) => {
                        let shown = show::call(&work.talk.shown, call, None, Record::default());
                        self.account.emit(AiEvent::Call { call: shown.clone() });
                        let recorder = Recorder::new(self.account.clone(), shown);
                        let result = match waits_for {
                            WaitsFor::SignIn(sign_in) => recorder.during(VisitSite::end(work, sign_in, answer)).await,
                            _ => recorder.during(BrowserTakeOver::end(work, answer)).await,
                        };
                        record = recorder.finish();
                        result
                    }
                    (WaitsFor::Form { form }, answer) => match self.go_on(work, call, form, answer, &mut record).await?
                    {
                        Some(result) => result,
                        None => return Ok(()),
                    },
                    (WaitsFor::Connect { .. }, Some(Answer::AllowOnce)) => {
                        match self.perform(work, call, true, &mut record).await? {
                            Some(result) => result,
                            None => return Ok(()),
                        }
                    }
                    (_, Some(Answer::Deny { text })) if !text.trim().is_empty() => {
                        Err(Failure(format!("{SAID_NO}: {text}")))
                    }
                    (WaitsFor::Folder { .. }, Some(Answer::Folder { computer })) => {
                        Ok(format!("The person has chosen a folder. {}", tools::got_place(&work.talk, &computer)))
                    }
                    (WaitsFor::Question { .. } | WaitsFor::WhoSees { .. }, Some(Answer::Text { text })) => {
                        Ok(format!("The person answered: {text}"))
                    }
                    (WaitsFor::WhoSees { .. }, Some(Answer::SeenBy { viewers })) => {
                        AskWhoSees::answered(work, viewers).await
                    }
                    (_, Some(Answer::Text { text })) => {
                        Err(Failure(format!("The person did not allow it and wrote: {text}")))
                    }
                    (WaitsFor::Approval { .. }, Some(_)) => {
                        Err(Failure(format!("{SAID_NO}. Do not try to reach the same in another way.")))
                    }
                    (_, _) => {
                        Err(Failure("The person did not answer this but wrote something else, see below.".into()))
                    }
                }
            }
            // A connector that is gone could have done anything.
            (CallState::Started, ..)
                if tools::find(&self.account, &call.call.name)
                    .map_or(is_served(&call.call.name), |it| it.changes()) =>
            {
                let text = "The hub was interrupted while this was running. Check whether it took effect.";
                Err(Failure(text.into()))
            }
            // Perhaps this is what brings the hub down, such as something that takes all of its memory.
            (CallState::Started, ..) if call.starts >= MOST_STARTS => {
                let text = "The hub stopped each time while this was running, so it was not started again. Try another way, \
                            such as a smaller part of it.";
                Err(Failure(text.into()))
            }
            _ => match self.perform(work, call, false, &mut record).await? {
                Some(result) => result,
                None => return Ok(()),
            },
        };
        let mut extras = work.extras_of(&call.call.id);
        let pictures = [pictures, std::mem::take(&mut extras.pictures)].concat();
        if !changes.is_empty() {
            extras.changed_on = place_of(call, &work.talk.shown).map(|place| {
                let other = || other_folder(place, &call.call.name, &call.call.input).map(|other| other.folder);
                let folder = changed_in.or_else(other).unwrap_or_else(|| place.folder.clone());
                Computer { folder, ..place.clone() }
            });
            extras.changes = changes;
        }
        let ran_on = runs_on(&work.talk.shown, call, call.waits_for.as_ref());
        let mut extras = Extras { pictures, rules, ran_on, deed: extras.deed.or(deed), allowed, record, ..extras };
        let (output, failed) = match result {
            Ok(output) => (output, false),
            Err(failure) => (failure.0, true),
        };
        let longest = self.tool(work, call).map_or(LONGEST_RESULT, |tool| tool.longest());
        let cut = tools::cut(&output, work.room(longest).await?);
        if cut != output {
            // People can still read all of it.
            let whole = hidden::text(&output);
            extras.record.whole =
                Some(books.keep(call.conversation, "text/plain; charset=utf-8", whole.as_bytes()).await?);
        }
        books.call_done(call.id, &cut, failed, &extras).await?;
        self.is_over_for_carers(call).await;
        let result = Some(show::result(&call.call.id, &cut, failed, &extras));
        let (conversation, call) = (work.talk.shown.id, call.call.id.clone());
        self.account.emit(AiEvent::CallDone { conversation, call, result });
        Ok(())
    }

    fn computer_is_busy(&self, call: &StoredCall) -> bool {
        matches!(call.waits_for, Some(WaitsFor::Computer { device_id, .. }) if self.account.is_connected(device_id))
    }

    fn makes_sense(&self, work: &Work, call: &StoredCall) -> bool {
        let input = &call.call.input;
        let is_clear = |tool: tools::Found| !tool.changes() || tool.not_known(input).is_none();
        !input.is_string() && self.tool(work, call).is_some_and(is_clear)
    }

    fn tool(&self, work: &Work, call: &StoredCall) -> Option<tools::Found> {
        // The hub itself hands over what somebody was asked, and no model can.
        let is_there = |tool: &tools::Found| {
            tool.name() == tools::ANSWER_FOR || tools::is_offered(&**tool, &self.account, &work.talk)
        };
        tools::find(&self.account, &call.call.name).filter(is_there)
    }

    /// What somebody has to allow first, if anything.
    async fn question(&self, work: &Work, call: &StoredCall) -> std::result::Result<Option<WaitsFor>, Failure> {
        let Some(tool) = self.tool(work, call) else { return Ok(None) };
        let Some(request) = tools::missing_permission(&*tool, work, &call.call.input).await? else { return Ok(None) };
        self.can_be_asked(work)?;
        let decided_by = match request.for_carers {
            Some(area) => match self.account.who_allows(area, &key_of_call(call.id), &request).await? {
                nobody if nobody.is_empty() => return Ok(None),
                names => names,
            },
            None => vec![],
        };
        let look = tool.look(work, &call.call.input).await?.map(Box::new);
        Ok(Some(WaitsFor::Approval {
            question: request.question,
            details: request.details,
            preview: request.preview,
            code: request.code,
            can_always: request.can_always,
            always: request.always,
            can_repeat: !request.keys.is_empty(),
            look,
            decided_by,
        }))
    }

    /// Whether there is somebody here who can allow something.
    fn can_be_asked(&self, work: &Work) -> std::result::Result<(), Failure> {
        let why = if self.account.chat().is_some() && work.talk.shown.kind != ConversationKind::Chat {
            "This needs permission, and nobody can give it here. Do without, or ask in the chat."
        } else if work.is_tidying() {
            "Not everyone who could see this may know what it is about, and nobody can be asked now. Only put it where you \
             write by yourself, with visible_to left out."
        } else if work.is_unasked() {
            "Nobody has asked for this, so nobody is asked to allow it. Do without, or make it a part of what you suggest."
        } else if matches!(self.account.works_for, WorksFor::Home) {
            "This needs someone's permission, and nobody can give it here. Do without, and tell them with notify what is \
             left for them to do."
        } else {
            return Ok(());
        };
        Err(Failure(why.into()))
    }

    /// Shows somebody what a call would do, if it is one of those that they decide about when they have seen it. Returns
    /// whether it did.
    async fn show_preview(
        &self,
        work: &Work,
        call: &StoredCall,
        tool: &dyn tools::Tool,
    ) -> Result<std::result::Result<bool, Failure>> {
        let shown = match tool.preview(work, &call.call.input).await {
            Ok(None) => return Ok(Ok(false)),
            Ok(Some(shown)) => shown,
            Err(failure) => return Ok(Err(failure)),
        };
        if let Err(failure) = self.can_be_asked(work) {
            return Ok(Err(failure));
        }
        if self.account.chat().is_some() {
            let why = "A chat can't show a preview. Use the mode try, say in the chat what it leads to, and ask.";
            return Ok(Err(Failure(why.into())));
        }
        self.account.books.call_shows(call.id, &shown.card, &shown.planned).await?;
        self.account
            .emit(AiEvent::Call { call: show::call(&work.talk.shown, call, Some(shown.card), Record::default()) });
        Ok(Ok(true))
    }

    /// Makes exactly the changes that somebody has seen in a preview.
    async fn apply(&self, work: &Work, call: &StoredCall) -> Result<std::result::Result<String, Failure>> {
        let books = &self.account.books;
        let Some(planned) = books.planned(call.id).await? else {
            return Ok(Err(Failure("There is no preview any more. Nothing was changed.".into())));
        };
        books.call_started(call.id).await?;
        self.account.emit(AiEvent::Call { call: show::call(&work.talk.shown, call, None, Record::default()) });
        let part = self.account.part(&work.talk.shown, tools::title(&call.call.name, &call.call.input));
        self.account.note(Happened { deeds: vec![work.doer.deed], ..part }).await;
        let (applied, touched) = hub_index::watched(work.doer.does(planned.apply(&self.account))).await;
        let saved = saved::by(work, touched).await;
        work.show_with(&call.call.id, |extras| extras.saved = saved);
        let recorded = match applied {
            Ok(Applied::Made(recorded)) => recorded,
            Ok(Applied::Outdated) => {
                let why = "Nothing was changed, because someone has changed the same since you showed the preview. Look at \
                           how it is now, and show a new one.";
                return Ok(Err(Failure(why.into())));
            }
            Err(trouble) => return Ok(Err(trouble.into())),
        };
        if work.is_recorded() {
            work.can_go_back(Back::Rows { place: planned.place, recorded }, vec![]).await?;
            work.did(&tools::title(&call.call.name, &call.call.input)).await?;
        }
        Ok(Ok("The person chose Apply, so all of it is changed now.".into()))
    }

    /// Runs a call. None when it has to wait for somebody.
    async fn perform(
        &self,
        work: &Work,
        call: &StoredCall,
        is_allowed: bool,
        record: &mut Record,
    ) -> Result<Option<std::result::Result<String, Failure>>> {
        let input = &call.call.input;
        // Comes first, because it also counts for what can never work.
        if self.repeats(call) >= MOST_REPEATS {
            return Ok(Some(Err(Failure(STUCK.into()))));
        }
        let Some(tool) = self.tool(work, call) else {
            return Ok(Some(Err(Failure(tools::missing(&call.call.name, &work.talk)))));
        };
        if let Err(failure) = tools::not_json(input) {
            return Ok(Some(Err(failure)));
        }
        let ignored = tool.not_known(input);
        if let Some(problem) = ignored.as_ref().filter(|_| tool.changes()) {
            return Ok(Some(Err(Failure(format!("Nothing was done. {problem}")))));
        }
        if work.is_unasked() {
            let calls = self.account.books.calls(call.conversation).await?;
            let same_step = calls.iter().take_while(|one| one.id != call.id).map(|one| &one.call);
            let replies = self.path().iter().filter_map(|entry| match &entry.body {
                Body::Ai { reply, .. } => Some(reply),
                _ => None,
            });
            let is_now = |one: &&hub_ai::ToolCall| calls.iter().any(|now| now.call.id == one.id);
            let earlier = replies.flat_map(|reply| reply.calls()).filter(|one| !is_now(one));
            let all = earlier.chain(same_step).map(|one| (one.name.as_str(), &one.input));
            if initiative::has_seen_enough(all, (tool.name(), input)) {
                return Ok(Some(Err(Failure(initiative::ENOUGH.into()))));
            }
        }
        // Whoever manages a child decides some things for it, so the yes of the child is not enough there.
        let is_enough = match (tool.care_area(), &self.account.works_for) {
            (Some(area), WorksFor::Person { .. }) => self.account.decide_themselves(area).await?,
            _ => true,
        };
        if !is_allowed || !is_enough {
            match self.question(work, call).await {
                Ok(None) => {}
                Ok(Some(question)) if is_allowed && question.decided_by().is_empty() => {}
                Ok(Some(question)) => {
                    self.wait_for(work, call, question).await?;
                    return Ok(None);
                }
                Err(failure) => return Ok(Some(Err(failure))),
            }
        }
        if let Err(failure) = tools::refused(&*tool, work, input) {
            return Ok(Some(Err(failure)));
        }
        match tool.waits_for(work, input).await {
            Ok(None) => {}
            Ok(Some(waits_for)) => {
                self.wait_for(work, call, waits_for).await?;
                return Ok(None);
            }
            Err(failure) => return Ok(Some(Err(failure))),
        }
        match self.show_preview(work, call, &*tool).await? {
            Ok(false) => {}
            Ok(true) => return Ok(None),
            Err(failure) => return Ok(Some(Err(failure))),
        }
        let result = self.run(work, call, tools::run(&*tool, work, input), record).await?;
        // Looking at something without it does no harm, as long as the AI knows that this is not what it asked for.
        Ok(match (result, ignored) {
            (Some(Ok(text)), Some(problem)) => Some(Ok(format!("[{problem}. It was ignored]\n{text}"))),
            (result, _) => result,
        })
    }

    /// Waits until a call has come to something. None when it has to wait for somebody in the middle.
    async fn run(
        &self,
        work: &Work,
        call: &StoredCall,
        running: impl Future<Output = std::result::Result<Done, Failure>> + Send,
        record: &mut Record,
    ) -> Result<Option<std::result::Result<String, Failure>>> {
        const LONGEST: Duration = Duration::from_secs(15 * 60);
        self.account.books.call_started(call.id).await?;
        let shown = show::call(&work.talk.shown, call, None, Record::default());
        self.account.emit(AiEvent::Call { call: shown.clone() });
        let recorder = Recorder::new(self.account.clone(), shown);
        // Some tools are large, and this is deep inside of the turn already.
        let running = Box::pin(tools::CALL.scope(call.call.id.clone(), or_crashed(running)));
        let result = tokio::time::timeout(LONGEST, recorder.during(running)).await;
        *record = recorder.finish();
        let waits = match result {
            Ok(Ok(Done::Said(text))) => return Ok(Some(Ok(text))),
            Ok(Ok(Done::Waits(waits))) => waits,
            Ok(Err(failure)) => return Ok(Some(Err(failure))),
            Err(_) => return Ok(Some(Err(Failure("This took too long and was stopped".into())))),
        };
        if let Err(failure) = self.can_be_asked(work) {
            return Ok(Some(Err(failure)));
        }
        let kept = match waits.then {
            Some(Then::Kept(kept)) => Some(kept),
            Some(Then::Open(open)) => {
                self.account.open_calls.lock().insert(call.id, open);
                None
            }
            None => None,
        };
        self.account.books.call_stops(call.id, &waits.on, kept.as_ref()).await?;
        self.account
            .emit(AiEvent::Call { call: show::call(&work.talk.shown, call, Some(waits.on), Record::default()) });
        Ok(None)
    }

    /// Tells a connector what somebody has filled in, or that nobody did, so that it can go on.
    async fn go_on(
        &self,
        work: &Work,
        call: &StoredCall,
        form: &Form,
        answer: Option<Answer>,
        record: &mut Record,
    ) -> Result<Option<std::result::Result<String, Failure>>> {
        let open = self.account.open_calls.lock().remove(&call.id).map(Then::Open);
        let then = match open {
            Some(open) => Some(open),
            None => self.account.books.goes_on_with(call.id).await?.map(Then::Kept),
        };
        let tool = self.tool(work, call);
        let (Some(then), Some(tool)) = (then, tool.as_ref().and_then(|tool| tool.served())) else {
            let why =
                format!("{} no longer waits for this answer. Nobody knows whether it did anything.", form.connector);
            return Ok(Some(Err(Failure(why))));
        };
        let (said, wrote) = match answer {
            Some(Answer::Filled { answers }) => (Said::Answered(answers), None),
            Some(Answer::Text { text } | Answer::Deny { text }) if !text.trim().is_empty() => {
                (Said::Declined, Some(text))
            }
            _ => (Said::Declined, None),
        };
        let is_declined = matches!(said, Said::Declined);
        let running = tools::go_on(tool, work, &call.call.input, form, then, &said);
        let result = self.run(work, call, running, record).await?;
        if !is_declined {
            return Ok(result);
        }
        let wrote = wrote.map(|text| format!(" and wrote: {}", text.trim())).unwrap_or_default();
        let about = format!("The person did not fill in what {} asked for{wrote}.", form.connector);
        Ok(result.map(|result| match result {
            Ok(text) => Ok(format!("{about}\n{text}")),
            Err(Failure(why)) => Err(Failure(format!("{about}\n{why}"))),
        }))
    }

    async fn wait_for(&self, work: &Work, call: &StoredCall, waits_for: WaitsFor) -> Result<()> {
        self.account.books.call_waits(call.id, &waits_for).await?;
        self.account.emit(AiEvent::Call {
            call: show::call(&work.talk.shown, call, Some(waits_for.clone()), Record::default()),
        });
        if let WaitsFor::Computer { device_id, in_sandbox } = waits_for
            && let Some(place) = work.talk.shown.place_on(device_id)
        {
            let call = computer_call(&self.account.books, call, work.talk.head, place, in_sandbox).await?;
            self.account.tell_computer(device_id, &ComputerEvent::Call { call });
        }
        Ok(())
    }

    async fn remember_permission(&self, work: &Work, call: &StoredCall, answer: &Answer) -> Result<()> {
        if !matches!(answer, Answer::AllowInConversation | Answer::AllowAlways) {
            return Ok(());
        }
        let Some(tool) = tools::find(&self.account, &call.call.name) else { return Ok(()) };
        if matches!(answer, Answer::AllowAlways) && tool.allow_always(work).unwrap_or_default() {
            return Ok(());
        }
        let request = tools::permission(&*tool, work, &call.call.input).await.ok().flatten();
        let Some(request) = request else { return Ok(()) };
        let counts_for = match answer {
            Answer::AllowInConversation => Some(self.account.books.whole(work.talk.shown.id).await?),
            Answer::AllowAlways if request.can_always => None,
            _ => return Ok(()),
        };
        for key in &request.keys {
            self.account.allow(key, counts_for).await?;
        }
        Ok(())
    }

    /// Whether it was told that it is stuck, several times in a row, and went on anyway.
    fn is_going_in_circles(&self) -> bool {
        let results = self.path().iter().rev().filter_map(|entry| match &entry.body {
            Body::Result { output, .. } => Some(output == STUCK),
            Body::Person { .. } => Some(false),
            _ => None,
        });
        results.take_while(|is_stuck| *is_stuck).count() >= MOST_REPEATS
    }

    /// How often the same call came to the same result right before this one.
    fn repeats(&self, call: &StoredCall) -> usize {
        let mut last_result = None;
        let mut count = 0;
        let mut results: std::collections::HashMap<&str, &str> = Default::default();
        for entry in self.path().iter().rev() {
            match &entry.body {
                Body::Result { call, output, .. } => {
                    results.insert(call, output);
                }
                Body::Ai { reply, .. } => {
                    for earlier in reply.calls().filter(|earlier| earlier.id != call.call.id) {
                        // Having been told so is no other result.
                        let result = results.get(earlier.id.as_str()).copied().filter(|result| *result != STUCK);
                        let same = earlier.name == call.call.name && earlier.input == call.call.input;
                        if !same || (last_result.is_some() && result.is_some() && last_result != result) {
                            return count;
                        }
                        last_result = last_result.or(result);
                        count += 1;
                    }
                }
                Body::Person { .. } | Body::Notice { .. } => return count,
                _ => {}
            }
        }
        count
    }

    /// Whether a child has told the AI about a danger here. Then nothing outside of the chat may say what it is about: the
    /// danger can be somebody who sees the screen.
    fn is_about_danger(&self) -> bool {
        self.path().iter().any(|entry| match &entry.body {
            Body::Ai { reply, .. } => reply.calls().any(|call| call.name == tools::ALERT_PARENTS),
            _ => false,
        })
    }

    /// The beginning of the conversation, to find a title for it.
    fn shortened(&self) -> String {
        let said = self.path().iter().filter_map(|entry| match &entry.body {
            Body::Person { content, .. } => Some(format!("Person: {}", shortened(&text_of(content), 1500))),
            Body::Ai { reply, .. } if !reply.text().is_empty() => {
                Some(format!("Assistant: {}", shortened(&reply.text(), 1500)))
            }
            _ => None,
        });
        said.take(4).collect::<Vec<_>>().join("\n\n")
    }
}

fn is_on_the_computer(call: &StoredCall) -> bool {
    tools::own(&call.call.name).is_some_and(|tool| tool.is_on_the_computer())
}

/// Whether it decides where the conversation works.
fn gets_a_place(call: &StoredCall) -> bool {
    call.call.name == tools::USE_COMPUTER
}

/// Whether it does something there or decides where that is, so that the order matters.
fn is_about_the_computer(call: &StoredCall) -> bool {
    is_on_the_computer(call) || gets_a_place(call)
}

/// Where a call happens or has happened.
fn place_of<'a>(call: &StoredCall, talk: &'a Conversation) -> Option<&'a Computer> {
    match call.waits_for {
        Some(WaitsFor::Computer { device_id, .. }) => talk.place_on(device_id),
        _ => None,
    }
}

/// The same for people, also while somebody has to allow it first. Nothing for what the hub does.
pub fn runs_on(talk: &Conversation, call: &StoredCall, waits_for: Option<&WaitsFor>) -> Option<RunsOn> {
    let (place, in_sandbox) = match waits_for {
        Some(WaitsFor::Computer { device_id, in_sandbox }) => (talk.place_on(*device_id), *in_sandbox),
        _ if is_on_the_computer(call) => (tools::place_of(talk, &call.call.input), false),
        _ => return None,
    };
    place.map(|place| RunsOn { device_id: place.device_id, name: place.name.clone(), in_sandbox })
}

/// The title of a notification.
fn about_a_problem(title: &str) -> String {
    match title {
        "" => "The assistant ran into a problem".into(),
        title => format!("Problem with “{title}”"),
    }
}

/// How long to wait after so many failures in a row, if waiting may help and perhaps as long as the provider said. None
/// when it gives up.
fn next_try(failures: i32, pause: Option<Option<Duration>>, is_awaited: bool, in_a_chat: bool) -> Option<Duration> {
    // What somebody has asked for goes on as soon as it can, also if that takes most of a day. In a chat between people,
    // an answer would come too late by then. Whoever has to do something first, such as pay, hears of it at once.
    let (patience, longest) = match pause {
        None if is_awaited => (0, 0),
        _ if is_awaited && in_a_chat => (A_FEW_MINUTES, 7),
        _ if is_awaited => (300, 7),
        _ => (60, 9),
    };
    let pause = match pause {
        None => Duration::from_secs(30 * 60),
        Some(wish) => wish.unwrap_or(Duration::from_secs(2 << failures.clamp(0, longest))),
    };
    (failures < patience).then(|| pause.clamp(Duration::from_secs(1), Duration::from_secs(60 * 60)))
}

/// A mistake in one tool is no reason to give up everything else.
async fn or_crashed<T>(
    running: impl Future<Output = std::result::Result<T, Failure>>,
) -> std::result::Result<T, Failure> {
    const CRASHED: &str = "This tool crashed, which is a mistake in the hub and not in what you asked for. Check whether \
                           anything was changed, and try another way.";
    AssertUnwindSafe(running).catch_unwind().await.unwrap_or_else(|_| Err(Failure(CRASHED.into())))
}

/// Which calls have to wait for earlier ones. What changes something runs alone in its place, and whatever the model wrote
/// after it sees the change, also if somebody has to allow it first. Different computers don't wait for each other. Each
/// keeps the order of what it has been given by itself, but it does not know of a change that still needs a yes.
fn held(calls: &[StoredCall], talk: &Conversation, changes: impl Fn(&StoredCall) -> bool) -> Vec<bool> {
    let on = |call: &StoredCall| {
        tools::places_of(talk, &call.call.name, &call.call.input).map(|place| place.device_id).collect::<Vec<_>>()
    };
    let is_same_place =
        |one: &StoredCall, other: &StoredCall| match (is_on_the_computer(one), is_on_the_computer(other)) {
            (true, true) => {
                let (one, other) = (on(one), on(other));
                one.iter().any(|place| other.contains(place)) || one == other
            }
            _ => is_about_the_computer(one) == is_about_the_computer(other),
        };
    let is_ahead = |earlier: &StoredCall, call: &StoredCall| {
        // An answer in words can take days, and changes nothing that others look at. Who can see something has to be clear
        // before it is saved.
        let is_given = match earlier.waits_for {
            Some(WaitsFor::Computer { .. }) => !tools::own(&call.call.name).is_some_and(|tool| tool.is_with_the_hub()),
            Some(WaitsFor::Question { .. }) => true,
            _ => false,
        };
        let is_open = earlier.state != CallState::Done && !is_given;
        is_open && is_same_place(earlier, call) && (changes(earlier) || changes(call))
    };
    let is_held = |(at, call): (usize, &StoredCall)| calls[..at].iter().any(|earlier| is_ahead(earlier, call));
    calls.iter().enumerate().map(is_held).collect()
}

/// `head` is the end of the conversation, which is the answer with the calls until all of them are done.
pub async fn computer_call(
    books: &Books,
    call: &StoredCall,
    head: Option<Uuid>,
    place: &Computer,
    in_sandbox: bool,
) -> sqlx::Result<ComputerCall> {
    let mut input = call.call.input.clone();
    let others = match in_sandbox && place.device_id != THE_HUB {
        true => other_folder::for_sandbox(books, call.conversation, place, &input).await?,
        false => vec![],
    };
    let elsewhere = other_folder(place, &call.call.name, &input).map(|there| {
        input["path"] = there.path.into();
        there.folder
    });
    // What goes on in the background, such as a server, has to be there at once.
    let is_awaited = call.call.name == "run_command" && input["background"] != true;
    let heavy = input["command"].as_str().filter(|_| is_awaited).and_then(tools::heavy);
    Ok(ComputerCall {
        id: call.id,
        conversation: call.conversation,
        call: call.call.id.clone(),
        answer: head.unwrap_or_default(),
        folder: place.folder.clone(),
        in_sandbox,
        elsewhere,
        others,
        heavy,
        name: call.call.name.clone(),
        input,
    })
}

/// How people hear that something the owner allows is used up.
struct Limit {
    problem: &'static str,
    title: &'static str,
    text: &'static str,
}

const DAY: Limit = Limit {
    problem: "Paused until tomorrow: the daily limit for tasks is used up",
    title: "The daily limit for tasks is used up",
    text: "Tasks continue tomorrow. An administrator can raise the limit in the AI settings. You can still chat.",
};

const MONTH: Limit = Limit {
    problem: LIMIT_REACHED,
    title: LIMIT_REACHED,
    text: "The assistant is paused until next month, or until an administrator raises the limit in Settings › AI models.",
};

/// What a day's limit counts. Providers charge about a tenth for what they remembered.
fn spent(usage: Usage) -> i64 {
    let read = usage.input.saturating_sub(usage.cached) + usage.cached / 10;
    (read + usage.output).try_into().unwrap_or(i64::MAX)
}

fn provisional_title(text: &str) -> String {
    shortened(text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default(), 60)
}

const NAMES_IT: &str = "\
You name conversations. Answer with a title of two to six words that says plainly what it is about, such as “Dentist \
appointment for Leo”, without quotes, a colon or a full stop. Write it in the language they wrote in: an English message \
gets an English title, whatever the names in it.";

/// `said` is what the person began with, and `beginning` the same with the answer.
async fn find_title(account: Arc<Account>, id: Uuid, said: String, beginning: String) {
    let Ok(Some(talk)) = account.books.talk(id).await else { return };
    let Ok(line) = account.small_line(&talk.shown).await else { return };
    let question = format!("<conversation>\n{beginning}\n</conversation>\n\nWrite its title.");
    let occasion = account.part_of(&talk.shown, "Named a chat");
    // Better no title than one that tells others what a child has only told the AI.
    let Ok(is_for_a_child) = account.is_for_a_child().await else { return };
    if is_for_a_child {
        let (system, asks) = children::is_it_private(&said);
        let answer = account.hub.few_words(&line, "whether a title is private", &occasion, system, asks).await;
        if !matches!(answer.as_deref(), Ok("open")) {
            return;
        }
    }
    let title = match account.hub.few_words(&line, "title", &occasion, NAMES_IT, Message::user(question)).await {
        Ok(title) => title,
        Err(error) => return tracing::debug!("No title for a conversation: {error}"),
    };
    let title = title.lines().last().unwrap_or_default().trim_matches(['"', '“', '”', '*', '#', ' ', '.']);
    let title = title.strip_prefix("Title:").unwrap_or(title).trim_matches(['"', '“', '”', '*', ' ']).to_owned();
    if title.is_empty() || title.chars().count() > 80 {
        return;
    }
    call_it(&account, id, &title).await;
}

/// Gives a conversation a title, unless somebody has chosen one.
pub async fn call_it(account: &Account, id: Uuid, title: &str) {
    let changed = sqlx::query("update conversations set title = $2 where id = $1 and not title_by_person")
        .bind(id)
        .bind(title)
        .execute(&account.books.pool)
        .await;
    if changed.is_ok()
        && let Ok(Some(talk)) = account.books.talk(id).await
    {
        account.note_title(&talk.shown).await;
        account.changed(CONVERSATIONS, id);
        account.show(talk.shown);
    }
}
/// Gives calls another id if there was one with the same before. Some programs that run models begin to count anew with
/// each answer, and then nobody could say which result belongs to which call.
fn tell_apart<'a>(path: impl IntoIterator<Item = &'a Entry>, reply: &mut Reply) {
    let earlier = path.into_iter().filter_map(|entry| match &entry.body {
        Body::Ai { reply, .. } => Some(reply.calls().map(|call| call.id.clone())),
        _ => None,
    });
    let mut taken: HashSet<String> = earlier.flatten().collect();
    for part in &mut reply.parts {
        let Part::Call(call) = part else { continue };
        if taken.insert(call.id.clone()) {
            continue;
        }
        let id = format!("call_{}", Uuid::now_v7().simple());
        let originals = reply.original.iter_mut().flat_map(|original| &mut original.content);
        for original in originals.filter(|original| original["id"] == *call.id) {
            original["id"] = id.clone().into();
        }
        taken.insert(id.clone());
        call.id = id;
    }
}

/// Brings calls into the form that their tools ask for, where it is clear what they mean. The original stays the way the
/// model wrote it.
fn understand(request: &Request<'_>, reply: &mut Reply) {
    for part in &mut reply.parts {
        let Part::Call(call) = part else { continue };
        let plain = |name: &str| name.rsplit('.').next().unwrap_or(name).trim().replace('-', "_").to_lowercase();
        let is_named = |name: &str| request.tools.iter().any(|tool| tool.name == name);
        if !is_named(&call.name)
            && let Some(meant) = request.tools.iter().find(|tool| plain(&tool.name) == plain(&call.name))
        {
            call.name = meant.name.clone();
        }
        if let Some(tool) = request.tools.iter().find(|tool| tool.name == call.name) {
            tools::fit(&mut call.input, &tool.input);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_tool_that_crashes_only_fails() {
        let crashes = async { if true { panic!("on purpose") } else { Ok(()) } };
        assert!(or_crashed(crashes).await.unwrap_err().0.contains("crashed"));
        assert_eq!(or_crashed(async { Ok(7) }).await.ok(), Some(7));
    }

    #[test]
    fn it_waits_for_a_provider_as_long_as_that_is_of_use() {
        let secs = Duration::from_secs;
        // How long it waits in all, with the longest pause.
        let waits = |pause, is_awaited, in_a_chat| {
            let pauses: Vec<_> = (0..).map_while(|failures| next_try(failures, pause, is_awaited, in_a_chat)).collect();
            (pauses.iter().sum::<Duration>().as_secs() / 60, pauses.into_iter().max().unwrap_or_default())
        };
        let (awaited, longest) = waits(Some(None), true, false);
        assert!((12 * 60..24 * 60).contains(&awaited) && longest <= secs(5 * 60), "{awaited} {longest:?}");
        assert_eq!(waits(Some(None), true, true), (4, secs(128)));
        assert!(waits(Some(None), false, false).0 > 12 * 60);
        // Somebody has to pay first.
        assert_eq!(waits(None, true, false).0, 0);
        assert_eq!(next_try(0, None, false, false), Some(secs(30 * 60)));
        // As long as the provider says, but never for days.
        assert_eq!(next_try(3, Some(Some(secs(20))), true, false), Some(secs(20)));
        assert_eq!(next_try(3, Some(Some(secs(1 << 30))), true, false), Some(secs(60 * 60)));
    }

    #[test]
    fn a_database_that_is_away_is_told_from_a_mistake() {
        let away = [
            anyhow::Error::from(sqlx::Error::PoolTimedOut),
            HomeError::from(sqlx::Error::PoolTimedOut).into(),
            anyhow::Error::from(sqlx::Error::Io(std::io::ErrorKind::ConnectionReset.into())).context("on the way"),
        ];
        assert!(away.iter().all(is_without_database));
        assert!(!is_without_database(&sqlx::Error::RowNotFound.into()) && !is_without_database(&anyhow::anyhow!("no")));
    }
}
