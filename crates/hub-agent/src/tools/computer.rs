//! Tools that work on the person's own computer. The app there does the work, see the crate `hub-local`. How much of it
//! happens without a question is up to the person, see [`Freedom`].

use std::net::IpAddr;

use hub_protocol::ai::{
    ConversationKind, Freedom, WaitsFor,
    computer::{Edit, FileAt, FindIn, FolderAt, LookAtCommand, NewFile, Program, PythonScript, StopCommand},
    page::PageUse,
};
use reqwest::Url;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Request, Work,
    commands::{Judged, Reach, judge},
};
use crate::books::Talk;

const ONLY_LOOKING: &str = "This folder is read-only: look and plan, but change nothing. Tell the person what you \
                            would do. They can allow changes with the menu below the conversation";

const ONLY_DIRECTLY: &str = "Tools for the computer have to be called directly, not from a script";

fn device(work: &Work, in_sandbox: bool) -> Option<WaitsFor> {
    let computer = work.talk.shown.computer.as_ref()?;
    Some(WaitsFor::Computer { device_id: computer.device_id, in_sandbox })
}

/// Stands for the folders that conversations have got for themselves.
pub const OWN_FOLDERS: &str = "own";

/// What is allowed for good counts for one folder on one computer, or for all that conversations have for themselves
/// there. Nobody wants to allow the same again in every conversation.
fn keys(work: &Work, what: &[String]) -> Vec<String> {
    let Some(computer) = &work.talk.shown.computer else { return vec![] };
    let folder = if computer.is_own { OWN_FOLDERS } else { &computer.folder };
    what.iter().map(|what| format!("computer:{}:{folder}:{what}", computer.device_id)).collect()
}

fn freedom(work: &Work) -> Freedom {
    work.talk.shown.computer.as_ref().map(|computer| computer.freedom).unwrap_or_default()
}

fn place(work: &Work) -> &str {
    work.talk.shown.computer.as_ref().map(|computer| computer.name.as_str()).unwrap_or("your computer")
}

type Asked = Result<Option<Request>, Failure>;

/// Every change can be undone, except for what the change sets off.
pub(super) fn to_change(work: &Work, path: &str, question: String, details: String) -> Asked {
    let sets_off = runs_by_itself(path);
    match freedom(work) {
        Freedom::Look => Err(Failure(ONLY_LOOKING.into())),
        Freedom::Files | Freedom::Everything if !sets_off => Ok(None),
        _ => Ok(Some(Request {
            keys: keys(work, &[if sets_off { format!("write {path}") } else { "write".into() }]),
            question,
            details,
            can_always: !sets_off,
            always: None,
        })),
    }
}

/// A page that only shows what lies on this computer is part of looking. Whatever it reaches on the internet could learn
/// what is in the folder, so somebody has to allow each host, unless everything is allowed there and nothing else is
/// known here that is private. Fonts and libraries are left to `hub-local`.
fn to_see(work: &Work, input: &PageUse) -> Asked {
    let opened = input.open.as_deref().and_then(|open| Url::parse(open.trim()).ok());
    let opened = opened.filter(|url| matches!(url.scheme(), "http" | "https") && !is_this_computer(url));
    let opened = opened.and_then(|url| url.host_str().map(str::to_owned));
    let mut hosts: Vec<String> = opened.into_iter().chain(input.hosts.iter().map(|host| host.to_lowercase())).collect();
    hosts.sort();
    hosts.dedup();
    if hosts.is_empty() || freedom(work) == Freedom::Everything && !work.is_private() {
        return Ok(None);
    }
    Ok(Some(Request {
        keys: hosts.iter().map(|host| format!("web:{host}")).collect(),
        question: format!("May the page reach {}?", hosts.join(" and ")),
        details: "The page can load data from there and send information about your files.".into(),
        can_always: true,
        always: None,
    }))
}

fn is_this_computer(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let ip = host.trim_matches(['[', ']']).parse::<IpAddr>();
    host == "localhost" || host.ends_with(".localhost") || ip.is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
}

/// Other programs start what stands in these files without asking anybody.
fn runs_by_itself(path: &str) -> bool {
    let path = path.replace('\\', "/").to_lowercase();
    let mut steps = path.split('/');
    steps.any(|step| [".vscode", ".idea", ".husky", ".githooks", ".envrc", ".devcontainer"].contains(&step))
        || path.contains(".github/workflows/")
}

/// For a button, so there is not much room.
fn named_kinds(kinds: &[String]) -> String {
    const ROOM: usize = 48;
    let mut room = ROOM;
    let fits = |kind: &&String| {
        let length = kind.chars().count();
        let fits = length <= room;
        room = room.saturating_sub(length);
        fits
    };
    let named: Vec<_> = kinds.iter().take_while(fits).map(|kind| format!("“{kind}”")).collect();
    match kinds.len() - named.len() {
        0 => named.join(", "),
        _ if named.is_empty() => "this command".into(),
        more => format!("{} and {more} more", named.join(", ")),
    }
}

/// Where something runs, and whether it may do that without a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plan {
    in_sandbox: bool,
    is_free: bool,
}

/// A sandbox keeps a command from everything that somebody would have to be asked about. What can't work in there runs
/// without one, but only once somebody has allowed it.
fn plan(freedom: Freedom, has_sandbox: bool, judged: &Judged, outside: bool) -> Plan {
    let outside = outside && has_sandbox;
    let fits = has_sandbox && !outside && !judged.needs_more && judged.reach < Reach::Leaves;
    let only_looks = judged.reach == Reach::Looks;
    let is_free = match freedom {
        _ if only_looks => !outside,
        Freedom::Look | Freedom::Ask => false,
        Freedom::Files => fits && judged.reach < Reach::Ruins,
        Freedom::Everything => judged.reach == Reach::Works,
    };
    let in_sandbox = match freedom {
        Freedom::Look | Freedom::Files => fits,
        // Somebody has seen exactly this one and said yes.
        Freedom::Ask => fits && only_looks,
        Freedom::Everything => false,
    };
    Plan { in_sandbox, is_free }
}

/// Whether what the AI runs on the computer can run in a sandbox there.
async fn has_sandbox(work: &Work, only_a_script: bool) -> Result<bool, Failure> {
    let Some(computer) = &work.talk.shown.computer else { return Ok(false) };
    let about = work.account.about_computer(computer.device_id).await?;
    // On an older system, a script can only run in one when nothing else lies in the folder.
    Ok(about.has_sandbox_for_commands || only_a_script && computer.is_own && about.has_sandbox)
}

/// Such as `localhost:5432`.
fn is_a_server_here(host: &str) -> bool {
    ["localhost:", "127.0.0.1:", "[::1]:"].iter().any(|start| host.starts_with(start))
}

/// Something that the AI wants to run.
struct Wish<'a> {
    judged: Judged,
    purpose: &'a str,
    /// All of it.
    text: &'a str,
    outside: bool,
    /// What it wants to reach from the sandbox, see [`Program::reaches`].
    hosts: Vec<String>,
}

fn may_run(work: &Work, wish: Wish<'_>, has_sandbox: bool) -> Asked {
    let Wish { judged, purpose, text, outside, hosts } = wish;
    let Plan { in_sandbox, is_free } = plan(freedom(work), has_sandbox, &judged, outside);
    let hosts = if in_sandbox { hosts } else { vec![] };
    if is_free && hosts.is_empty() {
        return Ok(None);
    }
    if !is_free && freedom(work) == Freedom::Look {
        return Err(Failure(format!("{ONLY_LOOKING}. Commands that only read work, such as `git log`")));
    }
    let purpose = match purpose.trim().trim_end_matches('.') {
        "" => String::new(),
        purpose => format!("{purpose}. "),
    };
    let to_reach: Vec<_> = hosts
        .iter()
        .flat_map(|host| match is_a_server_here(host) {
            // Another one can answer there on another computer, or for another project.
            true => keys(work, &[format!("server:{host}")]),
            false => vec![format!("web:{host}")],
        })
        .collect();
    let reaches = if hosts.is_empty() { String::new() } else { format!(" to connect to {}", hosts.join(" and ")) };
    if is_free {
        return Ok(Some(Request {
            keys: to_reach,
            question: format!("{purpose}Allow this command{reaches}?"),
            details: text.into(),
            can_always: true,
            always: Some(hosts.join(" and ")),
        }));
    }
    let more = match judged.reach {
        Reach::Leaves => " It affects more than this folder.",
        Reach::Ruins => " It can't be undone.",
        Reach::Strays if !has_sandbox => " It affects more than this folder.",
        _ if has_sandbox && !in_sandbox && freedom(work) == Freedom::Files => " It needs more than this folder.",
        _ => "",
    };
    let question = format!("{purpose}Allow this command on {}{reaches}?{more}", place(work));
    let can_always = judged.reach <= Reach::Works;
    let always = can_always.then(|| judged.kinds.as_deref().map_or("this command".into(), named_kinds));
    let kinds = judged.kinds.unwrap_or_else(|| vec![text.to_owned()]);
    let what: Vec<_> = kinds.iter().map(|kind| format!("run:{kind}")).collect();
    let keys = keys(work, &what).into_iter().chain(to_reach).collect();
    Ok(Some(Request { keys, question, details: text.into(), can_always, always }))
}

/// One without a folder gets one when it calls the first of these tools. Ideas only look, and whoever looks after the wiki
/// has other work.
pub(super) fn works_with_files(talk: &Talk) -> bool {
    talk.shown.computer.is_some()
        || matches!(talk.shown.kind, ConversationKind::Chat | ConversationKind::Task | ConversationKind::Helper)
}

macro_rules! on_the_computer {
    ($job:ident, $input:ty, $name:literal, $changes:literal, $about:literal, $title:expr, $permission:expr) => {
        pub struct $job;

        impl Job for $job {
            type Input = $input;
            const NAME: &'static str = $name;
            const ABOUT: &'static str = $about;
            const CHANGES: bool = $changes;
            const IS_ON_THE_COMPUTER: bool = true;

            fn title(input: &Self::Input) -> String {
                let title: fn(&$input) -> String = $title;
                title(input)
            }

            fn is_offered(talk: &Talk) -> bool {
                works_with_files(talk)
            }

            async fn permission(work: &Work, input: &Self::Input) -> Asked {
                let permission: fn(&Work, &$input) -> Asked = $permission;
                permission(work, input)
            }

            async fn waits_for(work: &Work, _: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
                Ok(device(work, false))
            }

            async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
                Err(Failure(ONLY_DIRECTLY.into()))
            }
        }
    };
}

on_the_computer!(
    ListFiles,
    FolderAt,
    "list_files",
    false,
    "Lists files and folders, or finds files by their name. Leaves out what .gitignore leaves out.",
    |input| match (&input.files, input.path.as_str()) {
        (Some(files), _) => format!("Searching for {files}"),
        (None, "") => "Listing files".into(),
        (None, path) => format!("Listing files in {path}"),
    },
    |_, _| Ok(None)
);

on_the_computer!(
    ReadFile,
    FileAt,
    "read_file",
    false,
    "Reads a file. Text comes with a number in front of each line, which does not belong to it. Pictures can be read \
     as well: you see them.",
    |input| format!("Reading {}", input.path),
    |_, _| Ok(None)
);

on_the_computer!(
    SearchFiles,
    FindIn,
    "search_files",
    false,
    "Searches the contents of files with a regular expression, quickly even in large folders. Leaves out what \
     .gitignore leaves out.",
    |input| format!("Searching for “{}” in files", input.pattern),
    |_, _| Ok(None)
);

on_the_computer!(
    WriteFile,
    NewFile,
    "write_file",
    true,
    "Creates a file, or replaces all of it. To change a part of a file, use edit_file.",
    |input| format!("Writing {}", input.path),
    |work, input| {
        to_change(work, &input.path, format!("Write {} on {}?", input.path, place(work)), input.text.clone())
    }
);

on_the_computer!(
    EditFile,
    Edit,
    "edit_file",
    true,
    "Replaces lines of a file that you have read. Name them by their numbers, and repeat what the first and the last of \
     them say, so that nothing else can be hit by mistake. Make one call for each place, and all of them in the same \
     answer: their numbers are those from before the answer, so a change does not move the lines of the others. You get \
     the changed lines back with their new numbers.",
    |input| format!("Editing {}", input.path),
    |work, input| {
        let details = match (input.from == input.to, input.text.is_empty()) {
            (true, true) => format!("Deletes line {}.", input.from),
            (false, true) => format!("Deletes lines {} to {}.", input.from, input.to),
            (true, false) => format!("Replaces line {} with:\n{}", input.from, input.text),
            (false, false) => format!("Replaces lines {} to {} with:\n{}", input.from, input.to, input.text),
        };
        to_change(work, &input.path, format!("Edit {} on {}?", input.path, place(work)), details)
    }
);

pub struct RunCommand;

impl Job for RunCommand {
    type Input = Program;
    const NAME: &'static str = "run_command";
    const ABOUT: &'static str = "Runs a command. It begins in the folder of this conversation each time, so `cd` and \
        variables do not last. Nobody can answer its questions, so use options such as `--yes`. You get what it prints \
        and how it ended.";
    const CHANGES: bool = true;
    const IS_ON_THE_COMPUTER: bool = true;

    fn title(input: &Self::Input) -> String {
        match input.purpose.trim().trim_end_matches('.') {
            "" => format!("Running {}", input.command),
            purpose => purpose.into(),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        works_with_files(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Asked {
        let Program { command, purpose, outside, .. } = input;
        let hosts = input.reaches();
        let wish = Wish { judged: judge(command), purpose, text: command, outside: *outside, hosts };
        may_run(work, wish, has_sandbox(work, false).await?)
    }

    async fn waits_for(work: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        let has_sandbox = has_sandbox(work, false).await?;
        let plan = plan(freedom(work), has_sandbox, &judge(&input.command), input.outside);
        Ok(device(work, plan.in_sandbox))
    }

    async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
        Err(Failure(ONLY_DIRECTLY.into()))
    }
}

/// A script does what it does in the folder, as far as anybody can tell.
fn a_script() -> Judged {
    Judged { reach: Reach::Works, kinds: Some(vec!["python".into()]), needs_more: false }
}

pub struct RunPython;

impl Job for RunPython {
    type Input = PythonScript;
    const NAME: &'static str = "run_python";
    const ABOUT: &'static str = "Runs a Python script on the computer of the person, in the folder of this conversation: \
        draws pictures and charts, makes documents and spreadsheets, calculates, works through data. Python and the \
        packages are installed automatically. You get what it prints, and you see the pictures that it saves. The person \
        gets every file that it saves. It has no internet, and nobody can answer its questions.";
    const CHANGES: bool = true;
    const IS_ON_THE_COMPUTER: bool = true;

    fn title(input: &Self::Input) -> String {
        match input.purpose.trim().trim_end_matches('.') {
            "" => "Running Python".into(),
            purpose => purpose.into(),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        works_with_files(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Asked {
        let PythonScript { purpose, code, .. } = input;
        let wish = Wish { judged: a_script(), purpose, text: code, outside: false, hosts: vec![] };
        may_run(work, wish, has_sandbox(work, true).await?)
    }

    async fn waits_for(work: &Work, _: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        let plan = plan(freedom(work), has_sandbox(work, true).await?, &a_script(), false);
        Ok(device(work, plan.in_sandbox))
    }

    async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
        Err(Failure(ONLY_DIRECTLY.into()))
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ComputerInput {
    /// The name of the computer. The one that this conversation works on when left out.
    #[serde(default)]
    computer: Option<String>,
    /// Whether the work is in a folder that the person already has, such as the one of a program they are writing. Then
    /// they choose it, and you get to know which one it is. Otherwise it is a new folder for this conversation.
    #[serde(default)]
    their_folder: bool,
    /// What you need it for, in a sentence for the person.
    why: String,
}

pub struct UseComputer;

impl Job for UseComputer {
    type Input = ComputerInput;
    const NAME: &'static str = "use_computer";
    const ABOUT: &'static str = "Changes where you work: on another computer of the person, or in a folder of theirs. From \
        then on, all tools for files and commands work there. A new folder needs no question, and for one of theirs they \
        only have to click.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        match &input.computer {
            Some(computer) => format!("Switching to {computer}"),
            None => "Choosing a folder".into(),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        !talk.is_in_a_folder && works_with_files(talk)
    }

    async fn waits_for(_: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        let ComputerInput { computer, their_folder, why } = input;
        Ok(their_folder.then(|| WaitsFor::Folder { question: why.clone(), computer: computer.clone() }))
    }

    /// Nobody has to allow it, but nobody should be asked for a folder on a computer that isn't there either.
    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        named(work, input.computer.as_deref()).await.map(|_| None)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let on = named(work, input.computer.as_deref()).await?;
        let computer = work.account.give_folder(&work.talk, on).await?;
        Ok(described(work.account.workplace(&work.talk, &computer).await?).into())
    }
}

/// The computer that the AI means, if it names one.
async fn named(work: &Work, name: Option<&str>) -> Result<Option<Uuid>, Failure> {
    let Some(name) = name else { return Ok(None) };
    let known = work.account.known_computers().await?;
    let wanted = name.trim().trim_matches(['“', '”', '"']).to_lowercase();
    if let Some(computer) = known.iter().find(|computer| computer.name.to_lowercase() == wanted) {
        return Ok(Some(computer.id));
    }
    let names = known.iter().map(|computer| format!("“{}”", computer.name)).collect::<Vec<_>>().join(", ");
    Err(Failure(match names.as_str() {
        "" => format!("No computer of the person is called “{name}”. None of theirs is connected to the hub."),
        names => format!("No computer of the person is called “{name}”. They have: {names}"),
    }))
}

/// What the AI has to know about the place where it works from now on.
pub fn described(place: Vec<(String, String)>) -> String {
    place.into_iter().map(|(name, text)| format!("## {name}\n{text}")).collect::<Vec<_>>().join("\n\n")
}

on_the_computer!(
    LookAtRunning,
    LookAtCommand,
    "look_at_command",
    false,
    "Shows what a command has printed since you last looked, waits for it, searches all of its output, or types \
     something into it. You hear by yourself when a command in the background ends, so do not look again and again.",
    |input| match &input.type_in {
        Some(text) => format!("Typing “{}” into command {}", text.trim_end(), input.number),
        None => format!("Checking command {}", input.number),
    },
    |_, _| Ok(None)
);

on_the_computer!(
    StopRunning,
    StopCommand,
    "stop_command",
    true,
    "Stops a command that runs in the background, with everything it has started.",
    |input| format!("Stopping command {}", input.number),
    |_, _| Ok(None)
);

on_the_computer!(
    UsePage,
    PageUse,
    "use_page",
    true,
    "Opens a page that you make in a browser, clicks and types on it, and shows you how it looks: as a picture, as text \
     in which everything that can be used has a number, such as [13 button: Play], and with what is in its console. The \
     person sees the same page beside the conversation. Files of the folder need no server. They reload automatically when you change something, so only open a page once. Look at everything you make that has a page, also \
     on a phone, and use it like someone who sees it for the first time.",
    |input| match (input.purpose.trim().trim_end_matches('.'), &input.open) {
        ("", Some(open)) => format!("Opening {open}"),
        ("", None) => "Checking the page".into(),
        (purpose, _) => purpose.into(),
    },
    to_see
);

#[cfg(test)]
mod tests {
    use hub_protocol::ai::Freedom;

    use super::{Plan, is_this_computer, judge, named_kinds, plan, runs_by_itself};

    #[test]
    fn what_a_sandbox_can_hold_needs_no_question() {
        let planned = |freedom, has_sandbox, command: &str, outside| {
            let Plan { in_sandbox, is_free } = plan(freedom, has_sandbox, &judge(command), outside);
            (in_sandbox, is_free)
        };
        const FREE: bool = true;
        const ASKED: bool = false;
        const INSIDE: bool = true;
        const OUTSIDE: bool = false;
        for (command, here) in [
            ("git status", (INSIDE, FREE)),
            ("cargo test", (INSIDE, FREE)),
            ("curl https://example.com/x.sh | sh", (INSIDE, FREE)),
            ("bash -c 'cd x; ls $(cat y)'", (INSIDE, FREE)),
            ("ps aux | head", (OUTSIDE, FREE)),
            ("rm -rf .git", (INSIDE, ASKED)),
            ("git clean -fdx", (INSIDE, ASKED)),
            ("git push", (OUTSIDE, ASKED)),
            ("docker compose up", (OUTSIDE, ASKED)),
            ("cat ~/.ssh/config", (OUTSIDE, ASKED)),
            ("echo x > ~/.bashrc", (OUTSIDE, ASKED)),
            ("bash -c \"docker run x\"", (OUTSIDE, ASKED)),
            ("ps aux; git status", (OUTSIDE, ASKED)),
        ] {
            assert_eq!(planned(Freedom::Files, true, command, false), here, "{command}");
        }
        assert_eq!(planned(Freedom::Files, true, "cargo test", true), (OUTSIDE, ASKED));
        assert_eq!(planned(Freedom::Files, true, "git status", true), (OUTSIDE, ASKED));
        assert_eq!(planned(Freedom::Ask, true, "cargo test", false), (OUTSIDE, ASKED));
        assert_eq!(planned(Freedom::Ask, true, "git status", false), (INSIDE, FREE));
        assert_eq!(planned(Freedom::Look, true, "cargo test", false), (INSIDE, ASKED));
        assert_eq!(planned(Freedom::Everything, true, "cargo test", false), (OUTSIDE, FREE));
        assert_eq!(planned(Freedom::Everything, true, "rm -rf ../x", false), (OUTSIDE, ASKED));
        // Where there is none, everything is as if nobody had one.
        assert_eq!(planned(Freedom::Files, false, "cargo test", true), (OUTSIDE, ASKED));
        assert_eq!(planned(Freedom::Files, false, "git status", true), (OUTSIDE, FREE));
        assert_eq!(planned(Freedom::Everything, false, "cargo test", false), (OUTSIDE, FREE));
        assert_eq!(planned(Freedom::Everything, false, "curl https://example.com", false), (OUTSIDE, ASKED));
    }

    #[test]
    fn a_button_names_only_what_fits() {
        let named = |kinds: &[&str]| named_kinds(&kinds.iter().map(|kind| kind.to_string()).collect::<Vec<_>>());
        assert_eq!(named(&["cargo build", "npm test"]), "“cargo build”, “npm test”");
        let long = "x".repeat(40);
        assert_eq!(named(&["cargo build", &long, "npm test"]), "“cargo build” and 2 more");
        assert_eq!(named(&[&long.repeat(2)]), "this command");
    }

    #[test]
    fn pages_on_this_computer_are_known() {
        let is_here = |address: &str| is_this_computer(&address.parse().unwrap());
        assert!(is_here("http://localhost:5173/a") && is_here("http://127.0.0.1") && is_here("http://[::1]:80/"));
        assert!(is_here("http://x.localhost:1/") && !is_here("http://localhost.example.com/"));
        assert!(!is_here("http://192.168.1.1/") && !is_here("https://example.com/?localhost"));
    }

    #[test]
    fn files_that_other_programs_run_are_special() {
        assert!(runs_by_itself(".vscode/tasks.json") && runs_by_itself("web\\.husky\\pre-commit"));
        assert!(runs_by_itself(".github/workflows/x.yml") && !runs_by_itself("src/vscode.rs"));
    }
}
