//! Tools that a conversation does without until it needs them.
//!
//! The model reads what every tool is for and takes before each conversation. That costs money and time, and the more there
//! are, the harder it is to choose. So only what nearly every question needs is there from the start. The others are in
//! groups, and one line about each group is enough to know when to open it. What the AI has to know about them comes
//! with them, see [`crate::guides`].
//!
//! A task does the same work again and again. So each time begins with the groups that it needed the last times, and with
//! those for the kinds of things that it is about.

use std::collections::HashSet;

use hub_ai::ToolDefinition;
use hub_protocol::{ai::ConversationKind, plan::PLAN, wiki::Topic};

use super::{
    ASK_WHO_SEES, Failure, Job, Kit, OPEN, Output, Tool, Work, ask, attach, automation, browser, computer, copy, data,
    delegate, device, element, event, feature, field, house, is_offered, kits, letter, library, loose, map, memory,
    message, offered, own, page, places, plugin, project, schedule, screen, script, served, tell, thread, visit,
    whereabouts,
};
use crate::{account::Account, books::Talk, deeds, guides::Guide};

struct Group {
    name: &'static str,
    /// When to open it. Paid for in every conversation, so it is short.
    about: &'static str,
    tools: &'static [&'static str],
    /// What the AI is told as soon as it is open.
    guides: &'static [Guide],
    /// A task about these kinds of things has it open each time from the start.
    kinds: &'static [&'static str],
}

/// The groups that this tool comes with.
fn with(tool: &str) -> impl Iterator<Item = &'static Group> {
    GROUPS.iter().filter(move |group| group.tools.contains(&tool))
}

impl Group {
    /// Everything that is there once it is open. Whoever is told how to choose for whom something is can also ask, and
    /// whoever changes something that people attach files to can do that as well. Work with many steps has a plan.
    fn opens(&self) -> impl Iterator<Item = &'static str> + use<> {
        let asks = self.guides.contains(&Guide::Audience).then_some(ASK_WHO_SEES);
        let attaches = [EVENTS, TO_DOS, PEOPLE, FILES, WIKI].contains(&self.name).then_some(ATTACH);
        let plans = OF_LONG_WORK.contains(&self.name).then_some(PLAN);
        self.tools.iter().copied().chain(asks).chain(attaches).chain(plans)
    }

    /// Whether somebody who uses these tools has it open. A tool that comes with several groups only counts for the first of
    /// them if none of them has a tool of its own in use, so that opening one does not bring what the others need.
    fn is_opened_by(&self, is_used: impl Fn(&str) -> bool) -> bool {
        let has_own = |group: &Group| group.tools.iter().any(|tool| is_used(tool) && with(tool).count() == 1);
        let is_first = |tool: &str| with(tool).next().is_some_and(|first| first.name == self.name);
        has_own(self) || self.tools.iter().any(|tool| is_used(tool) && !with(tool).any(has_own) && is_first(tool))
    }

    fn is_open(&self, talk: &Talk) -> bool {
        let is_about = |kind: &&str| talk.about.iter().any(|one| one == kind);
        // Whatever it noticed is somewhere in the data, also once people want what it suggested.
        let is_idea =
            talk.shown.task.is_none() && matches!(talk.shown.kind, ConversationKind::Idea | ConversationKind::Task);
        let was_used = |tool: &str| talk.used.iter().any(|one| one == tool);
        talk.is_run() && (self.kinds.iter().any(is_about) || self.is_opened_by(was_used))
            // Most of what comes in belongs into one of these. What somebody uploads is only put away.
            || talk.source.as_ref().is_some_and(|topic| match *topic == Topic::files() {
                true => self.name == FILES,
                false => [EVENTS, FILES, WIKI].contains(&self.name),
            })
            // Most of what it does by itself belongs into one of these. With only the databases at hand, small models write
            // events and tasks with SQL, which they rarely get right.
            || [DATA, EVENTS, TO_DOS].contains(&self.name) && is_idea
            // Setting up a task means changing it.
            || self.name == TASKS && talk.shown.task.is_some() && !talk.is_run()
            || self.name == PROJECTS && talk.shown.project.is_some()
            // It has one of these tools, for the others that work on the same thing.
            || self.name == HELPERS && talk.shown.kind == ConversationKind::Helper
            || [PYTHON, COMPUTER].contains(&self.name) && talk.is_in_a_folder
    }
}

/// The groups that decide what the AI is told about the home.
pub const DATA: &str = "data";
pub const DESIGN: &str = "design";
pub const SCREENS: &str = "screens";
pub const HOUSE: &str = "house";
pub const AUTOMATIONS: &str = "automations";
pub const PLUGINS: &str = "plugins";
pub const WIKI: &str = "wiki";
pub const BROWSER: &str = "browser";
pub const HELPERS: &str = "helpers";
pub const FEATURES: &str = "feature_requests";
pub const EVENTS: &str = "events";
pub const CALENDARS: &str = "calendars";
pub const TO_DOS: &str = "to_dos";
const PEOPLE: &str = "people";
const FILES: &str = "files";
const TASKS: &str = "tasks";
const PROJECTS: &str = "projects";
const PYTHON: &str = "python";
const COMPUTER: &str = "computer";

/// Whoever opens one of these mostly has several things to do.
const OF_LONG_WORK: &[&str] = &[PYTHON, COMPUTER, SCREENS, PLUGINS, WIKI, BROWSER, HELPERS, PROJECTS];

/// The tool for one of the [`deeds::PARTS`].
const fn of(part: usize) -> &'static str {
    deeds::PARTS[part].tool
}

const GROUPS: &[Group] = &[
    Group {
        name: PYTHON,
        about: "run Python: read any file, calculate with data, and make charts, documents, spreadsheets and other files",
        tools: super::ON_THE_HUB,
        guides: &[Guide::Making],
        kinds: &[],
    },
    Group {
        name: COMPUTER,
        about: "make websites, apps and programs, and run any command on their computers",
        tools: &[
            <computer::ListFiles as Job>::NAME,
            <computer::ReadFile as Job>::NAME,
            <computer::SearchFiles as Job>::NAME,
            <computer::WriteFile as Job>::NAME,
            <computer::EditFile as Job>::NAME,
            <computer::RunCommand as Job>::NAME,
            <computer::LookAtRunning as Job>::NAME,
            <computer::StopRunning as Job>::NAME,
            <computer::UsePage as Job>::NAME,
            <computer::UseComputer as Job>::NAME,
            <copy::CopyFiles as Job>::NAME,
        ],
        guides: &[Guide::Coding],
        kinds: &[],
    },
    Group {
        name: DATA,
        about: "everything else that they keep track of: read, add and change it with SQL",
        tools: &[
            <data::DescribeData as Job>::NAME,
            <data::Query as Job>::NAME,
            <data::ChangeData as Job>::NAME,
            <field::SaveField as Job>::NAME,
        ],
        guides: &[Guide::Data, Guide::Audience],
        kinds: &[],
    },
    Group {
        name: EVENTS,
        about: "add, change, move and delete calendar events, and attach files to them",
        tools: &[<event::SaveEvent as Job>::NAME, <event::DeleteEvent as Job>::NAME],
        guides: &[],
        kinds: &["event"],
    },
    Group {
        name: TO_DOS,
        about: "any list, such as chores, shopping or packing, on the page To-do: make, add, assign, tick off",
        tools: &[of(deeds::TO_DOS)],
        guides: &[],
        kinds: &["to_dos"],
    },
    Group {
        name: CALENDARS,
        about: "whole calendars: add, follow, combine, holidays. Also guests of events",
        tools: &[of(deeds::CALENDARS)],
        guides: &[Guide::Audience],
        kinds: &[],
    },
    Group {
        name: PEOPLE,
        about: "whoever they know, organizations and groups, with any detail",
        tools: &[of(deeds::PEOPLE), of(deeds::GROUPS), <field::SaveField as Job>::NAME],
        guides: &[Guide::Audience],
        kinds: &["person", "organization"],
    },
    Group {
        name: "posts",
        about: "posts, also of friends in other homes, and notes on the wall, such as where someone is",
        tools: &[of(deeds::POSTS)],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: "sharing",
        about: "share a calendar, album, file, screen, list or page, at home or with another home",
        tools: &[of(deeds::SHARING)],
        guides: &[Guide::Audience],
        kinds: &[],
    },
    Group {
        name: "history",
        about: "what happened and who changed what, and undo it",
        tools: &[of(deeds::HISTORY)],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: "app",
        about: "the app itself: pages, Home, notices, muted chats",
        tools: &[of(deeds::APP)],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: "hub",
        about: "the hub: name, updates, backups, access from anywhere, signed-in devices, connected accounts and apps",
        tools: &[of(deeds::HUB)],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: "assistant",
        about: "yourself: name, models, costs, what you do unasked, renaming and deleting chats",
        tools: &[of(deeds::ASSISTANT)],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: DESIGN,
        about: "for show: all its parts, and how to build what none of them does, as a design or a program that can do what \
            any app can, and save it",
        tools: &[<element::PreviewDesign as Job>::NAME, <element::SaveElement as Job>::NAME],
        guides: &[Guide::Parts, Guide::Designing, Guide::Programming],
        kinds: &[],
    },
    Group {
        name: TASKS,
        about: "reminders, and whatever you do later, regularly or when something happens: set, change",
        tools: &[<schedule::CreateSchedule as Job>::NAME, <schedule::ChangeSchedule as Job>::NAME],
        guides: &[Guide::LaterWork],
        kinds: &[],
    },
    Group {
        name: "messages",
        about: "write to someone at home or ask them something, notify the person or ask them to choose",
        tools: &[<message::SendMessage as Job>::NAME, <ask::AskPerson as Job>::NAME, <ask::Notify as Job>::NAME],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: "letters",
        about: "a letter, invoice, invitation or school note that they give you: open it at once for events, reminders \
            and tasks in it",
        tools: &[<letter::ReadLetter as Job>::NAME, of(deeds::LETTERS)],
        guides: &[],
        kinds: &["mail", "file"],
    },
    Group {
        name: "mail",
        about: "their email: organize, reply, write, send, answer invitations",
        tools: super::OF_THE_MAIL,
        guides: &[],
        kinds: &["mail"],
    },
    Group {
        name: "mail_settings",
        about: "mailboxes, drafts, rules for incoming mail, blocked senders, newsletters, automatic replies",
        tools: super::OF_THE_MAILBOX,
        guides: &[],
        kinds: &[],
    },
    Group {
        name: FILES,
        about: "organize, rename, save, attach and like photos, videos and files, also from emails and chats",
        tools: &[
            <library::ChangeFiles as Job>::NAME,
            <library::ArrangePhotos as Job>::NAME,
            <loose::KeepFile as Job>::NAME,
            of(deeds::PHOTOS),
        ],
        guides: &[Guide::Audience],
        kinds: &["photo", "video", "file", "album"],
    },
    Group {
        name: HOUSE,
        about: "lights, heating, locks and other devices: use, add, share, update, remove, find problems. Also plugins",
        tools: &[
            <house::UseDevices as Job>::NAME,
            <device::LookAtDevice as Job>::NAME,
            <thread::LookAtThread as Job>::NAME,
            <plugin::UsePlugin as Job>::NAME,
            of(deeds::HOUSE),
        ],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: "rooms",
        about: "rooms and floors, what keeps them warm, scenes, weekly schedules of devices",
        tools: &[of(deeds::ROOMS)],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: "electricity",
        about: "what electricity costs when, and which device uses how much",
        tools: &[of(deeds::ELECTRICITY)],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: AUTOMATIONS,
        about: "what the house does by itself: rules, modes, virtual devices",
        tools: &[
            <automation::OpenAutomations as Job>::NAME,
            <automation::SaveAutomationJob as Job>::NAME,
            <automation::RemoveAutomation as Job>::NAME,
        ],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: "map",
        about: "weather, places, businesses, directions, and where people are now",
        tools: &[<map::FindPlaces as Job>::NAME, <whereabouts::WhereAreThey as Job>::NAME, of(deeds::PLACES)],
        guides: &[],
        kinds: &["event", "place"],
    },
    Group {
        name: WIKI,
        about: "write wiki pages about what you know or how you do something, forget something",
        tools: &[<page::WritePage as Job>::NAME, <memory::Forget as Job>::NAME],
        guides: &[Guide::Wiki, Guide::Audience],
        kinds: &[],
    },
    Group {
        name: SCREENS,
        about: "build new screens for the app: trackers, plans, boards",
        tools: &[
            <screen::OpenScreen as Job>::NAME,
            <screen::SaveScreen as Job>::NAME,
            <screen::RemoveScreen as Job>::NAME,
        ],
        guides: &[Guide::Building],
        kinds: &[],
    },
    Group {
        name: PLUGINS,
        about: "connect another service or smart home, such as Home Assistant",
        tools: &[<plugin::LookAtPlugins as Job>::NAME, <plugin::SavePlugin as Job>::NAME],
        guides: &[Guide::Building],
        kinds: &[],
    },
    Group {
        name: FEATURES,
        about: "note what neither you nor this app can do yet, or what someone wants changed in it",
        tools: &[<feature::RequestFeature as Job>::NAME],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: BROWSER,
        about: "a real browser: order, book and fill in forms on websites, also in their own accounts, such as bank, \
            school or shop, and read pages that open cannot",
        tools: &[
            <visit::VisitSite as Job>::NAME,
            <browser::BrowserOpen as Job>::NAME,
            <browser::BrowserUse as Job>::NAME,
            <browser::BrowserLook as Job>::NAME,
            <browser::BrowserConfirm as Job>::NAME,
            <browser::BrowserTakeOver as Job>::NAME,
            <browser::BrowserSites as Job>::NAME,
        ],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: PROJECTS,
        about: "make and change projects that they work on for longer",
        tools: &[<project::SaveProject as Job>::NAME],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: "scripts",
        about: "calculations, many similar steps or hundreds of texts in one go",
        tools: &[<script::RunScript as Job>::NAME],
        guides: &[],
        kinds: &[],
    },
    Group {
        name: HELPERS,
        about: "helpers for big parts of the work, also with another model, and messages to other chats",
        tools: &[<delegate::Delegate as Job>::NAME, <tell::Tell as Job>::NAME],
        guides: &[],
        kinds: &[],
    },
];

pub const OPEN_TOOLS: &str = <OpenTools as Job>::NAME;
const ATTACH: &str = <attach::Attach as Job>::NAME;

/// The tools of this conversation, and which of them are only there on request.
pub fn definitions(account: &Account, talk: &Talk) -> Vec<ToolDefinition> {
    let (groups, open) = (closed(account, talk), Open::now(account, talk, &HashSet::new()));
    let kits = kits(account, talk);
    let define = |tool: &'static dyn Tool| {
        let mut definition = tool.definition();
        if (tool.is_on_the_computer() || tool.name() == delegate::Delegate::NAME) && !talk.has_choice {
            computer::without_choice(&mut definition.input);
        }
        if tool.name() == OPEN_TOOLS {
            for group in &groups {
                definition.description.push_str(&format!("\n- {}: {}", group.name, group.about));
            }
            for kit in kits.iter().filter(|kit| !kit.is_open(talk)) {
                definition.description.push_str(&format!("\n- {}: {}", kit.name(), kit.about()));
            }
        } else if tool.name() == OPEN {
            definition.description.push_str(&places(account, talk));
        }
        let comes_with = |group: &Group| group.opens().any(|name| name == tool.name());
        // Some come with several groups, and one of them is enough.
        definition.on_request = groups.iter().copied().any(comes_with) && !open.groups.iter().copied().any(comes_with);
        definition
    };
    let served = kits.iter().flat_map(|kit| {
        let on_request = !kit.is_open(talk);
        kit.tools.iter().map(move |tool| ToolDefinition { on_request, ..tool.definition() })
    });
    let has_more = !groups.is_empty() || kits.iter().any(|kit| !kit.is_open(talk));
    let own = offered(account, talk).filter(|tool| tool.name() != OPEN_TOOLS || has_more).map(define);
    own.chain(served).collect()
}

/// What it can also do as soon as somebody wants what it suggests, one line for each group of tools. Until then it has no
/// tool for any of it, and would think that it cannot offer that.
pub fn once_wanted(account: &Account, talk: &Talk) -> Vec<&'static str> {
    let mut wanted = talk.clone();
    wanted.shown.kind = ConversationKind::Task;
    let comes_then = |name: &&str| {
        own(name).is_some_and(|tool| {
            tool.changes() && is_offered(tool, account, &wanted) && !is_offered(tool, account, talk)
        })
    };
    let groups = GROUPS.iter().filter(|group| group.tools.iter().any(|name| comes_then(&name)));
    groups.map(|group| group.about).collect()
}

/// The groups that are only there on request.
fn closed(account: &Account, talk: &Talk) -> Vec<&'static Group> {
    // Whoever looks after the wiki has few tools and needs all of them.
    let is_tidying = talk.shown.kind == ConversationKind::Tidying;
    let is_closed = |group: &&Group| !is_tidying && !group.is_open(talk) && !in_group(group, account, talk).is_empty();
    GROUPS.iter().filter(is_closed).collect()
}

/// What is open in a conversation by now.
pub struct Open {
    groups: Vec<&'static Group>,
    connectors: Vec<Kit>,
    talks_to_somebody: bool,
}

impl Open {
    /// `in_use` are the tools that were opened or used in it so far.
    pub fn now(account: &Account, talk: &Talk, in_use: &HashSet<String>) -> Self {
        let closed = closed(account, talk);
        let is_open = |group: &&Group| {
            let is_closed = closed.iter().any(|one| one.name == group.name);
            !in_group(group, account, talk).is_empty()
                && (!is_closed || group.is_opened_by(|tool| in_use.contains(tool)))
        };
        let groups = GROUPS.iter().filter(is_open).collect();
        let mut connectors = kits(account, talk);
        connectors.retain(|kit| kit.is_open(talk) || in_use.iter().any(|name| kit.has(name)));
        Self { groups, connectors, talks_to_somebody: talk.shown.kind == ConversationKind::Chat }
    }

    pub fn connectors(&self) -> &[Kit] {
        &self.connectors
    }

    pub fn has(&self, name: &str) -> bool {
        self.groups.iter().any(|group| group.name == name)
    }

    /// What the AI has to be told by now.
    pub fn guides(&self) -> Vec<Guide> {
        let mut guides = Vec::new();
        let always = (!self.talks_to_somebody).then_some(Guide::LaterWork);
        for guide in self.groups.iter().flat_map(|group| group.guides).copied().chain(always) {
            if !guides.contains(&guide) {
                guides.push(guide);
            }
        }
        guides
    }
}

fn in_group(group: &Group, account: &Account, talk: &Talk) -> Vec<&'static str> {
    let is_there = |name: &&'static str| own(name).is_some_and(|tool| is_offered(tool, account, talk));
    let has_any = group.tools.iter().any(is_there);
    group.opens().filter(is_there).filter(|_| has_any).collect()
}

/// How the result begins that has opened tools. Their names are on the same line.
const OPENED: &str = "These are ready to use now: ";

/// The tools that this result has opened.
pub fn opened_by(output: &str) -> Vec<String> {
    let names = output.strip_prefix(OPENED).and_then(|names| names.lines().next()).unwrap_or_default();
    let words = names.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    let is_tool =
        |word: &&str| served::is_served(word) || GROUPS.iter().any(|group| group.opens().any(|tool| tool == *word));
    words.filter(is_tool).map(str::to_owned).collect()
}

/// Whether both are the same name, as in “To-do” and “to_dos”.
fn is_same(name: &str, wanted: &str) -> bool {
    let plain = |text: &str| -> String {
        let text: String = text.to_lowercase().chars().filter(|sign| sign.is_alphanumeric()).collect();
        text.trim_end_matches('s').into()
    };
    plain(name) == plain(wanted)
}

/// The group that somebody means who takes it for a page or a file.
pub fn group_called(name: &str) -> Option<&'static str> {
    GROUPS.iter().map(|group| group.name).find(|group| is_same(group, name))
}

pub struct OpenTools;

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct OpenToolsInput {
    groups: Vec<String>,
}

impl Job for OpenTools {
    type Input = OpenToolsInput;
    const NAME: &'static str = "open_tools";
    const ABOUT: &'static str = "Loads more tools, which then stay in this conversation. Name all groups that the request \
        needs at once:";

    fn title(_: &Self::Input) -> String {
        "Loading tools".into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let mut names: Vec<String> = vec![];
        let mut lists = vec![];
        let mut unknown = vec![];
        let kits = kits(&work.account, &work.talk);
        for wanted in &input.groups {
            if let Some(kit) = kits.iter().find(|kit| is_same(kit.name(), wanted)) {
                if let Some(waits) = kit.sign_in(work) {
                    return Ok(waits);
                }
                match kit.open() {
                    Ok(all) => names.extend(all),
                    Err(list) => lists.push(list),
                }
                continue;
            }
            if kits.iter().flat_map(|kit| &kit.tools).any(|tool| tool.name() == wanted) {
                names.push(wanted.clone());
                continue;
            }
            if is_same(PLAN, wanted) {
                names.push(PLAN.into());
                continue;
            }
            // A tool instead of its group is just as clear.
            let is_wanted =
                |group: &&Group| is_same(group.name, wanted) || group.tools.iter().any(|tool| is_same(tool, wanted));
            let group = GROUPS.iter().find(is_wanted);
            let there = group.map(|group| in_group(group, &work.account, &work.talk)).unwrap_or_default();
            if there.is_empty() {
                unknown.push(format!("“{wanted}”"));
            }
            names.extend(there.into_iter().map(str::to_owned));
        }
        if !unknown.is_empty() {
            let closed = closed(&work.account, &work.talk);
            let all: Vec<_> = closed.iter().map(|group| group.name).chain(kits.iter().map(|kit| kit.name())).collect();
            let why = format!("There is no group {}. These exist: {}", unknown.join(" or "), all.join(", "));
            if names.is_empty() && lists.is_empty() {
                return Err(Failure(why));
            }
            lists.push(why);
        }
        if names.is_empty() {
            return Ok(lists.join("\n\n").into());
        }
        let mut text = format!("{OPENED}{}", names.join(", "));
        for list in lists {
            text = format!("{text}\n\n{list}");
        }
        let has = |name: &str| names.iter().any(|one| one == name);
        if has(<computer::RunPython as Job>::NAME) || has(<computer::RunCommand as Job>::NAME) {
            // What it can do and how commands are written depends on the computer.
            let place = match work.account.place_for(&work.talk).await {
                Ok(place) => computer::described(place),
                Err(why) => why.to_string(),
            };
            text = format!("{text}\n\n{place}");
        }
        Ok(text.into())
    }
}
