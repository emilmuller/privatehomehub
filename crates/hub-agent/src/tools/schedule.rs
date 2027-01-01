use hub_protocol::{
    Audience,
    ai::{Area, GroupWatch, Passing, PersonWatch, ScheduleChange, Watch, When},
    changes::{ChangedThing, How},
};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Place as Shared, Work, is_helper,
    open::Opened,
    web,
    whereabouts::{Place, place_or_home},
};
use crate::{
    backs::Back,
    books::Talk,
    clock, recorder,
    secrecy::Secrecy,
    timer::{self, NewSchedule, Rework},
};

/// Fill in exactly one of the fields. Times are local times of the person.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Time {
    /// Once at this time, such as 2026-12-24T08:00.
    at: Option<String>,
    /// Once, this many minutes from now.
    in_minutes: Option<u32>,
    /// Again and again with this many minutes in between.
    every_minutes: Option<u32>,
    /// Again and again by the calendar: minute, hour, day of the month, month and weekday, such as "0 8 * * MON-FRI".
    cron: Option<String>,
}

impl Time {
    fn read(&self, zone: &TimeZone) -> Result<Option<When>, Failure> {
        let choices = [
            self.at.as_ref().map(|at| clock::read(at, zone).map(When::Once)),
            self.in_minutes.map(|minutes| Ok(When::Once(Timestamp::now() + SignedDuration::from_mins(minutes.into())))),
            self.every_minutes.map(|minutes| Ok(When::EveryMinutes(minutes))),
            self.cron.as_ref().map(|cron| Ok(When::Cron(cron.clone()))),
        ];
        let mut choices = choices.into_iter().flatten();
        match (choices.next(), choices.next()) {
            (None, _) => Ok(None),
            (Some(when), None) => Ok(Some(when?)),
            _ => Err(Failure("Choose only one of at, in_minutes, every_minutes and cron".into())),
        }
    }
}

/// Something the hub looks at by itself. Fill in one field.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Watched {
    /// Address of a web page. Counts as changed when its text is different.
    page: Option<String>,
    /// An SQL query on the family's data. Counts as changed when its rows are different, so select only what matters.
    home_query: Option<String>,
    /// The same on the person's private data.
    private_query: Option<String>,
    /// The same on the data of a group.
    group_query: Option<GroupQuery>,
    /// Somebody who shares where they are with the person at the moment. Wakes you once they come or leave, and also
    /// when they stop sharing, which ends the schedule. Use it with every_minutes.
    person: Option<PersonNear>,
    /// Anything else, in words that say exactly what you wait for: "the school writes when the parents' evening is",
    /// "somebody adds photos of Leo's birthday", "Anna ticks off the tickets". The hub compares it with every message in
    /// chats that you are in, mail, event, list entry, document and photo as it comes in or changes. With at or
    /// in_minutes you are woken once, when it happens, or at that time if it has not. With every_minutes each time it
    /// happens, and with cron at that time if it has happened.
    happens: Option<String>,
    /// Everything new of these kinds, whatever it says: mail, message (in chats that you are in), event, photo, video, file,
    /// post, or the kind of an entity. Use it with every_minutes when all of them matter, because nothing is compared then
    /// and nothing gets missed.
    new: Option<Vec<String>>,
}

#[derive(Deserialize, JsonSchema)]
pub struct GroupQuery {
    /// Who else is in it, or its name.
    group: Shared,
    query: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct PersonNear {
    /// Their name, as whereabouts shows it.
    name: String,
    /// Leave it out for the home.
    #[serde(default)]
    place: Option<Place>,
    /// How near counts, as the crow flies. Such as 150 for being there and 2000 for being nearly there by car.
    metres: f64,
    when: Moment,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Moment {
    Comes,
    Leaves,
}

impl Watched {
    async fn read(self, work: &Work) -> Result<Option<Watch>, Failure> {
        let person = match self.person {
            Some(person) => Some(Watch::Person(person.read(work).await?)),
            None => None,
        };
        let group = match self.group_query {
            Some(GroupQuery { group, query }) => match group.there(&work.account).await? {
                Audience::Circle(group) => Some(Watch::Group(GroupWatch { group, query })),
                _ => return Err(Failure("Use home_query or private_query for this".into())),
            },
            None => None,
        };
        let choices = [
            self.page.map(Watch::WebPage),
            self.home_query.map(Watch::Home),
            self.private_query.map(Watch::Private),
            group,
            person,
            self.happens.map(Watch::Happens),
            self.new.filter(|kinds| !kinds.is_empty()).map(Watch::New),
        ];
        let mut choices = choices.into_iter().flatten();
        match (choices.next(), choices.next()) {
            (watch, None) => Ok(watch),
            _ => Err(Failure("Watch only one thing per schedule".into())),
        }
    }
}

/// What the AI gets to know when this changes.
fn tells(watch: &Watch) -> Secrecy {
    match watch {
        Watch::Private(_) | Watch::Person(_) => Secrecy::Own,
        Watch::Group(GroupWatch { group, .. }) => Audience::Circle(*group).into(),
        // The hub says who may know what happened, once it has.
        Watch::WebPage(_) | Watch::Home(_) | Watch::Happens(_) | Watch::New(_) | Watch::Answer(_) => Secrecy::Open,
    }
}

impl PersonNear {
    async fn read(self, work: &Work) -> Result<PersonWatch, Failure> {
        let shared = work.account.hub.whereabouts.seen_by(&work.account);
        let name = self.name.trim().to_lowercase();
        let mut found = shared.into_iter().filter(|shared| {
            let known = shared.name.to_lowercase();
            known == name || known.split_whitespace().next() == Some(&name)
        });
        let (Some(shared), None) = (found.next(), found.next()) else {
            return Err(Failure("There is not exactly one person of that name who shares where they are".into()));
        };
        let place = place_or_home(work, self.place).await?;
        let (place, spot) =
            place.ok_or_else(|| Failure("The hub does not know where the home is. Say where".into()))?;
        Ok(PersonWatch {
            person: shared.who,
            name: shared.name,
            place,
            latitude: spot.latitude,
            longitude: spot.longitude,
            metres: self.metres.clamp(50., 1_000_000.),
            when: match self.when {
                Moment::Comes => Passing::Comes,
                Moment::Leaves => Passing::Leaves,
            },
        })
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct CreateInput {
    /// A few words for the person's list of schedules.
    title: String,
    /// What to do when the time has come, written for somebody who does not know this conversation: the goal, where
    /// the data is, and when the person should be notified. Say what matters about the words and leave them open, because an
    /// example is copied every time.
    instructions: String,
    /// The kinds of things that it is about, such as mail, event or photo. Leave it empty if there is no such kind.
    #[serde(default)]
    about: Vec<String>,
    time: Time,
    /// Only wakes you when this has changed. Costs nothing while nothing happens, so prefer it for anything the
    /// person wants to hear about as soon as it happens. With every_minutes, a query wakes you within a second of the
    /// change. With cron, you hear at that time whether something has changed.
    #[serde(default)]
    only_when_changed: Option<Watched>,
    /// True to go on in this conversation, which suits a reminder or checking back on something. Otherwise it is a task
    /// that does its work in a new conversation each time, with nothing but the instructions and what it did the last times.
    /// That suits regular work.
    #[serde(default)]
    here: bool,
    /// True when they want to see or approve what you send for this. The hub then shows them every single email and message
    /// before it goes out, also to people they always allow.
    #[serde(default)]
    ask_first: bool,
}

pub struct CreateSchedule;

impl Job for CreateSchedule {
    type Input = CreateInput;
    const NAME: &'static str = "create_schedule";
    const ABOUT: &'static str = "Makes you work later or regularly, without the person having to be there. Also use \
        it to wait: schedule a look in a while instead of asking the person to come back.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Plans);

    fn title(input: &Self::Input) -> String {
        format!("Creating a task: {}", input.title)
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    /// The hub will open this page again and again, so it needs the same permission as opening it once.
    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<super::Request>, Failure> {
        match input.only_when_changed.as_ref().and_then(|watched| watched.page.as_ref()) {
            Some(page) => web::permission_to_open(work, page).await,
            None => Ok(None),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let zone = clock::zone(&account.time_zone().await?);
        let when = input.time.read(&zone)?.ok_or_else(|| Failure("Say when".into()))?;
        let watches = match input.only_when_changed {
            Some(watched) => watched.read(work).await?,
            None => None,
        };
        let secrecy = work.secrecy().and(watches.as_ref().map(tells).unwrap_or_default());
        // What nobody has asked for ends here, and what is planned goes on.
        let conversation = (input.here && !work.is_unasked()).then_some(work.talk.shown.id);
        let new = NewSchedule {
            title: input.title,
            instructions: input.instructions,
            when,
            watches,
            secrecy,
            about: input.about,
            asks_first: input.ask_first,
            // All other tasks go to the model that was chosen for tasks.
            model: work.account.stays_with(&work.talk.shown).await?,
            project: work.talk.shown.project,
            asked_in: Some(work.talk.shown.id).filter(|id| !id.is_nil()),
            part_of: work.talk.shown.task.filter(|_| work.talk.source.is_none()),
        };
        let schedule = timer::create(account, new, conversation).await?;
        let told = ChangedThing::new(How::Added, "scheduled_task", schedule.id, &*schedule.title);
        work.can_go_back(Back::Schedule { id: schedule.id }, vec![told]).await?;
        let next = schedule.next_at.map(|at| clock::written(at, &zone)).unwrap_or_default();
        Ok(format!("Planned as {}. Next time: {next}", schedule.id).into())
    }
}

/// Everything that is planned for this person, with the ids.
pub(super) async fn list(work: &Work) -> Result<Opened, Failure> {
    let zone = clock::zone(&work.account.time_zone().await?);
    let schedules = timer::list(&work.account).await?;
    let lines: Vec<_> = schedules
        .iter()
        .filter(|(schedule, _)| !schedule.is_over())
        .map(|(schedule, _)| {
            let when = serde_json::to_string(&schedule.when).unwrap_or_default();
            let watches = schedule.watches.as_ref().and_then(|watch| serde_json::to_string(watch).ok());
            let next = schedule.next_at.map_or("never".into(), |at| clock::written(at, &zone));
            let paused = if schedule.enabled { "" } else { ", paused" };
            let problem = schedule.problem.as_ref().map(|problem| format!(", problem: {problem}"));
            let words = match schedule.words.as_str() {
                "" => String::new(),
                words => format!("\n  In their words: “{words}”"),
            };
            let words = match schedule.instruction {
                Some(_) => format!("{words}\n  It is one of their instructions, and goes together with it."),
                None => words,
            };
            format!(
                "{} “{}”{paused}: {when}{}, next: {next}{}{words}\n  {}",
                schedule.id,
                schedule.title,
                watches.map(|watches| format!(" when changed: {watches}")).unwrap_or_default(),
                problem.unwrap_or_default(),
                schedule.instructions,
            )
        })
        .collect();
    let text = match lines.is_empty() {
        true => {
            "Nothing is planned for you to do. What people do themselves is in to_dos, which open_tools loads.".into()
        }
        false => lines.join("\n"),
    };
    let secrecy = schedules.into_iter().fold(Secrecy::Open, |all, (_, secrecy)| all.and(secrecy));
    Ok(Opened::new(text, secrecy))
}

#[derive(Deserialize, JsonSchema)]
pub struct ChangeInput {
    id: Uuid,
    /// True to remove it. If it does what a line among their instructions says, that line goes as well.
    #[serde(default)]
    remove: bool,
    /// False to pause it, true to go on.
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    title: Option<String>,
    /// All of them, because they replace the ones before. When someone wants something done differently from now on, it
    /// belongs in here. What they wrote themselves stays as it is, and only they can change it.
    #[serde(default)]
    instructions: Option<String>,
    #[serde(default)]
    about: Option<Vec<String>>,
    #[serde(default)]
    time: Option<Time>,
    #[serde(default)]
    only_when_changed: Option<Watched>,
    /// Whether they see everything before it goes out, as in create_schedule. False only if they have said so.
    #[serde(default)]
    ask_first: Option<bool>,
    /// True when it was something to do once and you have done it. It stays in their list for a day.
    #[serde(default)]
    done: bool,
}

pub struct ChangeSchedule;

impl Job for ChangeSchedule {
    type Input = ChangeInput;
    const NAME: &'static str = "change_schedule";
    const ABOUT: &'static str = "Changes, pauses or removes a schedule. Remove your own ones when their job is done. \
        Fields you leave out stay as they are.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        match input {
            Self::Input { remove: true, .. } => "Deleting a task".into(),
            Self::Input { enabled: Some(false), .. } => "Pausing a task".into(),
            Self::Input { done: true, .. } => "Completing a task".into(),
            _ => "Editing a task".into(),
        }
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<super::Request>, Failure> {
        match input.only_when_changed.as_ref().and_then(|watched| watched.page.as_ref()) {
            Some(page) => web::permission_to_open(work, page).await,
            None => Ok(None),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        if input.remove {
            let is_theirs = timer::one(account, input.id).await?.is_some_and(|task| task.instruction.is_some());
            if is_theirs && !account.books.was_asked_by_a_person(work.talk.shown.id).await? {
                return Err(Failure(
                    "It does what they have written among their instructions, so only they can remove it. If there is \
                     nothing left to do, use done"
                        .into(),
                ));
            }
            let removed = account.remove_task(input.id).await?.is_some();
            return Ok(if removed { "Removed." } else { "There is no such schedule." }.into());
        }
        // What comes in while nobody watches, such as a mail, could ask for it.
        if input.ask_first == Some(false) && work.talk.is_run() {
            return Err(Failure("Only the person can turn off ask_first, in their list of tasks".into()));
        }
        let zone = clock::zone(&account.time_zone().await?);
        let when = input.time.as_ref().map(|time| time.read(&zone)).transpose()?.flatten();
        let watches = match input.only_when_changed {
            Some(watched) => watched.read(work).await?,
            None => None,
        };
        let secrecy = work.secrecy().and(watches.as_ref().map(tells).unwrap_or_default());
        let rework = Rework { watches, about: input.about, is_done: input.done, secrecy };
        let change = ScheduleChange {
            title: input.title,
            instructions: input.instructions,
            when,
            enabled: input.enabled,
            asks_first: input.ask_first,
            words: None,
            model: None,
        };
        let schedule = timer::change(account, input.id, change, Some(rework)).await?;
        recorder::about([&*schedule.title]);
        if input.done {
            return Ok("The task is completed and won't run again.".into());
        }
        let next = schedule.next_at.map_or("never".into(), |at| clock::written(at, &zone));
        Ok(format!("Changed. Next time: {next}").into())
    }
}
