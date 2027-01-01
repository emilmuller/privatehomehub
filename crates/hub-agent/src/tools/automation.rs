//! What the house does by itself, which the assistant writes for people. See `hub-rules`.

use std::time::Duration;

use hub_protocol::{
    Audience,
    ai::Area,
    changes::{ChangedThing, How},
    children::ChildArea,
    house::{
        AskPreview, Automation, AutomationInside, AutomationState, AutomationTest, CheckAutomation, CheckedAutomation,
        Mistake, OldAutomation, Preview, Reason, RuleKind, RuleNow, SaveAutomation, WaitingAutomation,
    },
};
use hub_rules::{Saved, Who};
use hub_views::house::{
    importing::about_waiting,
    preview::{Stretch, days, sum},
};
use hub_words::Region;
use jiff::{Timestamp, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::{
    Exactly, Failure, Job, Output, Place, Request, Spot, Work,
    edits::{Edit, edited, new_parts},
    house::describe,
    screen::{draft, keep_draft},
    sharing,
};
use crate::{
    account::{Account, WorksFor},
    backs::Back,
    clock,
    notes::{self, Used},
    secrecy::Secrecy,
};

/// Until the rules of a new version have looked at the devices.
const A_MOMENT: Duration = Duration::from_millis(500);
/// So many of the last things that one did are of use for finding out why it did them.
const MOST_DONE: usize = 30;

/// The person that the assistant works for, or everyone at home.
pub async fn who(account: &Account) -> anyhow::Result<Who> {
    let mut sees = account.databases().await?;
    let person = match &account.works_for {
        WorksFor::Person { person, .. } => Some(*person),
        WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => {
            // What is only known in a chat is no place for something that everyone at home notices.
            sees.retain(|(audience, _)| *audience != Audience::Private);
            None
        }
    };
    let is_child = account.is_for_a_child().await?;
    Ok(Who { sees, person, is_child, is_assistant: true })
}

fn is_called(automation: &Automation, name: &str) -> bool {
    automation.id.to_string() == name || automation.name.to_lowercase() == name.to_lowercase()
}

/// The one with this name or id. None if there is none, and a question back if there are several.
fn find(all: &[Automation], name: &str) -> Result<Option<Automation>, Failure> {
    let found: Vec<_> = all.iter().filter(|one| is_called(one, name.trim())).collect();
    match found[..] {
        [] => Ok(None),
        [one] => Ok(Some(one.clone())),
        _ => {
            let ids = found.iter().map(|one| format!("{} ({})", one.id, seen_by(one.audience)));
            let ids = ids.collect::<Vec<_>>().join(", ");
            Err(Failure(format!("Several are called “{name}”, so use an id: {ids}")))
        }
    }
}

fn there(all: &[Automation], name: &str) -> Result<Automation, Failure> {
    find(all, name)?.ok_or_else(|| {
        let names: Vec<_> = all.iter().map(|one| one.name.as_str()).collect();
        let there =
            if names.is_empty() { "There are none yet".into() } else { format!("There is {}", names.join(", ")) };
        Failure(format!("There is no automation called “{name}”. {there}"))
    })
}

fn seen_by(audience: Audience) -> &'static str {
    match audience {
        Audience::Home => "for everyone at home",
        Audience::Private => "personal",
        Audience::Circle(_) => "for a group",
    }
}

fn state(automation: &Automation) -> String {
    let state = match automation.state {
        AutomationState::On => "on",
        AutomationState::Off => "off",
        AutomationState::Broken => "doesn't work",
        AutomationState::Unknown => "unknown, because the smart home isn't running",
    };
    automation.problem.as_ref().map_or_else(|| state.into(), |problem| format!("{state}. Problem: {problem}"))
}

/// The automations mean the time at home, wherever the person is.
async fn at_home(account: &Account) -> Result<TimeZone, Failure> {
    Ok(clock::zone(&match account.home_time_zone().await {
        Some(zone) => zone,
        None => account.time_zone().await?,
    }))
}

fn at(moment: Timestamp, zone: &TimeZone) -> String {
    clock::written(moment, zone)
}

/// Such as `Hall lamp isOn = true, since 2026-12-24 08:00`, or `Every day at 23:00, the next time 2026-12-24 23:00`.
fn said(reason: &Reason, zone: &TimeZone) -> String {
    let of =
        [reason.device_name.as_deref(), reason.state.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let of = if of.is_empty() { reason.label.clone().unwrap_or_else(|| "a value".into()) } else { of };
    if reason.is_event {
        return match reason.changes_at {
            Some(next) => format!("{of}, the next time {}", at(next, zone)),
            None => of,
        };
    }
    let value = match &reason.value {
        Value::Null => "unknown".into(),
        Value::String(text) => text.clone(),
        value => value.to_string(),
    };
    let unit = reason.unit.as_deref().map(|unit| format!(" {unit}")).unwrap_or_default();
    let since = reason.since.map(|since| format!(", since {}", at(since, zone))).unwrap_or_default();
    let next = reason.changes_at.map(|next| format!(", changes at {}", at(next, zone))).unwrap_or_default();
    let problem = reason.problem.as_ref().map(|problem| format!(", problem: {problem}")).unwrap_or_default();
    format!("{of} = {value}{unit}{since}{next}{problem}")
}

/// What something depends on, each on a line below it.
fn because(reasons: &[Reason], deep: usize, zone: &TimeZone, lines: &mut Vec<String>) {
    const DEEPEST: usize = 4;
    for reason in reasons {
        lines.push(format!("{}- {}", "  ".repeat(deep), said(reason, zone)));
        if deep < DEEPEST {
            because(&reason.because, deep + 1, zone, lines);
        }
    }
}

fn rule(rule: &RuleNow, zone: &TimeZone, lines: &mut Vec<String>) {
    let kind = match rule.kind {
        RuleKind::Whenever => "whenever",
        RuleKind::Once => "once",
        RuleKind::Keep => "keep",
        RuleKind::Other => "rule",
    };
    let line = rule.line.map(|line| format!("line {line}, ")).unwrap_or_default();
    let label = rule.label.as_ref().map(|label| format!(" “{label}”")).unwrap_or_default();
    let mut text = format!("- {line}{kind}{label}: ");
    match &rule.keeps {
        Some(keeps) => text.push_str(&format!("keeps {}", said(keeps, zone))),
        None => {
            text.push_str(if rule.is_running { "running now" } else { "waiting" });
            text.push_str(&match (rule.times, rule.started_at) {
                (0, _) => ", never ran since it was started".into(),
                (times, Some(last)) => {
                    format!(", ran {times} times since it was started, the last time {}", at(last, zone))
                }
                (times, None) => format!(", ran {times} times since it was started"),
            });
        }
    }
    text.extend(rule.decided_by.as_ref().map(|name| match &**name {
        "" => ". It has no effect now, because someone else's personal automation comes first".to_owned(),
        name => format!(". It has no effect now, because “{name}” comes first"),
    }));
    text.extend(rule.problem.as_ref().map(|problem| format!(". It failed the last time: {problem}")));
    lines.push(text);
    let keeps = rule.keeps.iter().flat_map(|keeps| &keeps.because);
    because(&rule.because.iter().chain(keeps).cloned().collect::<Vec<_>>(), 1, zone, lines);
}

/// What it has that people set, and the devices that only exist because of it. Nothing if it has none.
async fn made(account: &Account, inside: &AutomationInside) -> Result<String, Failure> {
    let is_own = !inside.own.is_empty();
    let all = if is_own { inside.own.clone() } else { account.hub.plugins.devices().await? };
    let made = all.iter().filter(|device| inside.automation.makes.contains(&device.id));
    let lines: Vec<_> = made.map(|device| format!("- {} (id {})", describe(device), device.id)).collect();
    if lines.is_empty() {
        return Ok(String::new());
    }
    let how = if is_own { "house.set_own in use_house" } else { "use_devices" };
    Ok(format!(
        "## Its settings and virtual devices\nPeople set them in the app, and you with {how}.\n{}\n\n",
        lines.join("\n")
    ))
}

/// What it is doing now and did last.
fn doing(inside: &AutomationInside, zone: &TimeZone) -> String {
    let mut lines = vec![format!("“{}” is {}", inside.automation.name, state(&inside.automation))];
    if !inside.rules.is_empty() {
        lines.push(format!("\n## Its rules now, {}", at(Timestamp::now(), zone)));
        inside.rules.iter().for_each(|one| rule(one, zone, &mut lines));
    }
    if !inside.did.is_empty() {
        lines.push("\n## What it did last".into());
        lines.extend(inside.did.iter().take(MOST_DONE).map(|did| {
            let line = did.line.map(|line| format!("line {line}: ")).unwrap_or_default();
            let device = did.device_name.as_deref().unwrap_or_default();
            let command = did.command.as_ref().map(|command| match &command.to {
                Value::Null => format!("{device} → {}", command.name),
                to => format!("{device} → {} {to}", command.name),
            });
            let words = [command, (!did.words.is_empty()).then(|| did.words.clone())];
            let words = words.into_iter().flatten().collect::<Vec<_>>().join(": ");
            format!("- {} {line}{}{words}", at(did.at, zone), if did.is_problem { "problem: " } else { "" })
        }));
    }
    lines.join("\n")
}

/// The mistakes with the lines that they are in, because a model that counts lines gets them wrong.
fn mistakes(code: &str, all: &[Mistake]) -> String {
    let lines: Vec<&str> = code.lines().collect();
    let one = |mistake: &Mistake| {
        let line = (mistake.line as usize).checked_sub(1).and_then(|line| lines.get(line));
        match line {
            Some(line) => format!("- Line {}: {}\n  `{}`", mistake.line, mistake.words, line.trim()),
            None => format!("- {}", mistake.words),
        }
    };
    all.iter().map(one).collect::<Vec<_>>().join("\n")
}

/// Its tests and whether they pass. Nothing if it has none.
fn tests(all: &[AutomationTest]) -> String {
    if all.is_empty() {
        return String::new();
    }
    let one = |test: &AutomationTest| match &test.problem {
        None => format!("- passes: {}", test.words),
        Some(problem) => {
            let at = if problem.clock.is_empty() { String::new() } else { format!(" at {}", problem.clock) };
            let line = problem.line.map(|line| format!(" in line {line}")).unwrap_or_default();
            format!("- fails{at}{line}: {}. {}", test.words, problem.words)
        }
    };
    format!("\n\n## Its tests\n{}", all.iter().map(one).collect::<Vec<_>>().join("\n"))
}

fn unchecked(checked: &CheckedAutomation) -> String {
    let why = checked.unchecked.as_ref();
    why.map(|why| format!("\nThe hub couldn't check whether it uses the devices correctly: {why}")).unwrap_or_default()
}

/// So many devices, days and messages of a preview say enough.
const MOST_DEVICES: usize = 12;
const MOST_DAYS: usize = 4;
const MOST_MESSAGES: usize = 8;

/// When a device was on or set to something on a day, such as `18:30–23:00 (40%), 06:00–07:15`.
fn stretches(all: &[Stretch]) -> String {
    let time = |share: f32| {
        let minutes = (share * 24. * 60.).round() as i32;
        if minutes >= 24 * 60 { "24:00".to_owned() } else { format!("{:02}:{:02}", minutes / 60, minutes % 60) }
    };
    let one = |one: &Stretch| {
        let label = one.label.as_ref().map(|label| format!(" ({label})")).unwrap_or_default();
        format!("{}–{}{label}", time(one.from), time(one.to))
    };
    if all.is_empty() { "off all day".into() } else { all.iter().map(one).collect::<Vec<_>>().join(", ") }
}

/// What an automation would have done in the last days, and what it did before the change if that is something else.
fn previewed(preview: &Preview, zone: &TimeZone) -> String {
    let region = Region::from_locale("en-GB");
    let mut lines = vec![format!(
        "## The last days, replayed\nFrom {} to {}, with the recorded readings and without what people set by hand.",
        at(preview.from, zone),
        at(preview.end(), zone)
    )];
    if preview.stopped_at.is_some() {
        lines.push("It took too long and stopped there. What comes after that isn't known.".into());
    }
    lines.extend(preview.problems.iter().map(|problem| format!("- Problem: {problem}")));
    for device in preview.devices.iter().take(MOST_DEVICES) {
        lines.push(format!("- {}: {}", device.name, sum(device, preview)));
        let days = days(device, preview, zone, &region);
        let worth = days.iter().filter(|day| !device.is_different || day.is_different());
        for day in worth.take(MOST_DAYS) {
            let after = stretches(&day.after);
            lines.push(match day.is_different() {
                true => format!("  - {}: {after}. Before the change: {}", day.label, stretches(&day.before)),
                false => format!("  - {}: {after}", day.label),
            });
        }
    }
    lines.extend(preview.messages.iter().take(MOST_MESSAGES).map(|message| {
        let what = match (message.before, message.after) {
            (true, false) => "No longer sent",
            (false, true) => "New message",
            _ => "Message",
        };
        format!("- {what} to {}, {}: {}", message.to, at(message.at, zone), message.words)
    }));
    if preview.devices.is_empty() && preview.messages.is_empty() {
        lines.push("It wouldn't have done anything. If that is wrong, find out why.".into());
    }
    lines.join("\n")
}

/// What was imported from Home Assistant and waits until somebody sets it up here. Nothing if there is none.
fn waiting(all: &[WaitingAutomation]) -> String {
    if all.is_empty() {
        return String::new();
    }
    let list =
        all.iter().map(|one| format!("- “{}” ({}, id {})", one.name, about_waiting(one), one.id)).collect::<Vec<_>>();
    format!(
        "\n\n# Waiting since the import from Home Assistant\nThese don't run here. Set them up when someone asks for it: \
         open one by its name to see what it did there.\n{}",
        list.join("\n")
    )
}

/// One of them, with how to go about it.
fn old(one: &OldAutomation, written: Option<&str>) -> String {
    let means = one.means.iter().map(|meaning| format!("- `{}`: {}", meaning.name, meaning.what));
    let means = means.collect::<Vec<_>>().join("\n");
    let means = if means.is_empty() { means } else { format!("\n\nWhat the names in it are:\n{means}") };
    let on =
        if one.is_on { "" } else { " It was turned off there, so turn it off here as well after you've saved it." };
    let written = written.map_or_else(String::new, |code| {
        format!(
            "\n\nThe hub has understood all of it and would write this. If nobody wants more, let it do that with \
             house.set_up_old of use_hub:\n\n```ts\n{code}```"
        )
    });
    format!(
        "# “{}” from Home Assistant\nIt doesn't run here.{on}\n\n```yaml\n{}\n```{means}\n\n## Setting it up here\nWrite \
         what it does for people, not how it did it: often one `keep` is enough where it needed several triggers. Its devices \
         usually have the same names here. If one is missing, such as one that needs a plugin that nobody has added yet, \
         don't take another one instead: say which one is missing and leave this waiting. Name it in `replaces` of \
         save_automation, together with others that the same automation does. Tell people what is different from before.{written}",
        one.name,
        one.code.trim()
    )
}

#[derive(Deserialize, JsonSchema)]
pub struct OpenInput {
    /// The name or id of one that exists, to see its code, what its rules are doing now, what it did last and its earlier
    /// versions. The same goes for one from Home Assistant that waits. Leave it out to learn how to write them and to see
    /// all that there are.
    #[serde(default)]
    name: Option<String>,
}

pub struct OpenAutomations;

impl Job for OpenAutomations {
    type Input = OpenInput;
    const NAME: &'static str = "open_automations";
    const ABOUT: &'static str = "What the house does automatically: rules such as a lamp that goes on when someone comes \
        in, values that people set such as a vacation mode, and virtual devices such as a thermostat made of a plug and a \
        sensor. Without a name, it explains how to write them and lists all that there are. With a name, you see one of \
        them, and why it did or didn't do something. Read it without a name once before you use save_automation.";
    /// Everything that a rule can use is in it.
    const LONGEST: usize = 80_000;

    fn title(input: &Self::Input) -> String {
        match &input.name {
            Some(name) => format!("Checking the automation “{name}”"),
            None => "Looking at the automations".into(),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let (automations, who) = (&account.hub.automations, who(account).await?);
        let all = automations.list(&who).await?;
        let Some(name) = input.name else {
            let list = all.iter().map(|one| {
                let about = if one.about.is_empty() { String::new() } else { format!(" {}", one.about) };
                format!("- “{}” ({}, {}, id {}).{about}", one.name, seen_by(one.audience), state(one), one.id)
            });
            let list = list.collect::<Vec<_>>().join("\n");
            let list = if list.is_empty() { "There are none yet." } else { &list };
            let waiting = waiting(&automations.waiting(&who).await?);
            let guide = automations.guide().await?;
            // What a personal one is called can already say something about somebody.
            let secrecy = all.iter().fold(Secrecy::Open, |secrecy, one| secrecy.and(one.audience.into()));
            let told = Output::new(format!("{guide}\n\n# The automations of this home\n{list}{waiting}"), secrecy);
            return Ok(match notes::all_about(work, Used::Automations).await? {
                Some(notes) => notes.before(work, told),
                None => told,
            });
        };
        let known = find(&all, &name)?;
        if known.is_none()
            && let Some((_, one, written)) = automations.waiting_one(&who, name.trim()).await?
        {
            return Ok(Output::new(old(&one, written.as_deref()), Audience::Home));
        }
        let one = there(&all, &name)?;
        let inside = automations.look(&who, one.id).await?;
        let zone = at_home(account).await?;
        let versions = inside.versions.iter().map(|version| {
            let by = if version.by_assistant { "you" } else { "a person or the hub" };
            let on = if version.is_on { "" } else { ", turned off" };
            format!("- {} {}, by {by}{on}: {}", version.id, at(version.at, &zone), version.why)
        });
        let mut text = format!(
            "# {}\nid: {}\nfile: {}\nwho sees it: {}\nabout: {}\n\n```ts\n{}\n```\n\n{}{}\n\n## Versions, the newest first\n{}",
            one.name,
            one.id,
            inside.automation.file,
            seen_by(one.audience),
            one.about,
            inside.code,
            made(account, &inside).await?,
            doing(&inside, &zone),
            versions.collect::<Vec<_>>().join("\n")
        );
        text.push_str(&match automations.tests(&who, one.id).await {
            Ok(all) => tests(&all),
            Err(error) => format!("\n\n## Its tests\nThey couldn't run: {error}"),
        });
        if !inside.mistakes.is_empty() {
            text.push_str(&format!("\n\n## What is wrong in the code\n{}", mistakes(&inside.code, &inside.mistakes)));
        }
        let told = Output::new(text, one.audience);
        Ok(match notes::about(work, Used::Automations).await? {
            Some(notes) => notes.before(work, told),
            None => told,
        })
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// What people see in the app, such as "Night lights". An automation with this name or id is changed, otherwise it is
    /// a new one.
    name: String,
    /// Who can see and change a new one. home, unless it is about something that others shouldn't know. What it does in the
    /// house reaches everyone in any case.
    #[serde(default)]
    place: Option<Place>,
    #[serde(default)]
    rename_to: Option<String>,
    /// What it does and why, in one or two sentences for people, without code words. Needed for a new one, and whenever it
    /// isn't true any more.
    #[serde(default)]
    about: Option<String>,
    /// The whole file in TypeScript. Needed for a new one.
    #[serde(default)]
    code: Option<String>,
    /// Instead of the code, replaces parts of the file there is, or of the one that you gave last and that had mistakes.
    #[serde(default)]
    edits: Vec<Edit>,
    /// Instead of the code, brings back this earlier version.
    #[serde(default)]
    go_back_to: Option<Uuid>,
    /// false turns it off, and true on again.
    #[serde(default)]
    is_on: Option<bool>,
    /// true changes nothing: you only see what it would have done in the last days, next to how it is now. To save it then,
    /// leave out code and edits.
    #[serde(default)]
    only_try: bool,
    /// What was imported from Home Assistant and waits, by its name, if this automation does it from now on. It doesn't
    /// wait any more then.
    #[serde(default)]
    replaces: Vec<String>,
    /// What is new, in one sentence for people.
    why: String,
}

/// Under which name the code of one waits that has mistakes. A page can be called the same.
fn draft_name(name: &str) -> String {
    format!("automation {}", name.trim())
}

/// The code that a call to save something means. None if it stays as it is.
async fn code(work: &Work, input: &SaveInput, before: Option<&AutomationInside>) -> Result<Option<String>, Failure> {
    let waits = draft(work, &draft_name(&input.name));
    match (before, &input.code, input.go_back_to, input.edits.is_empty()) {
        (_, Some(code), None, true) => Ok(Some(code.clone())),
        (_, None, None, false) if waits.is_some() => edited(&waits.unwrap_or_default(), &input.edits).map(Some),
        (Some(before), None, None, false) => edited(&before.code, &input.edits).map(Some),
        (Some(before), None, Some(version), true) => {
            let version = before.versions.iter().find(|one| one.id == version);
            version.map(|one| Some(one.code.clone())).ok_or_else(|| Failure("There is no such version".into()))
        }
        // What it has tried before.
        (before, None, None, true) if waits.is_some() && saves_only(input, before.is_some()) => Ok(waits),
        (Some(_), None, None, true) => Ok(None),
        (None, None, ..) => Err(Failure("There is no automation with this name yet, so it needs code".into())),
        _ => Err(Failure("Give only one of code, edits and go_back_to".into())),
    }
}

/// Whether nothing else is asked for that a call without code could mean.
fn saves_only(input: &SaveInput, is_there: bool) -> bool {
    input.is_on.is_none() && input.rename_to.is_none() && !(is_there && input.about.is_some())
}

/// Whether others at home could read something that this code says, although only one person sees the code: in a message,
/// or in what another file shows to everyone.
fn may_tell(code: &str) -> bool {
    ["tell", "./", "* as", "import("].iter().any(|way| code.contains(way))
}

pub struct SaveAutomationJob;

impl Job for SaveAutomationJob {
    type Input = SaveInput;
    const NAME: &'static str = "save_automation";
    const ABOUT: &'static str = "Makes or changes something that the house does by itself, or turns it off and on. It runs \
        from then on without you and without the internet. Use it when something should happen again and again or as soon as \
        something else happens in the house. Read open_automations first. The hub checks the code and runs its tests before \
        it saves it, and you get the mistakes with their lines to correct them. Afterwards you see what each rule is doing now, and \
        what it would have done in the last days. Compare that with what the person wants, and correct it if it isn't the \
        same. People can undo it.";
    const CHANGES: bool = true;
    const BUILDS: &[&str] = &["code", "edits"];
    const UNASKED: Option<Area> = Some(Area::Devices);
    const CARE: Option<ChildArea> = Some(ChildArea::Devices);

    fn title(input: &Self::Input) -> String {
        match input.is_on {
            _ if input.only_try => format!("Trying a change of the automation “{}”", input.name),
            Some(false) => format!("Turning off the automation “{}”", input.name),
            _ if input.code.is_some() => format!("Saving the automation “{}”", input.name),
            _ => format!("Changing the automation “{}”", input.rename_to.as_ref().unwrap_or(&input.name)),
        }
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        if input.only_try {
            return Ok(None);
        }
        let automations = &work.account.hub.automations;
        let who = who(&work.account).await?;
        let known = find(&automations.list(&who).await?, &input.name)?;
        let before = match &known {
            Some(known) => Some(automations.look(&who, known.id).await?),
            None => None,
        };
        // It stays where it is.
        let mut places = vec![match known {
            Some(known) => Spot::There(known.audience),
            None => input.place.clone().unwrap_or(Place::Home).find(&work.account).await?,
        }];
        // Whatever is wrong with it, the call itself says.
        let code = code(work, input, before.as_ref()).await.ok().flatten();
        if code.is_some_and(|code| may_tell(&code)) && places[0] != Spot::HOME {
            places.push(Spot::HOME);
        }
        let details = [input.about.as_deref(), Some(&input.why)].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
        let code = input.code.clone().unwrap_or_else(|| new_parts(&input.edits));
        let exactly = Exactly { details, code, ..Exactly::default() };
        sharing(work, &places, |who| format!("Save the automation “{}” for {who}?", input.name), exactly).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let automations = &account.hub.automations;
        if input.code.is_some() || !input.edits.is_empty() {
            notes::before_a_change(work, Used::Automations).await?;
        }
        let known = find(&automations.list(&who(account).await?).await?, &input.name)?;
        let place = match (&known, &input.place) {
            (Some(known), _) => known.audience,
            (None, Some(Place::Private)) if account.chat().is_some() => {
                return Err(Failure("From a chat you can only make automations for everyone at home".into()));
            }
            (None, place) => match place.clone().unwrap_or(Place::Home).find(account).await? {
                // A group is only made for something that is there afterwards.
                Spot::New(_) if input.only_try => Audience::Private,
                spot => spot.made(account).await?,
            },
        };
        if known.is_none() && !input.only_try && input.about.as_ref().is_none_or(|about| about.trim().is_empty()) {
            return Err(Failure("A new automation needs a sentence about what it does".into()));
        }
        // After a group was made for it.
        let who = who(account).await?;
        let before = match &known {
            Some(known) => Some(automations.look(&who, known.id).await?),
            None => None,
        };
        if let Some(before) = before.as_ref().filter(|_| !input.only_try && !work.may_replace(Area::Devices)) {
            // It may go on with what it has just made itself.
            let newest = before.versions.first().map(|version| version.id).unwrap_or_default();
            if !work.has_made(newest).await? {
                return Err(Failure(
                    "Nothing was changed. This automation is in use already, and nobody has asked for this. Make it a part \
                     of what you suggest, or do without."
                        .into(),
                ));
            }
        }
        let mut replaces = Vec::new();
        for name in &input.replaces {
            let old = automations.waiting_one(&who, name.trim()).await?;
            let (old, ..) = old.ok_or_else(|| Failure(format!("Nothing called “{name}” waits from Home Assistant")))?;
            replaces.push(old);
        }
        let code = code(work, &input, before.as_ref()).await?;
        let name = input.rename_to.clone().or_else(|| known.is_none().then(|| input.name.clone()));
        let zone = at_home(account).await?;
        let id = known.as_ref().map(|known| known.id);
        let mut tried = String::new();
        if input.only_try {
            let new = code.clone().or_else(|| Some(before.as_ref()?.code.clone())).unwrap_or_default();
            keep_draft(work, &draft_name(&input.name), Some(new.clone()));
            let checked = automations.check(&who, &CheckAutomation { id, audience: place, code: new.clone() }).await?;
            if !checked.mistakes.is_empty() {
                return Err(Failure(format!("This has mistakes:\n{}", mistakes(&new, &checked.mistakes))));
            }
            tried = tests(&checked.tests);
        }
        // Afterwards nobody knows any more what it would have done before.
        let replayed = match code.is_some() || input.is_on.is_some() || input.only_try {
            true => {
                let ask = AskPreview { id, audience: place, code: code.clone(), is_on: input.is_on, days: None };
                Some(automations.preview(&who, &ask).await)
            }
            false => None,
        };
        if input.only_try {
            let preview = replayed.transpose()?.unwrap_or_default();
            return Ok(Output::new(
                format!(
                    "Nothing was saved yet. To save it, leave out code and edits.{tried}\n\n{}",
                    previewed(&preview, &zone)
                ),
                place,
            ));
        }
        let new = SaveAutomation {
            id,
            name,
            about: input.about,
            code: code.clone(),
            is_on: input.is_on,
            why: input.why,
            audience: Some(place),
            anyway: false,
        };
        let Saved { version, automation, checked } = automations.save(&who, new).await?;
        let Some(automation) = automation else {
            let code = code.or(before.map(|before| before.code)).unwrap_or_default();
            keep_draft(work, &draft_name(&input.name), Some(code.clone()));
            return Err(Failure(format!(
                "Nothing was saved, because of these mistakes:\n{}\nCorrect them with edits, without the whole code.",
                mistakes(&code, &checked.mistakes)
            )));
        };
        keep_draft(work, &draft_name(&input.name), None);
        for old in replaces {
            automations.is_done(&who, old, Some(automation.id)).await?;
        }
        let Some(version) = version else { return Ok("Nothing is different, so nothing was saved.".into()) };
        let how = if known.is_some() { How::Changed } else { How::Added };
        let thing = ChangedThing::new(how, "automation", automation.id, &*automation.name);
        work.can_go_back(Back::Automation { version }, vec![thing]).await?;
        tokio::time::sleep(A_MOMENT).await;
        let now = doing(&automations.look(&who, automation.id).await?, &zone);
        let replayed = replayed.and_then(Result::ok).map(|preview| format!("\n\n{}", previewed(&preview, &zone)));
        let (id, replayed) = (automation.id, replayed.unwrap_or_default());
        let (unchecked, tests) = (unchecked(&checked), tests(&checked.tests));
        Ok(Output::new(format!("Saved. Its id is {id}.{unchecked}\n\n{now}{tests}{replayed}"), place))
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct RemoveInput {
    /// Its name or id.
    name: String,
    /// The reason, in one sentence.
    why: String,
}

pub struct RemoveAutomation;

impl Job for RemoveAutomation {
    type Input = RemoveInput;
    const NAME: &'static str = "remove_automation";
    const ABOUT: &'static str = "Deletes something that the house does by itself, together with the values and virtual \
        devices that it has. To stop it for a while, turn it off with save_automation.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Devices);
    const CARE: Option<ChildArea> = Some(ChildArea::Devices);

    fn cannot_undo(work: &Work, _: &Self::Input) -> Option<String> {
        (!work.may_replace(Area::Devices)).then(|| "This is something that the house does for people".into())
    }

    fn title(input: &Self::Input) -> String {
        format!("Deleting the automation “{}”", input.name)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let automations = &work.account.hub.automations;
        let who = who(&work.account).await?;
        let known = there(&automations.list(&who).await?, &input.name)?;
        let version = automations.remove(&who, known.id, input.why.trim()).await?;
        let thing = ChangedThing::new(How::Deleted, "automation", known.id, &*known.name);
        work.can_go_back(Back::Automation { version }, vec![thing]).await?;
        Ok("Deleted.".into())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn it_reads_what_a_rule_is_doing() {
        let then: Timestamp = "2026-12-24T07:00:00Z".parse().unwrap();
        let motion = Reason {
            device_name: Some("Hall sensor".into()),
            state: Some("hasMotion".into()),
            value: json!(true),
            since: Some(then),
            ..Reason::default()
        };
        let keeps = Reason {
            device_name: Some("Hall lamp".into()),
            state: Some("isOn".into()),
            value: json!(true),
            because: vec![motion],
            ..Reason::default()
        };
        let mut now = RuleNow { kind: RuleKind::Keep, line: Some(6), keeps: Some(keeps), ..RuleNow::default() };
        let mut lines = Vec::new();
        rule(&now, &clock::zone("Europe/Oslo"), &mut lines);
        assert_eq!(lines[0], "- line 6, keep: keeps Hall lamp isOn = true");
        assert!(lines[1].starts_with("  - Hall sensor hasMotion = true, since "), "{lines:?}");
        now.decided_by = Some("Away".into());
        lines.clear();
        rule(&now, &TimeZone::UTC, &mut lines);
        assert!(lines[0].ends_with("isOn = true. It has no effect now, because “Away” comes first"), "{lines:?}");

        let event = Reason {
            label: Some("Every day at 08:00".into()),
            is_event: true,
            changes_at: Some(then),
            ..Reason::default()
        };
        assert!(said(&event, &clock::zone("Europe/Oslo")).starts_with("Every day at 08:00, the next time "));
        assert_eq!(said(&Reason { changes_at: None, ..event }, &TimeZone::UTC), "Every day at 08:00");
    }

    #[test]
    fn a_personal_one_that_talks_to_others_is_known() {
        assert!(!may_tell("import { keep } from \"home\";\nkeep(lamp.isOn, () => true);"));
        assert!(may_tell("import { tell as say } from \"home\";\nsay(\"Anna\", \"…\");"));
        assert!(may_tell("import * as home from \"home\";\nhome[\"te\" + \"ll\"](\"Anna\", \"…\");"));
        assert!(may_tell("import { note } from \"./board\";\nnote.set(\"…\");"));
    }

    #[test]
    fn mistakes_come_with_their_line() {
        let wrong = Mistake { line: 2, column: 1, words: "There is no lamp".into() };
        let elsewhere = Mistake { line: 0, column: 0, words: "“house” uses this".into() };
        let said = mistakes("one\n  lamp.turnOn();\n", &[wrong, elsewhere]);
        assert_eq!(said, "- Line 2: There is no lamp\n  `lamp.turnOn();`\n- “house” uses this");
    }
}
