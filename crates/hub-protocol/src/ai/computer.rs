//! What the AI can ask an app to do on the computer it runs on. The name of a [`ComputerCall`](super::ComputerCall)
//! decides which of these its input is. The comments are read by the AI.

use jiff::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// `list_files`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FolderAt {
    /// Relative to the folder of this conversation. Empty for the folder itself. For another folder of the computer, the
    /// complete path.
    #[serde(default)]
    pub path: String,
    /// How many levels of folders to show. 1 when left out, or all of them together with `files`.
    #[serde(default)]
    pub depth: Option<usize>,
    /// Only files whose name or path fits, such as `*.md` or `src/**/*.rs`.
    #[serde(default)]
    pub files: Option<String>,
}

/// `read_file`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileAt {
    /// Relative to the folder of this conversation. For a file in another folder of the computer, the complete path.
    pub path: String,
    /// The first line to read, counted from 1.
    #[serde(default)]
    pub from_line: Option<usize>,
    /// How many lines to read. As many as fit when left out.
    #[serde(default)]
    pub lines: Option<usize>,
}

/// `search_files`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FindIn {
    /// Regular expression. Start it with (?i) to ignore upper and lower case.
    pub pattern: String,
    /// Folder or file to search. Everything when empty. For another folder of the computer, the complete path.
    #[serde(default)]
    pub path: String,
    /// Only files whose name or path fits, such as `*.md`.
    #[serde(default)]
    pub files: Option<String>,
    /// How many lines to show before and after each find.
    #[serde(default)]
    pub around: Option<usize>,
    /// Only which files it occurs in, and how often.
    #[serde(default)]
    pub only_names: bool,
}

/// `write_file`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NewFile {
    /// Relative to the folder of this conversation, or the complete path. Missing folders are created.
    pub path: String,
    /// The complete text of the file.
    pub text: String,
    /// The hub says so when the answer of the AI became too long before the text ended.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[schemars(skip)]
    pub unfinished: bool,
}

/// `edit_file`. One change for each call, because models make mistakes when they write lists of texts.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Edit {
    /// Relative to the folder of this conversation, or the complete path.
    pub path: String,
    /// The first line that goes away.
    pub from: usize,
    /// The last line that goes away. The same as `from` when it is only one.
    pub to: usize,
    /// What line `from` says now, without its number. Of a long line the beginning is enough.
    pub first: String,
    /// What line `to` says now. Leave it out when it is the same line.
    #[serde(default)]
    pub last: String,
    /// The lines that stand there instead, with their indentation. Empty when the old ones only go away. To add lines,
    /// replace a line with itself and the new ones.
    pub text: String,
}

/// `run_command`
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Program {
    pub command: String,
    /// What it does, in a few words for somebody who does not know commands, such as “Running the tests”.
    #[serde(default)]
    pub purpose: String,
    /// How long to wait for it. 120 when left out, 1800 at most. What takes longer goes on in the background.
    #[serde(default)]
    pub seconds: Option<u64>,
    /// For what keeps running, such as a server. You get what it prints in the first seconds, and its number.
    #[serde(default)]
    pub background: bool,
    /// For what goes on in the background: a regular expression, such as `error|ready in`. You hear by yourself about new
    /// lines that fit, while you do something else or nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_for: Option<String>,
    /// Only for a sandbox: what else on the internet it has to reach, such as `api.example.com`. The person is asked about
    /// each new one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// Only for a sandbox: other folders in which it has to change files, as complete paths. The person is asked about each
    /// new one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// Runs it without the sandbox, where it reaches what the person does. They are asked, so only use it for what cannot
    /// work in the sandbox.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
}

impl Program {
    /// What it reaches from a sandbox besides packages and code, in one way of writing it for whoever asks about it and
    /// whoever lets it through: `api.example.com`, or `*.example.com` for all below it.
    pub fn reaches(&self) -> Vec<String> {
        let tidy = |host: &String| {
            let host = host.trim().to_lowercase();
            let host = host.split_once("://").map_or(&*host, |(_, rest)| rest);
            let host = host.split(['/', '?', '#']).next()?.rsplit('@').next()?;
            let host = host.split_once(':').map_or(host, |(host, _)| host).trim_end_matches('.');
            let name = host.strip_prefix("*.").unwrap_or(host);
            let is_name = name.contains('.') && name.chars().all(|it| it.is_alphanumeric() || "-._".contains(it));
            is_name.then(|| host.to_owned())
        };
        let mut hosts: Vec<_> = self.hosts.iter().filter_map(tidy).collect();
        hosts.sort();
        hosts.dedup();
        hosts
    }
}

/// `look_at_command`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LookAtCommand {
    /// The number of the command.
    pub number: u32,
    /// Something to type into it first. A line only counts with `\n` at its end.
    #[serde(default)]
    pub type_in: Option<String>,
    /// How long to wait for something new, or for its end. It does not wait when left out.
    #[serde(default)]
    pub seconds: Option<u64>,
    /// Only the lines of its whole output that fit this regular expression.
    #[serde(default)]
    pub find: Option<String>,
    /// Show its whole output from this line on, instead of what is new.
    #[serde(default)]
    pub from_line: Option<usize>,
    /// The same as in `run_command`, from now on. Empty if you don't want to hear about it any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_for: Option<String>,
}

/// `stop_command`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StopCommand {
    /// The number of the command.
    pub number: u32,
}

/// `run_python`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PythonScript {
    /// What it does, in a few words for somebody who does not know code, such as “Drawing the chart”.
    pub purpose: String,
    /// The script. It begins in the folder of this conversation, where the files that it writes stay.
    pub code: String,
    /// The packages from PyPI that it imports, such as `numpy` and `pillow`. Name all of them each time.
    #[serde(default)]
    pub packages: Vec<String>,
    /// How long to wait for it. 120 when left out, 1800 at most. What takes longer goes on in the background.
    #[serde(default)]
    pub seconds: Option<u64>,
}

/// What a step did to a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    /// Relative to the folder, with `/` on every system.
    pub path: String,
    pub kind: ChangeKind,
    /// How many lines are new, and how many are gone.
    pub added: usize,
    pub removed: usize,
    /// A unified diff. Empty when it is not a text, or much too long to look at.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub diff: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Created,
    Changed,
    Deleted,
}

/// A PNG, JPEG, GIF or WebP that a step brought back for the AI to look at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    pub media_type: String,
    /// Base64.
    pub data: String,
    /// The file that it shows, if the step has made or changed that. People see it in the answer then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// A command on somebody's computer, as it is right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningCommand {
    pub conversation: Uuid,
    /// The computer that it runs on. The hub fills this in.
    #[serde(default)]
    pub device_id: Uuid,
    /// The call that started it, see [`AiPart::Call`](super::AiPart::Call).
    pub call: String,
    /// Counted from 1 in each conversation, for as long as the app is open.
    pub number: u32,
    pub command: String,
    pub purpose: String,
    /// The end of what it has printed so far.
    pub printed: String,
    pub state: CommandState,
    /// The AI goes on while it runs.
    pub in_background: bool,
    pub started_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CommandState {
    Running,
    Ended {
        /// Not known when something stopped it.
        code: Option<i32>,
    },
    /// Somebody did not want it any more.
    Stopped,
}

/// What the AI should know about a folder before it begins to work there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Surroundings {
    /// The system and how commands run there, such as `Windows 11. Commands run in Git Bash.`
    pub system: String,
    /// Programs for making things that are installed.
    pub programs: Vec<String>,
    /// What lies in the folder itself.
    pub files: Vec<String>,
    /// Where git is, when the folder is in a repository.
    pub branch: Option<String>,
    /// What the people of this project want from whoever works on it.
    pub rules: Vec<Rules>,
    /// What they want for some of its files. The text comes with the first step at such a file, see
    /// [`ComputerResult::rules`](super::computers::ComputerResult::rules).
    pub later: Vec<LaterRules>,
    pub skills: Vec<Skill>,
    /// See [`ComputerResult::is_all_own`](super::computers::ComputerResult::is_all_own).
    pub is_all_own: bool,
}

/// The text of an `AGENTS.md`, or of another file like that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    pub path: String,
    pub text: String,
}

/// Rules that only count for files whose path fits one of these patterns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaterRules {
    pub path: String,
    pub files: Vec<String>,
}

/// Instructions for a kind of work that lie in the project, see <https://agentskills.io>.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub about: String,
    /// The file to read before using it.
    pub path: String,
    /// Only when the person asks for it by its name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_only_on_request: bool,
}

/// Something the computer tells a conversation by itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputerNews {
    pub text: String,
    /// Whether the AI should look at it now, instead of when it works the next time.
    pub now: bool,
}

#[cfg(test)]
mod tests {
    use super::Program;

    #[test]
    fn everybody_writes_hosts_the_same_way() {
        let hosts = [
            "https://API.example.com/v1?x=1",
            "api.example.com:443",
            "*.example.com",
            "[::1]:80",
            "github.com@evil.example",
            "*",
            "*.com",
            "localhost:5432",
            "a b.com",
            "",
        ];
        let program = Program { hosts: hosts.map(Into::into).into(), ..Program::default() };
        assert_eq!(program.reaches(), ["*.example.com", "api.example.com", "evil.example"]);
    }
}
