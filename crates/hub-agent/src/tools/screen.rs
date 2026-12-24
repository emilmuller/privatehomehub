//! Screens that appear in the apps of the family. See `hub-screens`.

use hub_protocol::{ai::ConversationKind, screens::Doing};
use hub_screens::{Attempt, Change, GUIDE, Reach, Row, Task, Viewer, outline};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use super::{Failure, Job, Output, Place, Request, Work, sharing, skill::Edit, skill::edited};
use crate::{
    account::{Account, WorksFor},
    clock,
};

pub fn reach(account: &Account, place: Place) -> Reach<'_> {
    let house = account.chat().is_none_or(|chat| !chat.has_guests()).then_some(&account.hub.plugins);
    match place {
        Place::Home => Reach { own: &account.home.home, family: None, house },
        Place::Private => Reach { own: &account.private.home, family: Some(&account.home.home), house },
    }
}

async fn find(account: &Account, place: Place, name: &str) -> Result<Option<Row>, Failure> {
    let all = hub_screens::list(reach(account, place).own).await?;
    Ok(all.into_iter().find(|row| row.name.to_lowercase() == name.trim().to_lowercase()))
}

pub async fn viewer(account: &Account) -> Result<Viewer, Failure> {
    let zone = clock::zone(&account.books.time_zone().await?);
    let person = match &account.works_for {
        WorksFor::Person { person: id, .. } => account.home.home.person(*id).await?,
        WorksFor::Chat(_) | WorksFor::Home => None,
    };
    Ok(match person {
        Some(person) => Viewer { id: person.id, name: person.name, zone },
        None => Viewer { id: Uuid::nil(), name: "Somebody".into(), zone },
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct OpenInput {
    /// The name of one that exists, to see its code. Leave it out to only learn how to build one.
    #[serde(default)]
    name: Option<String>,
    /// Where it belongs: home for a shared one, private for one that only the person has.
    #[serde(default)]
    place: Option<Place>,
}

pub struct OpenScreen;

impl Job for OpenScreen {
    type Input = OpenInput;
    const NAME: &'static str = "open_screen";
    const ABOUT: &'static str = "Explains how to build screens for the apps, and shows the code, the current look and \
        earlier versions of one that exists. Read it before save_screen, once per conversation.";

    fn title(input: &Self::Input) -> String {
        match &input.name {
            Some(name) => format!("Looking at the screen “{name}”"),
            None => "Getting ready to build a screen".into(),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let Some(name) = input.name.filter(|name| !name.trim().is_empty()) else { return Ok(GUIDE.into()) };
        let place = input.place.unwrap_or(Place::Home);
        let row = find(account, place, &name).await?;
        let row = row.ok_or_else(|| Failure(format!("There is no screen called “{name}” there")))?;
        let reach = reach(account, place);
        let look = hub_screens::run(reach, &row.code, &viewer(account).await?, Map::new(), Task::Look).await;
        let look = match look {
            Ok(ran) => ran.looks.first().map(outline).unwrap_or_default(),
            Err(problem) => format!("It does not work: {problem}"),
        };
        let versions = hub_screens::history(reach.own, row.screen).await?;
        let versions = versions.iter().map(|version| {
            let at = clock::written(version.created_at.to_jiff(), &jiff::tz::TimeZone::UTC);
            format!("- {} {at}: {}", version.id, version.why)
        });
        let text = format!(
            "{GUIDE}\n# The screen “{}”\nicon: {}\nabout: {}\n\n```js\n{}\n```\n\n## What it shows now\n{look}\n\
             ## Versions\n{}",
            row.name,
            row.icon,
            row.about,
            row.code,
            versions.collect::<Vec<_>>().join("\n")
        );
        Ok(Output { text, private: place == Place::Private })
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// What people see in the list of the app: one or two words, such as "Shopping". A screen with this name is
    /// changed.
    name: String,
    /// home if the whole household should have it, private if only the person should.
    place: Place,
    #[serde(default)]
    rename_to: Option<String>,
    /// The name of an icon from the guide, such as "basket". Needed for a new one.
    #[serde(default)]
    icon: Option<String>,
    /// What it is for, in one sentence. Needed for a new one.
    #[serde(default)]
    about: Option<String>,
    /// The whole program. Needed for a new one.
    #[serde(default)]
    code: Option<String>,
    /// Instead of the code, replaces parts of the program there is.
    #[serde(default)]
    edits: Vec<Edit>,
    /// Instead of the code, brings back this earlier version.
    #[serde(default)]
    go_back_to: Option<Uuid>,
    /// Actions to try out one after another before it is saved. You get to see the screen after each of them, then all
    /// of it is undone. Try every action once when it is new.
    #[serde(default)]
    trials: Vec<Trial>,
    /// What is new, in one sentence.
    why: String,
}

#[derive(Deserialize, JsonSchema)]
struct Trial {
    action: String,
    /// Words of a thing on the screen, such as the name an earlier trial added. The action gets what the screen passes
    /// on for it, such as its id. So there is no need to put test data into the database.
    #[serde(default)]
    on: Option<String>,
    /// What people would type or choose, and whatever else the action needs.
    #[serde(default)]
    input: Map<String, Value>,
}

pub struct SaveScreen;

impl Job for SaveScreen {
    type Input = SaveInput;
    const NAME: &'static str = "save_screen";
    const ABOUT: &'static str = "Makes or changes a screen that appears at once in the apps of everybody it is for: \
        lists, trackers, plans, overviews, whatever people want to look at and change by themselves. Offer one when \
        somebody wants to keep track of something, and make it right away when they ask for something like that. First \
        make the tables with change_data and read open_screen. Nothing is saved if the program does not work.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Building the screen “{}”", input.rename_to.as_ref().unwrap_or(&input.name))
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        if input.place == Place::Private {
            return Ok(None);
        }
        let question = format!("Put the screen “{}” into everybody's app?", input.name);
        let details = [input.about.as_deref(), Some(&input.why), input.code.as_deref()];
        Ok(sharing(work, &question, details.into_iter().flatten().collect::<Vec<_>>().join("\n\n")))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        if input.place == Place::Private && account.chat().is_some() {
            return Err(Failure("From a chat you can only make screens for the whole household".into()));
        }
        let reach = reach(account, input.place);
        let before = find(account, input.place, &input.name).await?;
        let code = match (&before, input.code, input.go_back_to, input.edits.is_empty()) {
            (_, Some(code), None, true) => code,
            (Some(row), None, Some(version), true) => hub_screens::code_of(reach.own, row.screen, version)
                .await?
                .ok_or_else(|| Failure("There is no such version".into()))?,
            (Some(row), None, None, false) => edited(&row.code, &input.edits)?,
            (Some(row), None, None, true) => row.code.clone(),
            (None, None, ..) => return Err(Failure("There is no screen with this name yet, so it needs code".into())),
            _ => return Err(Failure("Give only one of code, edits and go_back_to".into())),
        };
        let name = input.rename_to.as_deref().unwrap_or(&input.name).trim();
        if name.is_empty() {
            return Err(Failure("It needs a name".into()));
        }
        let taken = find(account, input.place, name).await?;
        if taken.is_some_and(|taken| before.as_ref().is_none_or(|row| row.screen != taken.screen)) {
            return Err(Failure(format!("There is another screen called “{name}”")));
        }
        let known = |given: Option<String>, before: Option<&String>, what: &str| {
            given.or_else(|| before.cloned()).ok_or_else(|| Failure(format!("A new screen needs {what}")))
        };
        let icon = known(input.icon, before.as_ref().map(|row| &row.icon), "an icon")?;
        let about = known(input.about, before.as_ref().map(|row| &row.about), "a sentence about it")?;
        if !hub_screens::is_icon(&icon) {
            return Err(Failure(hub_screens::no_icon(&icon)));
        }

        let doings = input.trials.iter().map(|trial| Attempt {
            doing: Doing { action: trial.action.clone(), with: trial.input.clone(), values: Map::new() },
            on: trial.on.clone(),
        });
        let task = Task::Try(doings.collect());
        let ran = hub_screens::run(reach, &code, &viewer(account).await?, Map::new(), task).await?;
        let change = Change {
            screen: before.map_or_else(Uuid::now_v7, |row| row.screen),
            name,
            icon: &icon,
            about: &about,
            code: &code,
            why: &input.why,
        };
        hub_screens::save(reach.own, &change).await?;

        let mut text = String::from("Saved. It is in the app now, in the list on the left.\n\nWhat it shows:\n");
        for (number, look) in ran.looks.iter().enumerate() {
            if let Some(trial) = number.checked_sub(1).and_then(|number| input.trials.get(number)) {
                text.push_str(&format!("\nAfter trying {} (undone now):\n", trial.action));
            }
            text.push_str(&outline(look));
        }
        if !ran.doubts.is_empty() {
            text.push_str(&format!("\nPlease correct:\n- {}", ran.doubts.join("\n- ")));
        }
        Ok(Output { text, private: input.place == Place::Private })
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct RemoveInput {
    name: String,
    place: Place,
    /// The reason, in one sentence.
    why: String,
}

pub struct RemoveScreen;

impl Job for RemoveScreen {
    type Input = RemoveInput;
    const NAME: &'static str = "remove_screen";
    const ABOUT: &'static str = "Takes a screen out of the apps. What it showed stays in the database.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Removing the screen “{}”", input.name)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let row = find(account, input.place, &input.name).await?;
        let row = row.ok_or_else(|| Failure(format!("There is no screen called “{}” there", input.name)))?;
        hub_screens::remove(reach(account, input.place).own, row.screen, &input.why).await?;
        Ok("Removed.".into())
    }
}

/// Building is work for a conversation, not for helpers and not for tidying up. In a chat with guests there is no home
/// whose apps could show it.
pub fn can_build(account: &Account, kind: ConversationKind) -> bool {
    kind != ConversationKind::Tidying && account.chat().is_none_or(|chat| !chat.has_guests())
}
