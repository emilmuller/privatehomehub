//! Tools that a conversation does without until it needs them.
//!
//! The model reads what every tool is for and takes before each conversation. That costs money and time, and the more there
//! are, the harder it is to choose. So only what nearly every question needs is there from the start. The others are in
//! groups, and one line about each group is enough to know when to open it. What the AI has to know about them comes
//! with them, see [`crate::guides`].
//!
//! What works without anybody watching begins with those that are usual there, and a task also with those for the kinds of
//! things that it is about.

use std::collections::HashSet;

use hub_ai::ToolDefinition;
use hub_protocol::ai::ConversationKind;

use super::{
    Failure, Job, Output, Tool, Work, ask, browser, carry, computer, data, delegate, find, house, hub, is_offered,
    letter, library, map, memory, message, offered, page, past, piece, plugin, project, schedule, screen, script,
    skill, whereabouts,
};
use crate::{account::Account, books::Talk, guides::Guide};

struct Group {
    name: &'static str,
    /// When to open it. Paid for in every conversation, so it is short.
    about: &'static str,
    tools: &'static [&'static str],
    /// What the AI is told as soon as it is open.
    guides: &'static [Guide],
    /// A task about these kinds of things has it open each time from the start.
    kinds: &'static [&'static str],
    /// Open from the start where the AI works by itself or in a folder on somebody's computer.
    is_usual: bool,
}

impl Group {
    fn is_open(&self, talk: &Talk) -> bool {
        let is_about = |kind: &&str| talk.about.iter().any(|one| one == kind);
        let is_at_work = talk.shown.kind != ConversationKind::Chat || talk.is_in_a_folder;
        talk.is_run() && self.kinds.iter().any(is_about)
            || self.is_usual && is_at_work
            // Setting up a task means changing it.
            || self.name == TASKS && talk.shown.task.is_some() && !talk.is_run()
            || self.name == PROJECTS && talk.shown.project.is_some()
            || self.name == COMPUTER && talk.is_in_a_folder
    }
}

/// The groups that decide what the AI is told about the home.
pub const DATA: &str = "data";
pub const SCREENS: &str = "screens";
pub const HOUSE: &str = "house";
pub const PLUGINS: &str = "plugins";
pub const WIKI: &str = "wiki";
const TASKS: &str = "tasks";
const PROJECTS: &str = "projects";
const COMPUTER: &str = "computer";

const GROUPS: &[Group] = &[
    Group {
        name: COMPUTER,
        about: "make pictures, charts, documents, sounds, games, websites and programs, and run Python and any command on \
            a computer of the person",
        tools: &[
            <computer::RunPython as Job>::NAME,
            <computer::RunCommand as Job>::NAME,
            <computer::ListFiles as Job>::NAME,
            <computer::ReadFile as Job>::NAME,
            <computer::SearchFiles as Job>::NAME,
            <computer::WriteFile as Job>::NAME,
            <computer::EditFile as Job>::NAME,
            <computer::LookAtRunning as Job>::NAME,
            <computer::StopRunning as Job>::NAME,
            <computer::UsePage as Job>::NAME,
            <computer::UseComputer as Job>::NAME,
            <carry::BringFiles as Job>::NAME,
            <carry::SaveToHub as Job>::NAME,
        ],
        guides: &[Guide::Making],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: DATA,
        about: "everything they keep track of, in databases: read, add and change it with SQL",
        tools: &[<data::DescribeData as Job>::NAME, <data::Query as Job>::NAME, <data::ChangeData as Job>::NAME],
        guides: &[Guide::Data, Guide::Audience],
        kinds: &[],
        is_usual: true,
    },
    Group {
        name: "app",
        about: "what people do in the app: events and calendars, posts, comments, albums, documents, calls, settings, \
            people and their details, accounts",
        tools: &[<hub::UseHub as Job>::NAME],
        guides: &[Guide::Audience],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: "show",
        about: "a chart, table, list to tick off, event, form, choices or drawing in your answer",
        tools: &[<piece::Show as Job>::NAME],
        guides: &[],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: TASKS,
        about: "do something later, regularly or whenever something happens, also reminders, and change what you do already",
        tools: &[
            <schedule::CreateSchedule as Job>::NAME,
            <schedule::ListSchedules as Job>::NAME,
            <schedule::ChangeSchedule as Job>::NAME,
        ],
        guides: &[Guide::LaterWork],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: "people",
        about: "write to someone at home or ask them something, read the chats you are in, notify the person or ask \
            them to choose",
        tools: &[
            <message::SendMessage as Job>::NAME,
            <message::ReadChat as Job>::NAME,
            <ask::AskPerson as Job>::NAME,
            <ask::Notify as Job>::NAME,
        ],
        guides: &[],
        kinds: &[],
        is_usual: true,
    },
    Group {
        name: "letters",
        about: "a letter, invoice, invitation or school note that they give you: open it at once, it shows the events, \
            reminders and tasks in it",
        tools: &[<letter::ReadLetter as Job>::NAME],
        guides: &[],
        kinds: &["mail", "file"],
        is_usual: false,
    },
    Group {
        name: "mail",
        about: "their email: browse, read, organize, reply, write, send, answer invitations",
        tools: super::OF_THE_MAIL,
        guides: &[],
        kinds: &["mail"],
        is_usual: false,
    },
    Group {
        name: "mail_settings",
        about: "rules for incoming mail, blocked senders, newsletters, automatic replies",
        tools: super::OF_THE_MAILBOX,
        guides: &[],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: "files",
        about: "browse, organize, share and rename photos, videos and files",
        tools: &[
            <library::BrowseFiles as Job>::NAME,
            <library::ChangeFiles as Job>::NAME,
            <library::ArrangePhotos as Job>::NAME,
        ],
        guides: &[Guide::Audience],
        kinds: &["photo", "video", "file", "album"],
        is_usual: false,
    },
    Group {
        name: HOUSE,
        about: "lights, heating, locks and other devices, and what plugins do",
        tools: &[<house::UseDevices as Job>::NAME, <plugin::UsePlugin as Job>::NAME],
        guides: &[],
        kinds: &[],
        is_usual: true,
    },
    Group {
        name: "map",
        about: "places, businesses and directions, and where people are now",
        tools: &[<map::FindPlaces as Job>::NAME, <whereabouts::WhereAreThey as Job>::NAME],
        guides: &[],
        kinds: &["event", "place"],
        is_usual: false,
    },
    Group {
        name: WIKI,
        about: "read an earlier conversation, write wiki pages, save how you do something as a skill, forget something",
        tools: &[
            <past::ReadConversation as Job>::NAME,
            <page::WritePage as Job>::NAME,
            <memory::Forget as Job>::NAME,
            <skill::SaveSkill as Job>::NAME,
            <skill::RemoveSkill as Job>::NAME,
        ],
        guides: &[Guide::Wiki, Guide::Audience],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: SCREENS,
        about: "build new screens for the app: lists, trackers, plans, boards",
        tools: &[
            <screen::OpenScreen as Job>::NAME,
            <screen::SaveScreen as Job>::NAME,
            <screen::RemoveScreen as Job>::NAME,
        ],
        guides: &[Guide::Building],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: PLUGINS,
        about: "connect a smart home, a device or a service",
        tools: &[<plugin::LookAtPlugins as Job>::NAME, <plugin::SavePlugin as Job>::NAME],
        guides: &[Guide::Building],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: "browser",
        about: "a real browser, for pages that web_fetch cannot read and for clicking and typing",
        tools: &[
            <browser::BrowserOpen as Job>::NAME,
            <browser::BrowserUse as Job>::NAME,
            <browser::BrowserLook as Job>::NAME,
        ],
        guides: &[],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: PROJECTS,
        about: "projects that they work on for longer",
        tools: &[<project::LookAtProjects as Job>::NAME, <project::SaveProject as Job>::NAME],
        guides: &[],
        kinds: &[],
        is_usual: false,
    },
    Group {
        name: "scripts",
        about: "calculations, many similar steps or hundreds of texts in one go, and helpers for big independent parts",
        tools: &[<script::RunScript as Job>::NAME, <delegate::Delegate as Job>::NAME],
        guides: &[],
        kinds: &[],
        is_usual: true,
    },
];

pub const OPEN_TOOLS: &str = <OpenTools as Job>::NAME;

/// The tools of this conversation, and which of them are only there on request.
pub fn definitions(account: &Account, talk: &Talk) -> Vec<ToolDefinition> {
    let groups = closed(account, talk);
    let define = |tool: &'static dyn Tool| {
        let mut definition = tool.definition();
        if tool.name() == OPEN_TOOLS {
            for group in &groups {
                definition.description.push_str(&format!("\n- {}: {}", group.name, group.about));
            }
        }
        definition.on_request = groups.iter().any(|group| group.tools.contains(&tool.name()));
        definition
    };
    offered(account, talk).filter(|tool| tool.name() != OPEN_TOOLS || !groups.is_empty()).map(define).collect()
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
    talks_to_somebody: bool,
}

impl Open {
    /// `in_use` are the tools that were opened or used in it so far.
    pub fn now(account: &Account, talk: &Talk, in_use: &HashSet<String>) -> Self {
        let closed = closed(account, talk);
        let is_open = |group: &&Group| {
            let is_closed = closed.iter().any(|one| one.name == group.name);
            !in_group(group, account, talk).is_empty()
                && (!is_closed || group.tools.iter().any(|tool| in_use.contains(*tool)))
        };
        let groups = GROUPS.iter().filter(is_open).collect();
        Self { groups, talks_to_somebody: talk.shown.kind == ConversationKind::Chat }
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
    let is_there = |name: &&'static str| find(name).is_some_and(|tool| is_offered(tool, account, talk));
    group.tools.iter().copied().filter(is_there).collect()
}

/// The tools that this result has opened.
pub fn opened_by(output: &str) -> Vec<String> {
    let words = output.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
    let is_tool = |word: &&str| GROUPS.iter().any(|group| group.tools.contains(word));
    words.filter(is_tool).map(str::to_owned).collect()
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
        let mut names = vec![];
        for wanted in &input.groups {
            // A tool instead of its group is just as clear.
            let is_wanted = |group: &&Group| group.name == wanted || group.tools.contains(&wanted.as_str());
            let group = GROUPS.iter().find(is_wanted);
            let there = group.map(|group| in_group(group, &work.account, &work.talk)).unwrap_or_default();
            if there.is_empty() {
                let names = closed(&work.account, &work.talk).iter().map(|group| group.name).collect::<Vec<_>>();
                return Err(Failure(format!("There is no group “{wanted}”. These exist: {}", names.join(", "))));
            }
            names.extend(there);
        }
        let mut text = format!("These are ready to use now: {}", names.join(", "));
        if names.contains(&<computer::RunCommand as Job>::NAME) {
            // How commands are written depends on the computer.
            let place = match work.account.place_for(&work.talk).await {
                Ok(place) => computer::described(place),
                Err(why) => why.to_string(),
            };
            text = format!("{text}\n\n{place}");
        }
        Ok(text.into())
    }
}
