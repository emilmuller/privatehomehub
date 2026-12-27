//! Pieces of an answer that people can use: a chart, a list to tick off, an event, a form, a few choices.
//!
//! A piece is a small screen inside of the conversation, see `hub-screens`. Its program stays in the conversation as the
//! input of the call that made it, and runs again whenever somebody looks, so what it shows is always what is so now.

use std::{collections::HashMap, sync::Arc};

use hub_protocol::{
    Audience,
    ai::ConversationKind,
    plan::PLAN,
    screens::{Keep, Look, Touch},
};
use hub_screens::{Acting, Ran, Reach, Task, Viewer, outline};
use jiff::tz::TimeZone;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use super::{
    AnswerFor, Exactly, Failure, Job, Output, Place, REPORT, Request, SUGGEST, Spot, Work, cut, element, screen,
    sharing,
};
use crate::{
    account::Account,
    books::{Body, Entry, Talk},
    presses::{self, Presses, Whose},
    secrecy::Secrecy,
};

/// What the AI hears when there is nothing left to say. The hub does not ask it again then.
const COMPLETE: &str = "It is in the conversation now. This was the end of your answer.";

#[derive(Deserialize, JsonSchema)]
pub struct ShowInput {
    /// What the piece does not say, in a sentence or two of Markdown that stand above it: "Yes, it is under warranty until
    /// 14 March 2028." People read it as you write it. What you say before a call instead can get lost.
    #[serde(default)]
    #[expect(dead_code, reason = "The conversation takes it from the call while it is still being written")]
    answer: Option<String>,
    /// What it shows, in a few words for people.
    title: String,
    /// The database that sql works with. Leave it out if it needs none. Every other one can also read home with family_sql.
    #[serde(default)]
    place: Option<Place>,
    /// JavaScript that calls the functions above. Data alone shows nothing.
    code: String,
    /// True if your answer ends here, which it usually does. Then everything that you have to say is in `answer`.
    last: bool,
}

impl ShowInput {
    fn place(&self) -> Place {
        self.place.clone().unwrap_or(Place::Home)
    }
}

/// The name of the tool.
pub const SHOW: &str = "show";

/// The field with what the AI says.
pub const ANSWER: &str = "answer";

pub struct Show;

impl Job for Show {
    type Input = ShowInput;
    const NAME: &'static str = SHOW;
    const ABOUT: &'static str = include_str!("piece.md");

    fn title(input: &Self::Input) -> String {
        input.title.clone()
    }

    /// Only where people see it. Helpers report to the AI.
    fn is_offered(talk: &Talk) -> bool {
        matches!(talk.shown.kind, ConversationKind::Chat | ConversationKind::Task)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        // Looking changes nothing. A press could carry something private into the home, whatever the button says.
        let place = input.place().there(&work.account).await?;
        let mut there: Vec<Spot> =
            acting(&work.account, place, &input.code).await?.into_iter().map(|one| one.audience.into()).collect();
        if input.code.contains("actions") {
            there.push(place.into());
        }
        there.dedup();
        if there.is_empty() {
            return Ok(None);
        }
        let question = |who: &str| format!("Let “{}” change data that {who} can see?", input.title);
        let details = "It only changes data when someone uses it.".into();
        sharing(work, &there, question, Exactly { details, code: input.code.clone(), ..Exactly::default() }).await
    }

    /// What it would be, so that somebody sees more than its program before they say yes.
    async fn look(work: &Work, input: &Self::Input) -> Result<Option<Look>, Failure> {
        let place = input.place().there(&work.account).await?;
        Ok(made(work, place, input).await?.looks.into_iter().next())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let place = input.place().there(account).await?;
        // Whoever had something against it has said so by now.
        let elements = acting(account, place, &input.code).await?.into_iter().map(|one| one.version).collect();
        work.show(|extras| extras.elements = elements);
        let mut ran = made(work, place, &input).await?;
        if !ran.brings.page {
            return Err(Failure("It needs a view. Additions and rules belong into save_screen".into()));
        }
        if let Some(look) = ran.looks.first() {
            // Nobody should see something that does nothing.
            let eyes = element::eyes(work, look).await;
            ran.doubts.extend(account.hub.programs.mistakes(look, &eyes).await);
        }
        if ran.doubts.is_empty() && input.last {
            return Ok(Output::new(COMPLETE, place));
        }
        let look = ran.looks.first().map(outline).unwrap_or_default();
        let mut text = format!("It is in the conversation now:\n{look}");
        if !ran.doubts.is_empty() {
            text = format!(
                "It was not shown, because something is wrong:\n- {}\n\nWhat it would show:\n{look}",
                ran.doubts.join("\n- ")
            );
            return Err(Failure(text));
        }
        Ok(Output::new(text, place))
    }
}

/// Runs the program of a piece, without anything happening that it does when somebody presses something.
async fn made(work: &Work, place: Audience, input: &ShowInput) -> Result<Ran, Failure> {
    let account = &work.account;
    // Also what goes wrong can tell something.
    work.mark(place.into()).await?;
    let home = account.space(place).await?.home;
    let uses = Presses::here(work, &input.title);
    let reach = Reach { uses: Some(&uses), ..screen::reach_here(account, place, &home) };
    let viewer = screen::viewer(account).await?;
    Ok(hub_screens::run(reach, &input.code, &viewer, Map::new(), Task::Try(vec![])).await?)
}

/// The elements in a piece that save something where others than those in the conversation see it.
async fn acting(account: &Account, place: Audience, code: &str) -> Result<Vec<Acting>, Failure> {
    let home = account.space(place).await?.home;
    let reach = screen::reach_here(account, place, &home);
    let mut all = hub_screens::acting_in(reach, code).await?;
    all.retain(|one| one.audience != reach.knows);
    Ok(all)
}

/// What somebody has picked, ticked or set in a piece is kept under this name, next to what the programs in it keep.
const ITSELF: &str = "";

/// The AI hears what was picked in so many of the latest pieces, and so many letters of each.
const MOST_PICKED: usize = 8;
const LONGEST_PICKED: usize = 2_000;

/// How somebody left a piece, by everything that is kept for it. None if they have changed nothing.
fn left_in(kept: &HashMap<String, String>) -> Option<Map<String, Value>> {
    let left: Map<String, Value> = serde_json::from_str(kept.get(ITSELF)?).ok()?;
    (!left.is_empty()).then_some(left)
}

/// Runs a piece for whoever looks at the conversation it is in, by its call. In a chat, `by` is the account of the person who
/// does. `allowed` are the versions of elements that may save what the piece hands them.
pub async fn touch(
    account: &Arc<Account>,
    (talk, call, input): (Uuid, &str, &Value),
    allowed: &[Uuid],
    touch: Touch,
    by: Option<Arc<Account>>,
) -> Result<Option<Look>, hub_screens::ScreenError> {
    let Ok(input) = ShowInput::deserialize(input) else { return Ok(None) };
    let broken = |failure: Failure| hub_screens::ScreenError::Broken(failure.0);
    let place = input.place().there(account).await.map_err(broken)?;
    let home = account.space(place).await?.home;
    let mut viewer: Viewer = screen::viewer(by.as_ref().unwrap_or(account)).await.map_err(broken)?;
    // Everyone in a chat plays their own game.
    let keeps = if by.is_some() { format!("{call} {}", viewer.id) } else { call.to_owned() };
    if let Some(keep) = touch.keep {
        hub_screens::is_short_enough(&keep)?;
        account.books.keep_for_program(&keeps, &keep).await?;
        return Ok(Some(Look::default()));
    }
    let reach = screen::reach_here(account, place, &home);
    if let Some(element) = touch.always
        && let Some(words) = hub_screens::sharing(reach, element, &input.title).await?
    {
        account.allow(&hub_screens::permission(call, element, &words), None).await?;
    }
    if let Some(zone) = touch.time_zone.and_then(|zone| TimeZone::get(&zone).ok()) {
        viewer.zone = zone;
    }
    let whose = if account.chat().is_some() { Whose::InAChat } else { Whose::Theirs };
    let on =
        presses::Place { on: call.into(), name: input.title.clone(), whose, is_preview: false, agreed: touch.agreed };
    let uses = match whose {
        Whose::Theirs => Presses::new(account.clone(), account.books.talk(talk).await?, on),
        // They do it with their own account, and nobody in the chat has to hear of it.
        _ => Presses::new(by.unwrap_or_else(|| account.clone()), None, on),
    };
    let reach = Reach { uses: Some(&uses), ..reach };
    let kept = account.books.kept_by_programs(&keeps).await?;
    let left = if touch.resumes { left_in(&kept) } else { None };
    let picks = touch.picks || touch.act.is_some();
    let task = touch.act.map_or(Task::Look, Task::Act);
    let mut ran = match left {
        // What they left it with may be gone by now, such as a list that they had open. Then it begins anew.
        Some(left) => match hub_screens::run(reach, &input.code, &viewer, left, Task::Look).await {
            Err(hub_screens::ScreenError::Broken(_)) => {
                hub_screens::run(reach, &input.code, &viewer, Map::new(), task).await?
            }
            ran => ran?,
        },
        None => hub_screens::run(reach, &input.code, &viewer, touch.state, task).await?,
    };
    if ran.asks
        && let Some(look) = ran.looks.last_mut()
    {
        let keys = account.books.allowed_beginning_with(&hub_screens::permissions_on(call)).await?;
        look.may_share = allowed.iter().copied().chain(hub_screens::allowed_elements(&keys)).collect();
    }
    let mut look = ran.looks.pop();
    if let Some(look) = look.as_ref().filter(|look| picks && look.asks.is_none()) {
        let keep = Keep { program: ITSELF.into(), value: Value::Object(look.state.clone()).to_string() };
        if kept.get(ITSELF) != Some(&keep.value) && hub_screens::is_short_enough(&keep).is_ok() {
            account.books.keep_for_program(&keeps, &keep).await?;
        }
    }
    if let Some(look) = &mut look
        && hub_screens::has_programs(look)
    {
        hub_screens::hand_back(look, kept);
        account.hub.programs.bring_libraries(look).await;
    }
    Ok(look)
}

/// What the person has picked, ticked or set in the pieces on this path, so that the AI knows it when the conversation goes
/// on. The latest one counts if several have the same title.
pub async fn picked(account: &Account, secrecy: &Secrecy, path: &[Entry]) -> anyhow::Result<Vec<(String, String)>> {
    if account.chat().is_some() {
        // Everyone in it has their own, and it is not for the others.
        return Ok(vec![]);
    }
    let shown = path.iter().rev().filter_map(|entry| match &entry.body {
        Body::Ai { reply, .. } => Some(reply.calls().filter(|call| call.name == SHOW)),
        _ => None,
    });
    // What an action has looked up for them can be private, although the conversation is not.
    let is_known = |code: &str| *secrecy == Secrecy::Own || !code.contains("use(");
    let shown = shown.flatten().filter(|call| call.input["code"].as_str().is_some_and(is_known));
    let shown: Vec<_> = shown.take(MOST_PICKED).collect();
    if shown.is_empty() {
        return Ok(vec![]);
    }
    let calls: Vec<_> = shown.iter().map(|call| &*call.id).collect();
    let kept = account.books.kept_in(&calls, ITSELF).await?;
    let mut topics: Vec<(String, String)> = Vec::new();
    for call in shown {
        let Some(state) = kept.get(&call.id) else { continue };
        let topic = format!("What they picked in “{}”", title(SHOW, &call.input).unwrap_or_default());
        if topics.iter().all(|(known, _)| *known != topic) {
            topics.push((topic, format!("Its `state` is {} now.", cut(state, LONGEST_PICKED))));
        }
    }
    Ok(topics)
}

/// What the AI says with a call, which stands above what it shows.
pub fn words<'a>(name: &str, input: &'a Value) -> Option<&'a str> {
    let words = if name == Show::NAME { input[ANSWER].as_str() } else { None };
    words.map(str::trim).filter(|words| !words.is_empty())
}

/// Whether the AI ended its answer with a piece, or an answer is on its way to whoever wanted it, so that there is nothing
/// to ask the model.
pub fn is_end(path: &[Entry]) -> bool {
    let mut ended = false;
    for entry in path.iter().rev() {
        match &entry.body {
            Body::Result { output, failed: false, .. } if output == COMPLETE => ended = true,
            Body::Result { name, output, failed: false, .. } if AnswerFor::is_passed_on(name, output) => ended = true,
            // What comes after them is a letter.
            Body::Result { name, failed: false, .. } if [SUGGEST, REPORT].contains(&&**name) => ended = true,
            // With the last step, everything is said as well.
            Body::Result { name, failed: false, .. } if name == PLAN => {}
            // Something else was looked up or went wrong at the same time.
            Body::Result { .. } | Body::Person { .. } | Body::Notice { .. } => return false,
            Body::Ai { .. } => return ended,
            Body::Setup { .. } | Body::Background { .. } | Body::Summary { .. } | Body::Pause { .. } => {}
        }
    }
    false
}

/// Whether the AI has said in its last step that its answer ends with a piece. If something else ran at the same time, it
/// still gets to see what came of that, but it may have nothing to add.
pub fn has_ended(path: &[Entry]) -> bool {
    let since = path.iter().rev().take_while(|entry| match &entry.body {
        Body::Person { .. } | Body::Notice { .. } => false,
        Body::Ai { reply, .. } => reply.is_empty(),
        _ => true,
    });
    since
        .into_iter()
        .any(|entry| matches!(&entry.body, Body::Result { output, failed: false, .. } if output == COMPLETE))
}

/// What a call shows, in words, for search and for whoever cannot see it.
pub fn title<'a>(name: &str, input: &'a Value) -> Option<&'a str> {
    if name == Show::NAME { input["title"].as_str() } else { None }
}
