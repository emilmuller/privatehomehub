//! Does what people do in the app, see [`deeds`].

use hub_protocol::{Audience, ai::Area, notices::Thing};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{
    Exactly, Failure, Job, Output, Request, Sent, Work,
    consent::{self, Plan},
    cut,
    given::in_words,
    place::{Place, Spot},
};
use crate::{
    account::WorksFor,
    deeds::{self, Deed, Effect, HubRequest, SEEN_BY, Tells},
    secrecy::Secrecy,
};

const LONGEST_ANSWER: usize = 24_000;
/// The deed that ticks off a task, and the one that knows which tasks are about something.
const TICK: &str = "to_dos.tick";
const TASKS_OF: &str = "to_dos.list";

#[derive(Deserialize, JsonSchema)]
pub struct UseHubInput {
    /// What you do, in a few words of the person's language, such as: adding Leo's football calendar. They see it.
    what: String,
    /// One of the names in the list.
    action: String,
    /// What the action takes, by name.
    #[serde(default)]
    input: Map<String, Value>,
}

fn deed(input: &UseHubInput) -> Result<&'static Deed, Failure> {
    let found = deeds::find(&input.action);
    let deed =
        found.ok_or_else(|| Failure(format!("There is no action called {}. Take one from the list", input.action)))?;
    deed.check(&input.input).map_err(Failure)?;
    Ok(deed)
}

/// One of the [`deeds::PARTS`].
pub struct Use<const PART: usize>;

impl<const PART: usize> Job for Use<PART> {
    type Input = UseHubInput;
    const NAME: &'static str = deeds::PARTS[PART].tool;
    const ABOUT: &'static str = "";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Plans);

    fn is_lasting(input: &Self::Input) -> bool {
        deeds::find(&input.action).is_some_and(Deed::is_lasting)
    }

    fn cannot_undo(_: &Work, input: &Self::Input) -> Option<String> {
        let deed = deeds::find(&input.action)?;
        match deed.effect {
            _ if deed.is_harmless || deed.only_adds(&input.input) => None,
            Effect::Final => Some(format!("The hub cannot undo {}", deed.name)),
            _ => Some(format!("{} changes what is there already", deed.name)),
        }
    }

    fn about() -> String {
        let part = &deeds::PARTS[PART];
        format!(
            "Does what people do in the app with {}, by the same rules. Use it instead of SQL. Ids come from other \
             actions, the databases or the calendar. Take back those with (undo) with changes.undo, for 30 days.\n{}",
            part.about,
            part.list()
        )
    }

    fn title(input: &Self::Input) -> String {
        input.what.clone()
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let deed = deed(input)?;
        let account = &work.account;
        let to = audience(work, &input.input).await?.map(|(_, spot)| spot);
        let told = match &to {
            Some(to) => Some(to.clone()),
            None => told(work, deed, &input.input).await?,
        };
        // Whether it asks in any case, or only if nobody wanted it.
        let is_sure = match (deed.effect, &told) {
            (Effect::Looks | Effect::Mine, _) => return Ok(None),
            // They see something that is there already and was not for them.
            (Effect::Shared, Some(told)) => !told.may_know(account, &so_far(work, deed, &input.input).await?),
            (Effect::Shared, None) => work.is_private(),
            (Effect::Final, _) => true,
        };
        let what = input.what.trim_end_matches(['.', '?', '!']);
        let seen_by = match &told {
            Some(told) => Some(told.who(account).await?),
            None => None,
        };
        let question = match &seen_by {
            Some(who) if to.is_some() && deed.effect == Effect::Shared => format!("Share this with {who}? {what}"),
            _ => format!("{what}?"),
        };
        let Exactly { details, code, .. } = exactly(work, deed, &input.input, seen_by).await?;
        if !is_sure {
            let knows_more = told.as_ref().is_some_and(|told| !told.may_know(account, &work.secrecy()));
            let is_news = |told: &Spot| knows_more || !told.may_know(account, &consent::of_the_talk(account));
            let Some(told) = told.filter(is_news) else { return Ok(None) };
            let (who, what) = (told.who(account).await?, format!("{question}\n{details}\n{code}"));
            let plan = Plan { who: &who, what: &what, already_there: "", is_question: false, knows_more };
            if consent::is_wanted(work, &[told], &plan).await? {
                return Ok(None);
            }
        }
        // Whoever says yes to showing something to one person has not said yes to showing it to everyone.
        let to = to.map(|to| match to {
            Spot::There(audience) => audience.to_string(),
            new @ Spot::New(_) => new.key(account),
        });
        let key = ["hub", deed.name].into_iter().chain(to.as_deref()).collect::<Vec<_>>().join(":");
        // Whoever finds an open browser should find no yes there that still counts and lets somebody in.
        let keys = if deed.is_lasting() { vec![] } else { vec![key] };
        Ok(Some(Request { keys, question, details, code, ..Request::default() }))
    }

    /// Other homes keep copies of what they get to see.
    async fn sent(_: &Work, input: &Self::Input) -> Result<Vec<Sent>, Failure> {
        let deed = deed(input)?;
        let is_about_homes = deed.name.starts_with("homes.");
        let names_homes = input.input.get("homes").and_then(Value::as_array).is_some_and(|homes| !homes.is_empty());
        let is_sent = deed.effect != Effect::Looks && (is_about_homes || names_homes);
        let sent = || Sent { to: "Connected homes".into(), what: input.what.clone() };
        Ok(if is_sent { vec![sent()] } else { vec![] })
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let deed = deed(&input)?;
        let (answer, secrecy) = answer(work, deed, input.input).await?;
        let text = if answer.is_null() && deed.effect != Effect::Looks { "Done.".into() } else { answer.to_string() };
        Ok(Output::new(cut(&text, LONGEST_ANSWER), secrecy))
    }
}

/// Does it, and returns what the hub answers with who may know that.
pub async fn answer(work: &Work, deed: &Deed, mut input: Map<String, Value>) -> Result<(Value, Secrecy), Failure> {
    deed.check(&input).map_err(Failure)?;
    if let Some((name, spot)) = audience(work, &input).await? {
        input.insert(name.into(), spot.made(&work.account).await?.to_string().into());
    }
    let WorksFor::Person { user, .. } = &work.account.works_for else { return Err(Failure("Not here".into())) };
    let zone = work.account.time_zone().await?;
    if let Some(path) = deed.onto {
        let now = look(work, deed, path, &input).await?.ok_or("There is no such thing")?;
        let Value::Object(now) = now else { return Err(did_not_work(&now)) };
        input = now.into_iter().chain(input).collect();
    }
    let request = deed.request(input, &zone).map_err(Failure)?;
    let hands = work.account.hub.hands().ok_or_else(|| Failure("The hub is still starting".into()))?;
    let (status, answer) = hands.ask(*user, request).await?;
    if !(200..300).contains(&status) {
        return Err(did_not_work(&answer));
    }
    let secrecy = match deed.private {
        true if deed.says_who => known_to(&answer),
        private => private.into(),
    };
    Ok((deed.shorten.map_or_else(|| answer.clone(), |shorten| shorten(answer.clone())), secrecy))
}

/// What it would do, in the words of the hub, for whoever has to say yes.
pub async fn described(work: &Work, deed: &Deed, input: &Map<String, Value>) -> Result<Exactly, Failure> {
    deed.check(input).map_err(Failure)?;
    let seen_by = match audience(work, input).await? {
        Some((_, spot)) => Some(spot),
        None => told(work, deed, input).await?,
    };
    let seen_by = match seen_by {
        Some(spot) => Some(spot.who(&work.account).await?),
        None => None,
    };
    exactly(work, deed, input, seen_by).await
}

/// Whether this needs no yes although something that came in is the reason. That is so if it changes nothing that anybody
/// would want to undo, if it only adds something, or if it ticks off what there was to do because of just that. The deed
/// itself has asked before if others would see it, but only if the hub knows who does.
pub async fn goes_on(work: &Work, input: &Value, came: Option<&Thing>) -> Result<bool, Failure> {
    let input = UseHubInput::deserialize(input)?;
    let deed = deed(&input)?;
    if deed.is_harmless {
        return Ok(true);
    }
    let is_small = deed.only_adds(&input.input) || is_done_with(work, deed, &input.input, came).await?;
    Ok(is_small && (audience(work, &input.input).await?.is_some() || told(work, deed, &input.input).await?.is_some()))
}

/// Whether this ticks off something that there is to do because of what came in. The hub knows which tasks those are, and
/// what came in has no say in it.
async fn is_done_with(
    work: &Work,
    deed: &Deed,
    input: &Map<String, Value>,
    came: Option<&Thing>,
) -> Result<bool, Failure> {
    let Some(came) = came.filter(|_| deed.name == TICK && input.get("is_done") == Some(&true.into())) else {
        return Ok(false);
    };
    let list = deeds::find(TASKS_OF).expect("it is in the list");
    let Value::Object(of) = json!({ "kind": came.kind, "id": came.id }) else { return Ok(false) };
    let tasks = look(work, list, list.path, &of).await?.unwrap_or_default();
    let is_it = |task: &Value| task["id"].as_str().is_some() && Some(&task["id"]) == input.get("id");
    Ok(tasks.as_array().is_some_and(|tasks| tasks.iter().any(is_it)))
}

/// Who gets to see what a deed is about, if it says so. The AI can name people and groups here as everywhere else.
async fn audience(work: &Work, input: &Map<String, Value>) -> Result<Option<(&'static str, Spot)>, Failure> {
    for name in SEEN_BY {
        if let Some(place) = input.get(name).and_then(|who| Place::deserialize(who).ok()) {
            return Ok(Some((name, place.find(&work.account).await?)));
        }
    }
    Ok(None)
}

fn did_not_work(answer: &Value) -> Failure {
    let why = answer["title"].as_str().or(answer.as_str()).map_or_else(|| answer.to_string(), str::to_owned);
    Failure(format!("That failed: {why}"))
}

/// Who gets to read what the AI writes with this, if the input does not say so.
async fn told(work: &Work, deed: &Deed, input: &Map<String, Value>) -> Result<Option<Spot>, Failure> {
    Ok(match deed.tells {
        Tells::Nobody => None,
        Tells::Home => Some(Spot::HOME),
        Tells::HomeIf(name) => {
            let is_for_all = input.get(name).and_then(Value::as_bool).unwrap_or_default();
            Some(if is_for_all { Spot::HOME } else { Audience::Private.into() })
        }
        Tells::WhoeverSeesIt(path) => {
            let seen_by = look(work, deed, path, input).await?.as_ref().and_then(audience_of);
            Some(seen_by.map_or(Spot::HOME, Spot::from))
        }
    })
}

/// Who sees something that this would show to others.
async fn so_far(work: &Work, deed: &Deed, input: &Map<String, Value>) -> Result<Secrecy, Failure> {
    let Some(path) = deed.so_far else { return Ok(Secrecy::Open) };
    // Without it there is nothing to show either.
    Ok(look(work, deed, path, input).await?.map_or(Secrecy::Open, |answer| known_to(&answer)))
}

/// What the hub answers this person there. Nothing if there is no such thing.
async fn look(
    work: &Work,
    deed: &Deed,
    path: &'static str,
    input: &Map<String, Value>,
) -> Result<Option<Value>, Failure> {
    let WorksFor::Person { user, .. } = &work.account.works_for else { return Ok(None) };
    let hands = work.account.hub.hands().ok_or_else(|| Failure("The hub is still starting".into()))?;
    let look = Deed { method: "GET", path, ..*deed };
    let request = HubRequest { body: None, ..look.request(input.clone(), "UTC").map_err(Failure)? };
    let (status, answer) = hands.ask(*user, request).await?;
    match status {
        200..300 => Ok(Some(answer)),
        404 => Ok(None),
        _ => Err(did_not_work(&answer)),
    }
}

/// Who sees something, if it says so.
fn audience_of(one: &Value) -> Option<Audience> {
    SEEN_BY.iter().find_map(|name| one[*name].as_str()?.parse().ok())
}

/// Who may know an answer in which each thing says who sees it.
fn known_to(answer: &Value) -> Secrecy {
    let all = match answer {
        Value::Array(all) => all.as_slice(),
        one => std::slice::from_ref(one),
    };
    let audiences: Option<Vec<Audience>> = all.iter().map(audience_of).collect();
    audiences.map_or(Secrecy::Own, |all| all.into_iter().collect())
}

/// What would happen, for whoever has to say yes. The AI wrote the question, and the hub writes this.
async fn exactly(
    work: &Work,
    deed: &Deed,
    input: &Map<String, Value>,
    seen_by: Option<String>,
) -> Result<Exactly, Failure> {
    let is_said = |name: &str| seen_by.is_some() && SEEN_BY.contains(&name);
    let given = input.iter().filter(|(name, _)| !is_said(name)).map(|(name, value)| (name.clone(), value.clone()));
    let mut details = in_words(work, &Value::Object(given.collect())).await?;
    if let Some(who) = seen_by {
        details = format!("{details}\n{}: {who}", deed.seen_as).trim_start().into();
    }
    let input = if input.is_empty() { String::new() } else { serde_json::to_string_pretty(input)? };
    let code = format!("{}\n{}\n{input}", deed.name, deed.about).trim_end().into();
    Ok(Exactly { details, code, ..Exactly::default() })
}
