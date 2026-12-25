//! Tools that most conversations do without.
//!
//! The model reads what every tool is for and takes before each conversation. That costs money and time, and the more there
//! are, the harder it is to choose. So only the ones that are needed all the time are there from the start. The others
//! are in groups, and one line about each group is enough to know when to open it.
//!
//! What a task does each time is known before it begins, and nobody watches. So it starts with even fewer, together with
//! those for the kinds of things that it is about.

use hub_ai::ToolDefinition;
use hub_protocol::ai::ConversationKind;
use serde_json::json;

use super::{
    Failure, Job, Output, Tool, Work, browser, computer, find, hub, is_offered, library, map, memory, offered, page,
    piece, plugin, project, schedule, screen, skill, whereabouts,
};
use crate::{account::Account, books::Talk};

struct Group {
    name: &'static str,
    /// When to open it.
    about: &'static str,
    tools: &'static [&'static str],
    /// A task about these kinds of things has it open each time from the start.
    kinds: &'static [&'static str],
    /// Everywhere else it is open anyway.
    only_in_runs: bool,
}

impl Group {
    fn is_open(&self, talk: &Talk) -> bool {
        match talk.is_run() {
            true => self.kinds.iter().any(|kind| talk.about.iter().any(|one| one == kind)),
            // Setting up a task means changing it.
            false => {
                self.only_in_runs
                    || self.name == TASKS && talk.shown.task.is_some()
                    || self.name == COMPUTER && talk.is_in_a_folder
            }
        }
    }
}

const TASKS: &str = "tasks";
const COMPUTER: &str = "computer";

const GROUPS: &[Group] = &[
    Group {
        name: COMPUTER,
        about: "work on a computer of the person like a programmer: run commands and any installed program, write programs, \
            games and websites, read and change files one by one, look at a page that you make. Also in a folder that the \
            person already has, and on any of their computers",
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
        ],
        kinds: &[],
        only_in_runs: false,
    },
    Group {
        name: "app",
        about: "what people do in the app themselves, for them: posts, comments and reactions, albums, calendars and who \
            sees them, documents, calls, settings, people and accounts. Never add a child or anyone else with SQL, \
            because then nobody can manage them in the app",
        tools: &[<hub::UseHub as Job>::NAME],
        kinds: &[],
        only_in_runs: false,
    },
    Group {
        name: "files",
        about: "photos, videos and files: browse albums and folders, organize, share, rename and move them. search \
            finds them already",
        tools: &[
            <library::BrowseFiles as Job>::NAME,
            <library::ChangeFiles as Job>::NAME,
            <library::ArrangePhotos as Job>::NAME,
        ],
        kinds: &["photo", "video", "file", "album"],
        only_in_runs: false,
    },
    Group {
        name: "mail",
        about: "their email: browse the inbox, read, organize, label, snooze, reply, write and send it, answer \
                invitations, save attachments",
        tools: super::OF_THE_MAIL,
        kinds: &["mail"],
        only_in_runs: false,
    },
    Group {
        name: "mail_settings",
        about: "how their mail is set up: rules for incoming mail, blocked senders, newsletters and how to unsubscribe \
                from them, automatic replies",
        tools: super::OF_THE_MAILBOX,
        kinds: &[],
        only_in_runs: false,
    },
    Group {
        name: TASKS,
        about: "what you already do later or regularly for them: look at it, change, pause or end it",
        tools: &[<schedule::ListSchedules as Job>::NAME, <schedule::ChangeSchedule as Job>::NAME],
        kinds: &[],
        only_in_runs: false,
    },
    Group {
        name: "plans",
        about: "do something later, regularly or when something happens, besides this task",
        tools: &[<schedule::CreateSchedule as Job>::NAME],
        kinds: &[],
        only_in_runs: true,
    },
    Group {
        name: "map",
        about: "find places and businesses, link to directions, and see where people are at the moment",
        tools: &[<map::FindPlaces as Job>::NAME, <whereabouts::WhereAreThey as Job>::NAME],
        kinds: &["event", "place"],
        only_in_runs: true,
    },
    Group {
        name: "pieces",
        about: "show something to look at or to press in this conversation, such as a chart, a list or choices",
        tools: &[<piece::Show as Job>::NAME],
        kinds: &[],
        only_in_runs: true,
    },
    Group {
        name: "skills",
        about: "write down how you do something that will come up again",
        tools: &[<skill::SaveSkill as Job>::NAME],
        kinds: &[],
        only_in_runs: true,
    },
    Group {
        name: "screens",
        about: "build and change screens in the app: lists to tick off, trackers, plans, boards, overviews",
        tools: &[
            <screen::OpenScreen as Job>::NAME,
            <screen::SaveScreen as Job>::NAME,
            <screen::RemoveScreen as Job>::NAME,
        ],
        kinds: &[],
        only_in_runs: false,
    },
    Group {
        name: "browser",
        about: "a real browser, for web pages that web_fetch cannot read and for everything that takes clicks or \
                typing",
        tools: &[
            <browser::BrowserOpen as Job>::NAME,
            <browser::BrowserUse as Job>::NAME,
            <browser::BrowserLook as Job>::NAME,
        ],
        kinds: &[],
        only_in_runs: false,
    },
    Group {
        name: "projects",
        about: "projects, which are things people work on for longer: begin one, write down what holds for it, add files, \
            events, people or conversations to it, look into one",
        tools: &[<project::LookAtProjects as Job>::NAME, <project::SaveProject as Job>::NAME],
        kinds: &[],
        only_in_runs: false,
    },
    Group {
        name: "plugins",
        about: "connect the hub with a smart home, a device or a service, and manage what is connected",
        tools: &[<plugin::LookAtPlugins as Job>::NAME, <plugin::SavePlugin as Job>::NAME],
        kinds: &[],
        only_in_runs: false,
    },
    Group {
        name: "wiki",
        about: "write or correct a page of the wiki yourself, remove something from memory, delete a skill",
        tools: &[<page::WritePage as Job>::NAME, <memory::Forget as Job>::NAME, <skill::RemoveSkill as Job>::NAME],
        kinds: &[],
        only_in_runs: false,
    },
];

pub const OPEN_TOOLS: &str = <OpenTools as Job>::NAME;

/// The tools of this conversation, and which of them are only there on request.
pub fn definitions(account: &Account, talk: &Talk) -> Vec<ToolDefinition> {
    // Whoever looks after the wiki has few tools and needs all of them.
    let is_tidying = talk.shown.kind == ConversationKind::Tidying;
    let is_there = |group: &&Group| !is_tidying && !group.is_open(talk) && !in_group(group, account, talk).is_empty();
    let groups: Vec<_> = GROUPS.iter().filter(is_there).collect();
    let define = |tool: &'static dyn Tool| {
        let mut definition = tool.definition();
        if tool.name() == OPEN_TOOLS {
            for group in &groups {
                let names = in_group(group, account, talk).join(", ");
                definition.description.push_str(&format!("\n- {}: {} ({names})", group.name, group.about));
            }
            let names: Vec<_> = groups.iter().map(|group| group.name).collect();
            definition.input["properties"]["groups"]["items"] = json!({ "type": "string", "enum": names });
        }
        definition.on_request = groups.iter().any(|group| group.tools.contains(&tool.name()));
        definition
    };
    offered(account, talk).filter(|tool| tool.name() != OPEN_TOOLS || !groups.is_empty()).map(define).collect()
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
    const ABOUT: &'static str = "You have more tools than you see here. Open the groups that a task needs, all at once, and \
        use them right after. They stay for this conversation. Never tell someone that you cannot do something before you \
        have looked here:";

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
                return Err(Failure(format!("There is no group “{wanted}”")));
            }
            names.extend(there);
        }
        let mut text = format!("These are ready to use now: {}", names.join(", "));
        if names.contains(&<computer::RunCommand as Job>::NAME) {
            // How commands are written depends on the computer.
            let computer = work.account.give_folder(&work.talk, None).await?;
            text = format!("{text}\n\n{}", computer::described(work, &computer).await?);
        }
        Ok(text.into())
    }
}
