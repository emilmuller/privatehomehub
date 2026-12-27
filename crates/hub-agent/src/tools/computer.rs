//! Tools that work on the person's own computer. The app there does the work, see the crate `hub-local`. How much of it
//! happens without a question is up to the person, see [`Freedom`]. Some of them also work [on the hub](super::ON_THE_HUB).

use std::net::IpAddr;

use hub_protocol::ai::{
    Computer, Conversation, ConversationKind, Freedom, WaitsFor,
    computer::{Edit, FileAt, FindIn, FolderAt, LookAtCommand, NewFile, Program, PythonScript, StopCommand},
    computers::THE_HUB,
    page::PageUse,
};
use reqwest::Url;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    Failure, Job, Output, Request, Work,
    commands::{Judged, Reach, judge},
    other_folder::{self, OtherFolder, other_folder},
};
use crate::{books::Talk, secrecy::Secrecy, workspace};

const ONLY_LOOKING: &str = "This folder is read-only: look and plan, but change nothing. Tell the person what you \
                            would do. They can allow changes with the menu below the conversation";

const ONLY_DIRECTLY: &str = "Tools for the computer have to be called directly, not from a script";

/// What a tool for a computer has to do, and on which one.
#[derive(Deserialize, JsonSchema)]
pub struct There<T> {
    // What it is for stands with the list of computers, and not once more with each tool.
    #[serde(default)]
    computer: Option<String>,
    #[serde(flatten)]
    pub what: T,
}

/// Only people with several computers have to say which one is meant.
pub(super) fn without_choice(schema: &mut Value) {
    if let Some(Value::Object(fields)) = schema.get_mut("properties") {
        fields.remove(COMPUTER);
    }
}

const COMPUTER: &str = "computer";

impl<T> There<T> {
    /// The place where it happens. The hub gives the conversation one before it calls these tools.
    pub fn place<'a>(&self, work: &'a Work) -> Result<&'a Computer, Failure> {
        let missing = || Failure(ONLY_DIRECTLY.into());
        place_called(&work.talk.shown, self.computer.as_deref()).ok_or_else(missing)
    }

    /// The same for what the hub itself doesn't do.
    fn computer<'a>(&self, work: &'a Work) -> Result<&'a Computer, Failure> {
        let place = self.place(work)?;
        if place.device_id == THE_HUB { Err(Failure(NOT_ON_THE_HUB.into())) } else { Ok(place) }
    }
}

const NOT_ON_THE_HUB: &str = "The hub itself doesn't do this. Name one of the person's own computers in `computer` if there \
    is one, or do it with run_python";

const ONLY_THIS_FOLDER: &str = "On the hub you only reach the folder of this conversation. Bring files of the home there with \
    bring_files, or open them with open";

/// The place with this name, or the main one.
pub(super) fn place_called<'a>(talk: &'a Conversation, name: Option<&str>) -> Option<&'a Computer> {
    match name.map(plain).filter(|name| !name.is_empty()) {
        Some(name) => talk.places().find(|place| plain(&place.name) == name),
        None => talk.computer.as_ref(),
    }
}

/// Models put names into quotes, and write them in their own way.
fn plain(name: &str) -> String {
    name.trim().trim_matches(['“', '”', '"']).to_lowercase()
}

/// The computer that a call is for, if it names one.
fn named_in(input: &Value) -> Option<&str> {
    input.get(COMPUTER)?.as_str()
}

/// Where a call happens. None if the conversation has no place there yet.
pub fn place_of<'a>(talk: &'a Conversation, input: &Value) -> Option<&'a Computer> {
    place_called(talk, named_in(input))
}

/// The computer that a call needs a place on. None for whichever suits best.
pub async fn wanted(work: &Work, input: &Value) -> Result<Option<Uuid>, Failure> {
    named(work, named_in(input)).await
}

fn device(place: &Computer, in_sandbox: bool) -> Option<WaitsFor> {
    Some(WaitsFor::Computer { device_id: place.device_id, in_sandbox })
}

/// Stands for the folders that conversations have got for themselves.
pub const OWN_FOLDERS: &str = "own";

/// What is allowed for good counts for one folder on one computer, or for all that conversations have for themselves
/// there. Nobody wants to allow the same again in every conversation.
pub(super) fn key(place: &Computer, what: &str) -> String {
    let folder = if place.is_own { OWN_FOLDERS } else { &place.folder };
    format!("computer:{}:{folder}:{what}", place.device_id)
}

type Asked = Result<Option<Request>, Failure>;

/// Every change can be undone, except for what the change sets off.
pub(super) fn to_change(place: &Computer, path: &str, question: String, details: String) -> Asked {
    let sets_off = runs_by_itself(path);
    match place.freedom {
        Freedom::Look => Err(Failure(ONLY_LOOKING.into())),
        Freedom::Files | Freedom::Everything if !sets_off => Ok(None),
        _ => Ok(Some(Request {
            keys: vec![key(place, &if sets_off { format!("write {path}") } else { "write".into() })],
            question,
            details,
            can_always: !sets_off,
            ..Request::default()
        })),
    }
}

/// A page that only shows what lies on this computer is part of looking. Whatever it reaches on the internet could learn
/// what is in the folder, so somebody has to allow each host, unless everything is allowed there and nothing else is
/// known here that is private. Fonts and libraries are left to `hub-local`.
fn to_see(work: &Work, place: &Computer, input: &PageUse) -> Asked {
    let opened = input.open.as_deref().and_then(|open| Url::parse(open.trim()).ok());
    let opened = opened.filter(|url| matches!(url.scheme(), "http" | "https") && !is_this_computer(url));
    let opened = opened.and_then(|url| url.host_str().map(str::to_owned));
    let mut hosts: Vec<String> = opened.into_iter().chain(input.hosts.iter().map(|host| host.to_lowercase())).collect();
    hosts.sort();
    hosts.dedup();
    if hosts.is_empty() || place.freedom == Freedom::Everything && !work.is_private() {
        return Ok(None);
    }
    Ok(Some(Request {
        keys: hosts.iter().map(|host| format!("web:{host}")).collect(),
        question: format!("May the page reach {}?", hosts.join(" and ")),
        details: "The page can load data from there and send information about your files.".into(),
        can_always: true,
        ..Request::default()
    }))
}

fn is_this_computer(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let ip = host.trim_matches(['[', ']']).parse::<IpAddr>();
    host == "localhost" || host.ends_with(".localhost") || ip.is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
}

/// Other programs start what stands in these files without asking anybody.
pub fn runs_by_itself(path: &str) -> bool {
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

/// What there is to keep a command from everything that it has nothing to do with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sandbox {
    /// That system has none, so the person decides about each command.
    None,
    There,
    /// The computer belongs to someone else, who has not allowed anything outside of the sandbox.
    Only,
    /// The same, but that system has none. So nothing runs there.
    Missing,
}

const ONLY_IN_SANDBOX: &str = "This computer belongs to someone else, so commands only run in the sandbox there. Find a way \
                               that works inside, or do this part on a computer of the person";

const ONLY_ITS_FOLDER: &str = "This computer belongs to someone else, so you only get to your own folder there. Files that \
                               you need from another place come with bring_files";

const NO_SANDBOX: &str = "This computer belongs to someone else and can't run commands in a sandbox, so it runs none for \
                          others. You can only read and write files there. Use a computer of the person for the rest";

/// A sandbox keeps a command from everything that somebody would have to be asked about. What can't work in there runs
/// without one, but only once somebody has allowed it.
fn plan(freedom: Freedom, sandbox: Sandbox, judged: &Judged, outside: bool) -> Plan {
    if matches!(sandbox, Sandbox::Only | Sandbox::Missing) {
        let is_free = match freedom {
            _ if judged.reach == Reach::Looks => true,
            Freedom::Look | Freedom::Ask => false,
            Freedom::Files | Freedom::Everything => judged.reach < Reach::Ruins,
        };
        return Plan { in_sandbox: true, is_free };
    }
    let has_sandbox = sandbox == Sandbox::There;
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

/// In which sandbox something can run there that the AI wants to run.
async fn sandbox(work: &Work, place: &Computer, only_a_script: bool) -> Result<Sandbox, Failure> {
    let about = work.account.about_computer(place.device_id).await?;
    // On an older system, a script can only run in one when nothing else lies in the folder.
    let is_there = about.has_sandbox_for_commands || only_a_script && place.is_own && about.has_sandbox;
    Ok(match (about.is_lent, is_there) {
        (false, false) => Sandbox::None,
        (false, true) => Sandbox::There,
        (true, true) => Sandbox::Only,
        (true, false) => Sandbox::Missing,
    })
}

/// Asks before something gets to a computer of somebody else, because its owner can open the files there: once whether to use
/// it at all, and in every conversation that knows something they may not know. `also` is what gets there besides that.
pub(super) async fn on_lent(work: &Work, place: &Computer, asked: Option<Request>, also: Secrecy) -> Asked {
    let Some(lent) = work.account.lender(place.device_id) else { return Ok(asked) };
    let (books, talk) = (&work.account.books, work.talk.shown.id);
    let [to_use, to_tell] = ["use", "tell"].map(|what| format!("{LENT}{}:{what}:{}", place.device_id, place.name));
    let is_new = !books.is_allowed(talk, &to_use, true).await?;
    let is_secret = !work.secrecy().and(also).is_known_to(Some(&[lent.person]), &work.account.groups);
    let tells = is_secret && !books.is_allowed(talk, &to_tell, false).await?;
    if !is_new && !tells {
        return Ok(asked);
    }
    let owner = work.account.name_of(lent.person).await?;
    let can_read = format!("{owner} shares this computer with you and can open the files that are saved there.");
    let why = match tells {
        true => format!("{can_read} This chat contains private information, and some of it may end up there."),
        false => can_read,
    };
    let keys = is_new.then_some(to_use).into_iter().chain(tells.then_some(to_tell));
    Ok(Some(match asked {
        Some(asked) => Request {
            keys: keys.chain(asked.keys).collect(),
            details: format!("{why}\n\n{}", asked.details),
            can_always: asked.can_always && !tells,
            ..asked
        },
        None => Request {
            keys: keys.collect(),
            question: format!("Work on “{}”, which belongs to {owner}?", place.name),
            details: why,
            can_always: !tells,
            always: Some(format!("work on “{}”", place.name)),
            ..Request::default()
        },
    }))
}

/// How the permissions begin that are about computers of others.
pub const LENT: &str = "lent-computer:";

/// Something that the AI wants to run.
struct Wish<'a> {
    judged: Judged,
    purpose: &'a str,
    /// All of it.
    text: &'a str,
    outside: bool,
    /// What it wants to reach from the sandbox, see [`Program::reaches`].
    hosts: Vec<String>,
    /// Where else it wants to change files from the sandbox, as far as nobody has allowed it yet.
    folders: Vec<OtherFolder>,
}

fn may_run(place: &Computer, wish: Wish<'_>, sandbox: Sandbox) -> Asked {
    let Wish { judged, purpose, text, outside, hosts, folders } = wish;
    if sandbox == Sandbox::Missing {
        return Err(Failure(NO_SANDBOX.into()));
    }
    if sandbox == Sandbox::Only && outside {
        return Err(Failure(ONLY_IN_SANDBOX.into()));
    }
    if sandbox == Sandbox::Only && !folders.is_empty() {
        return Err(Failure(ONLY_ITS_FOLDER.into()));
    }
    let Plan { in_sandbox, is_free } = plan(place.freedom, sandbox, &judged, outside);
    let has_sandbox = sandbox != Sandbox::None;
    let hosts = if in_sandbox { hosts } else { vec![] };
    if place.freedom == Freedom::Look && !folders.is_empty() {
        return Err(Failure(ONLY_LOOKING.into()));
    }
    if is_free && hosts.is_empty() && folders.is_empty() {
        return Ok(None);
    }
    if !is_free && place.freedom == Freedom::Look {
        return Err(Failure(format!("{ONLY_LOOKING}. Commands that only read work, such as `git log`")));
    }
    let purpose = match purpose.trim().trim_end_matches('.') {
        "" => String::new(),
        purpose => format!("{purpose}. "),
    };
    let to_reach = hosts.iter().map(|host| format!("web:{host}"));
    let to_reach: Vec<_> = to_reach.chain(folders.iter().map(|there| there.key(place))).collect();
    let (paths, names): (Vec<_>, Vec<_>) =
        folders.iter().map(|there| (there.folder.as_str(), format!("“{}”", there.name()))).unzip();
    let wants = [
        (!hosts.is_empty()).then(|| format!("connect to {}", hosts.join(" and "))),
        (!paths.is_empty()).then(|| format!("change files in {}", paths.join(" and "))),
    ];
    let wants = wants.into_iter().flatten().collect::<Vec<_>>().join(" and ");
    let reaches = if wants.is_empty() { wants } else { format!(" to {wants}") };
    if is_free {
        let changes = (!names.is_empty()).then(|| format!("changes in {}", names.join(" and ")));
        return Ok(Some(Request {
            keys: to_reach,
            question: format!("{purpose}Allow this command{reaches}?"),
            details: text.into(),
            can_always: folders.iter().all(|there| there.can_always()),
            always: Some(hosts.into_iter().chain(changes).collect::<Vec<_>>().join(" and ")),
            ..Request::default()
        }));
    }
    let more = match judged.reach {
        Reach::Leaves => " It affects more than this folder.",
        Reach::Ruins => " It can't be undone.",
        Reach::Strays if !has_sandbox => " It affects more than this folder.",
        _ if has_sandbox && !in_sandbox && place.freedom == Freedom::Files => " It needs more than this folder.",
        _ => "",
    };
    let question = format!("{purpose}Allow this command on {}{reaches}?{more}", place.name);
    let can_always = judged.reach <= Reach::Works;
    let always = can_always.then(|| judged.kinds.as_deref().map_or("this command".into(), named_kinds));
    let kinds = judged.kinds.unwrap_or_else(|| vec![text.to_owned()]);
    let keys = kinds.iter().map(|kind| key(place, &format!("run:{kind}"))).chain(to_reach).collect();
    Ok(Some(Request { keys, question, details: text.into(), can_always, always, ..Request::default() }))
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
            type Input = There<$input>;
            const NAME: &'static str = $name;
            const ABOUT: &'static str = $about;
            const CHANGES: bool = $changes;
            const IS_ON_THE_COMPUTER: bool = true;

            fn title(input: &Self::Input) -> String {
                let title: fn(&$input) -> String = $title;
                title(&input.what)
            }

            fn is_offered(talk: &Talk) -> bool {
                works_with_files(talk)
            }

            async fn permission(work: &Work, input: &Self::Input) -> Asked {
                let permission: fn(&Work, &Computer, &$input) -> Asked = $permission;
                let is_on_the_hub = super::ON_THE_HUB.contains(&$name);
                let place = if is_on_the_hub { input.place(work)? } else { input.computer(work)? };
                let Some(there) = other_folder(place, $name, &json!(input.what)) else {
                    let asked = permission(work, place, &input.what)?;
                    return if Self::CHANGES { on_lent(work, place, asked, Secrecy::Open).await } else { Ok(asked) };
                };
                if place.device_id == THE_HUB {
                    return Err(Failure(ONLY_THIS_FOLDER.into()));
                }
                if work.account.lender(place.device_id).is_some() {
                    return Err(Failure(ONLY_ITS_FOLDER.into()));
                }
                // What may happen without a question only counts for the folder of the conversation.
                let freedom = place.freedom.min(Freedom::Ask);
                let asks = permission(work, &Computer { freedom, ..place.clone() }, &input.what)?;
                let details = asks.map(|request| request.details).unwrap_or_default();
                other_folder::permission(work, place, there, $name, details).await
            }

            async fn waits_for(work: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
                Ok(device(input.place(work)?, false))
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
    |_, _, _| Ok(None)
);

on_the_computer!(
    ReadFile,
    FileAt,
    "read_file",
    false,
    "Reads a file. Text comes with a number in front of each line, which does not belong to it. Pictures can be read \
     as well: you see them.",
    |input| format!("Reading {}", input.path),
    |_, _, _| Ok(None)
);

on_the_computer!(
    SearchFiles,
    FindIn,
    "search_files",
    false,
    "Searches the contents of files with a regular expression, quickly even in large folders. Leaves out what \
     .gitignore leaves out.",
    |input| format!("Searching for “{}” in files", input.pattern),
    |_, _, _| Ok(None)
);

on_the_computer!(
    WriteFile,
    NewFile,
    "write_file",
    true,
    "Creates a file, or replaces all of it. To change a part of a file, use edit_file.",
    |input| format!("Writing {}", input.path),
    |_, place, input| {
        to_change(place, &input.path, format!("Write {} on {}?", input.path, place.name), input.text.clone())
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
    |_, place, input| {
        let details = match (input.from == input.to, input.text.is_empty()) {
            (true, true) => format!("Deletes line {}.", input.from),
            (false, true) => format!("Deletes lines {} to {}.", input.from, input.to),
            (true, false) => format!("Replaces line {} with:\n{}", input.from, input.text),
            (false, false) => format!("Replaces lines {} to {} with:\n{}", input.from, input.to, input.text),
        };
        to_change(place, &input.path, format!("Edit {} on {}?", input.path, place.name), details)
    }
);

pub struct RunCommand;

impl Job for RunCommand {
    type Input = There<Program>;
    const NAME: &'static str = "run_command";
    const ABOUT: &'static str = "Runs a command. It begins in the folder of this conversation each time, so `cd` and \
        variables do not last. Nobody can answer its questions, so use options such as `--yes`. You get what it prints \
        and how it ended.";
    const CHANGES: bool = true;
    const IS_ON_THE_COMPUTER: bool = true;

    fn title(input: &Self::Input) -> String {
        match input.what.purpose.trim().trim_end_matches('.') {
            "" => format!("Running {}", input.what.command),
            purpose => purpose.into(),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        works_with_files(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Asked {
        let (place, input) = (input.computer(work)?, &input.what);
        let Program { command, purpose, outside, folders, .. } = input;
        let (judged, hosts) = (judge(command), input.reaches());
        let sandbox = sandbox(work, place, false).await?;
        let folders = match plan(place.freedom, sandbox, &judged, *outside).in_sandbox {
            true => other_folder::not_allowed_yet(work, place, folders).await?,
            false => vec![],
        };
        let wish = Wish { judged, purpose, text: command, outside: *outside, hosts, folders };
        on_lent(work, place, may_run(place, wish, sandbox)?, Secrecy::Open).await
    }

    async fn waits_for(work: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        let (place, input) = (input.place(work)?, &input.what);
        let sandbox = sandbox(work, place, false).await?;
        let plan = plan(place.freedom, sandbox, &judge(&input.command), input.outside);
        Ok(device(place, plan.in_sandbox))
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
    type Input = There<PythonScript>;
    const NAME: &'static str = "run_python";
    const ABOUT: &'static str = "Runs a Python script in the folder of this conversation: finds out what is in a file \
        of any kind, draws pictures and charts, makes documents and spreadsheets, calculates, works through data. Python \
        and the packages are installed automatically. You get what it prints, and you see the pictures that it saves. The person \
        gets every file that it saves. It has no internet, and nobody can answer its questions.";
    const CHANGES: bool = true;
    const IS_ON_THE_COMPUTER: bool = true;

    fn title(input: &Self::Input) -> String {
        match input.what.purpose.trim().trim_end_matches('.') {
            "" => "Running Python".into(),
            purpose => purpose.into(),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        works_with_files(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Asked {
        let place = input.place(work)?;
        let PythonScript { purpose, code, .. } = &input.what;
        let wish = Wish { judged: a_script(), purpose, text: code, outside: false, hosts: vec![], folders: vec![] };
        let asked = may_run(place, wish, sandbox(work, place, true).await?)?;
        on_lent(work, place, asked, Secrecy::Open).await
    }

    async fn waits_for(work: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        let place = input.place(work)?;
        let plan = plan(place.freedom, sandbox(work, place, true).await?, &a_script(), false);
        Ok(device(place, plan.in_sandbox))
    }

    async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
        Err(Failure(ONLY_DIRECTLY.into()))
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ComputerInput {
    /// The name of the computer. The one where you work when left out.
    #[serde(default)]
    computer: Option<String>,
    /// True for a folder that the person already has, such as the one of a program they are writing. They choose it.
    /// Otherwise it is one of your own.
    #[serde(default)]
    their_folder: bool,
    /// What you need it for, in a sentence for the person.
    why: String,
}

pub struct UseComputer;

impl Job for UseComputer {
    type Input = ComputerInput;
    const NAME: &'static str = "use_computer";
    const ABOUT: &'static str = "Gets you a folder to work in: one of the person's, or one on another computer of theirs. You \
        have one on each computer, and a new one takes its place. One of your own needs no question, and for one of \
        theirs they only have to click.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        match &input.computer {
            Some(computer) if !input.their_folder => format!("Getting a folder on {computer}"),
            Some(computer) => format!("Choosing a folder on {computer}"),
            None => "Choosing a folder".into(),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        works_with_files(talk) && (!talk.is_in_a_folder || talk.has_choice)
    }

    async fn waits_for(_: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        let ComputerInput { computer, their_folder, why } = input;
        Ok(their_folder.then(|| WaitsFor::Folder { question: why.clone(), computer: computer.clone() }))
    }

    /// Nobody has to allow it, but nobody should be asked for a folder on a computer that isn't there either.
    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let on = named(work, input.computer.as_deref()).await?;
        let main = work.talk.shown.computer.as_ref().filter(|_| work.talk.is_in_a_folder);
        match main.filter(|main| on.is_none_or(|on| on == main.device_id)) {
            Some(main) => Err(Failure(format!(
                "This project is in {} on “{}”, and only the person can change that, in the project. You can get a folder on \
                 another computer.",
                main.folder, main.name
            ))),
            None => Ok(None),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let on = named(work, input.computer.as_deref()).await?;
        let place = work.account.give_folder(&work.talk, on).await?;
        Ok(got(&work.talk, &place).into())
    }
}

/// What the AI reads when it has a new place to work. What lies there comes with the background, right after it.
pub fn got(talk: &Talk, place: &Computer) -> String {
    let Computer { name, folder, .. } = place;
    match talk.shown.computer.as_ref().is_none_or(|main| main.device_id == place.device_id) {
        true => format!("You work in {folder} on “{name}” now."),
        false => format!("You have the folder {folder} on “{name}” now. Name “{name}” in `computer` to work there."),
    }
}

/// The computer that the AI means, if it names one.
pub(super) async fn named(work: &Work, name: Option<&str>) -> Result<Option<Uuid>, Failure> {
    let Some(name) = name.filter(|name| !plain(name).is_empty()) else { return Ok(None) };
    let known = work.account.known_computers().await?;
    let known = workspace::each_once(&known, &work.talk);
    if let Some(computer) = known.iter().find(|computer| plain(&computer.name) == plain(name)) {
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
    |_, _, _| Ok(None)
);

on_the_computer!(
    StopRunning,
    StopCommand,
    "stop_command",
    true,
    "Stops a command that runs in the background, with everything it has started.",
    |input| format!("Stopping command {}", input.number),
    |_, _, _| Ok(None)
);

on_the_computer!(
    UsePage,
    PageUse,
    "use_page",
    true,
    "Opens a page that you make in a browser, uses it, and shows how it looks: a picture, its text with a number at \
     everything that can be used, such as [13 button: Play], and its console. The person sees the same page beside the \
     conversation. Files of the folder need no server and reload automatically, so open a page only once. Look at \
     everything you make that has a page, also on a phone, like someone who sees it for the first time.",
    |input| match (input.purpose.trim().trim_end_matches('.'), &input.open) {
        ("", Some(open)) => format!("Opening {open}"),
        ("", None) => "Checking the page".into(),
        (purpose, _) => purpose.into(),
    },
    to_see
);

#[cfg(test)]
mod tests {
    use hub_protocol::ai::{Computer, Freedom};
    use serde_json::json;
    use uuid::Uuid;

    use super::{
        Plan, Sandbox, Wish, is_this_computer, judge, may_run, named_kinds, other_folder, plan, runs_by_itself,
    };

    #[test]
    fn what_a_sandbox_can_hold_needs_no_question() {
        let planned = |freedom, has_sandbox, command: &str, outside| {
            let sandbox = if has_sandbox { Sandbox::There } else { Sandbox::None };
            let Plan { in_sandbox, is_free } = plan(freedom, sandbox, &judge(command), outside);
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
    fn nothing_leaves_the_sandbox_on_a_computer_of_somebody_else() {
        for freedom in [Freedom::Look, Freedom::Ask, Freedom::Files, Freedom::Everything] {
            for command in
                ["git status", "ps aux", "cargo test", "docker compose up", "cat ~/.ssh/config", "rm -rf .git"]
            {
                for (sandbox, outside) in [(Sandbox::Only, false), (Sandbox::Only, true), (Sandbox::Missing, false)] {
                    assert!(plan(freedom, sandbox, &judge(command), outside).in_sandbox, "{command}");
                }
            }
        }
        let is_free = |command: &str| plan(Freedom::Everything, Sandbox::Only, &judge(command), false).is_free;
        assert!(is_free("cargo test") && !is_free("rm -rf .git") && !is_free("git push"));

        let place = Computer {
            device_id: Uuid::nil(),
            name: "Their PC".into(),
            folder: "/people/anna/shop".into(),
            platform: "macos".into(),
            freedom: Freedom::Files,
            is_own: false,
        };
        let asks_for = |folder: &str| {
            let folders = other_folder(&place, "list_files", &json!({ "path": folder })).into_iter().collect();
            let judged = judge("cargo test");
            Wish { judged, purpose: "", text: "cargo test", outside: false, hosts: vec![], folders }
        };
        assert!(may_run(&place, asks_for("/people/emil"), Sandbox::Only).is_err());
        assert!(may_run(&place, asks_for("src"), Sandbox::Only).is_ok_and(|asked| asked.is_none()));
        assert!(may_run(&place, asks_for("/people/emil"), Sandbox::There).is_ok_and(|asked| asked.is_some()));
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
