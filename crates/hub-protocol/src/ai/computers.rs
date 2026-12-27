//! The computers of a person that the AI can work on.
//!
//! On each of them runs the app, or the helper where there is no app. It listens to the hub on a line of its own and does
//! what comes: the calls of the AI, and what the person asks for in an app on another device. The hub only passes things
//! on. Nothing of the work depends on the app that asked for it, so that one can close at any time.
//!
//! The owner of a computer can let others at home use it too. It has a line for each of them then, and everything that
//! comes on it is about what belongs to them. See [`ComputerEvent::OpenTo`].

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::{
    Freedom,
    computer::{FileChange, Picture, Rules},
};
use crate::{Audience, Bytes};

/// Stands for the hub itself where a device is meant. The AI can work there as on a computer, only with less, because the
/// data of everybody is on it.
pub const THE_HUB: Uuid = Uuid::from_u128(0x636c80c9_f966_4b7e_a664_30b92734513d);

/// After so many days without use, the hub deletes the copies of its own files that it has made for a conversation.
pub const COPIES_STAY: i64 = 3;

/// What one computer has to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ComputerEvent {
    /// Said first at every new connection. Calls may have come while there was none, see [`ComputerReady`].
    Connected,
    Call {
        call: ComputerCall,
    },
    /// Nobody needs it any more.
    Cancel {
        id: Uuid,
    },
    /// Somebody wrote something while a command runs. It goes on in the background, so that the AI can read it.
    Hurry {
        conversation: Uuid,
    },
    /// The person wants something in an app on another device.
    Ask {
        id: Uuid,
        ask: Ask,
    },
    ConversationDeleted {
        conversation: Uuid,
    },
    /// These people at home may use this computer as well, and nobody else may any more. For each of them it opens another
    /// line to the hub with `?for=` and their id. What it does on that line happens in a space that belongs to them.
    OpenTo {
        people: Vec<Uuid>,
    },
    #[serde(other)]
    Unknown,
}

/// Work for a computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerCall {
    pub id: Uuid,
    pub conversation: Uuid,
    /// Refers to [`AiPart::Call::id`](super::AiPart::Call::id).
    #[serde(default)]
    pub call: String,
    /// The entry of the conversation that this call belongs to. The AI has written all calls of an answer before it saw
    /// what came of the first one.
    #[serde(default)]
    pub answer: Uuid,
    pub folder: String,
    /// Whether it only gets to reach that folder, because nobody was asked. Only for what runs programs.
    #[serde(default)]
    pub in_sandbox: bool,
    /// Another folder there, which somebody has allowed for this call. The path in the input is complete then. Only for
    /// the tools for files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elsewhere: Option<String>,
    /// Other folders there that what runs in a sandbox reaches as well, because somebody has allowed them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<AllowedFolder>,
    /// What in a command keeps all of a computer busy, such as `cargo test`. Only a few of those run at a time there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heavy: Option<String>,
    pub name: String,
    pub input: Value,
}

/// A folder besides the one of the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedFolder {
    pub folder: String,
    pub can_change: bool,
}

/// Sent by a computer when it is ready to work, also after it lost the connection.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComputerReady {
    /// Calls it has taken on and will still answer. The hub gives it all others again.
    pub running: Vec<Uuid>,
    /// The steps whose commands still run there. All others are over.
    #[serde(default)]
    pub commands: Vec<Step>,
    pub about: AboutComputer,
    /// Those that the person has chosen for the AI there.
    pub folders: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComputerResult {
    pub output: String,
    pub failed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<FileChange>,
    /// The folder that this is in, unless it is the one that the call was for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_in: Option<String>,
    /// What the project wants for the file that this was about, besides the rules for everything. They come every time, and
    /// the hub knows which of them the AI has got.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rules>,
    /// Everything it saw was made in this conversation, so nothing private of the person can be in it.
    #[serde(default)]
    pub is_all_own: bool,
}

/// What a computer says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AboutComputer {
    /// The same for everything that runs on this computer, whoever is signed in to the hub there. It says nothing else.
    /// Empty when the computer doesn't say.
    pub machine: String,
    /// Such as `macOS 26.2`.
    pub system: String,
    /// What commands run in there, such as `Git Bash`.
    pub shell: String,
    /// Programs for making things, such as `Xcode 26.2`.
    pub programs: Vec<String>,
    /// Such as `Apple M4 Max`. Empty when it doesn't say.
    pub processor: String,
    pub cores: usize,
    /// In bytes.
    pub memory: u64,
    /// Such as `NVIDIA GeForce RTX 5090`. Only those that aren't a part of the processor.
    pub graphics: Vec<String>,
    /// Whether Python can run there in a way that it only reaches the folder of its conversation. Nobody has to allow that.
    pub has_sandbox: bool,
    /// Whether commands can run there in a sandbox as well. They reach the folder, installed programs, and the places
    /// where packages come from.
    pub has_sandbox_for_commands: bool,
    /// Whether it can copy files to and from another computer, see [`Ask::TakeFiles`].
    pub can_copy: bool,
    /// Whether every conversation gets a folder there when it needs one. Otherwise only those have one for which the person
    /// has chosen it.
    pub is_for_every_chat: bool,
    /// Whether the person has allowed on this computer that their other devices use it: choose folders there, and say how
    /// much the AI may do in them.
    pub is_shared: bool,
    /// Whether it can also work for others at home, see [`ComputerEvent::OpenTo`]. Older versions of the app can't.
    pub takes_others: bool,
    /// It works for somebody whom its owner lets use it. Then programs only run in a sandbox there, and nothing outside of
    /// the space for this person can be reached. The hub says so, and not the computer.
    pub is_lent: bool,
}

impl AboutComputer {
    /// How strong it is, such as `Apple M4 Max with 16 cores, 64 GB of memory`.
    pub fn strength(&self) -> Option<String> {
        const GB: u64 = 1024 * 1024 * 1024;
        let processor = match (self.processor.as_str(), self.cores) {
            (_, 0) => return None,
            ("", cores) => format!("{cores} cores"),
            (processor, cores) => format!("{processor} with {cores} cores"),
        };
        // The system keeps a little of it for itself, and people know the size that they bought.
        let memory = format!("{} GB of memory", (self.memory + GB / 2) / GB);
        let parts = [processor, memory].into_iter().chain(self.graphics.iter().cloned());
        Some(parts.collect::<Vec<_>>().join(", "))
    }
}

/// One of the person's computers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownComputer {
    /// Its device.
    pub id: Uuid,
    /// Such as `Emil-stationary`.
    pub name: String,
    /// Such as `windows`.
    pub platform: String,
    /// It runs the helper and not the app.
    pub is_helper: bool,
    /// It is on and listens to the hub right now.
    pub is_on: bool,
    pub last_seen_at: Timestamp,
    pub about: AboutComputer,
    /// Whoever lets this person use it. Nobody if it is their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lent_by: Option<Uuid>,
    /// Who may use it besides its owner. Only its owner gets to know that.
    #[serde(default = "nobody_else")]
    pub open_to: Audience,
    /// What it is used for right now. Only its owner gets to know that.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used_now: Vec<UsedNow>,
}

/// Something that the AI does on a computer right now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsedNow {
    /// Somebody else at home for whom it does that. Nobody gets to know more about it.
    pub person: Option<Uuid>,
    /// Which conversation of the owner it is, with its title.
    pub conversation: Option<Uuid>,
    pub title: String,
}

fn nobody_else() -> Audience {
    Audience::Private
}

/// Who may use a computer from now on besides its owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenComputer {
    pub audience: Audience,
}

impl KnownComputer {
    /// Whether both are one computer. It can be there twice: it runs the app and the helper, or somebody signed in there
    /// again without having signed out before.
    pub fn is_same_computer(&self, other: &Self) -> bool {
        match (self.about.machine.as_str(), other.about.machine.as_str()) {
            // One of them was there last with an app that didn't say it yet.
            ("", _) | (_, "") => {
                self.name.to_lowercase() == other.name.to_lowercase() && self.platform == other.platform
            }
            (one, other) => one == other,
        }
    }

    /// Each computer once. Of those that are one, the one for which `is_first` holds counts, or else one that is on, and
    /// the person's own before the same one that somebody shares with them.
    pub fn each_once(known: &[Self], is_first: impl Fn(Uuid) -> bool) -> Vec<&Self> {
        let mut all: Vec<_> = known.iter().collect();
        all.sort_by_key(|computer| (!is_first(computer.id), !computer.is_on, computer.lent_by.is_some()));
        let (mut each, mut seen): (Vec<&Self>, Vec<&Self>) = Default::default();
        for computer in all {
            let is_new = !seen.iter().any(|known| known.is_same_computer(computer));
            if is_new {
                each.push(computer);
            }
            // Two computers can have the same name, so one that is only known by its name says nothing about the others.
            if is_new || !computer.about.machine.is_empty() {
                seen.push(computer);
            }
        }
        each
    }
}

/// What an app can ask one of the person's computers for. The AI cannot, it has its [calls](ComputerCall).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "for", rename_all = "snake_case")]
pub enum Ask {
    /// What the AI should know about a folder before it begins. Answered with
    /// [`Surroundings`](super::computer::Surroundings).
    LookAround { conversation: Uuid, folder: String },
    /// What is in a folder, or in the one that people start in. Answered with [`FoldersThere`].
    Folders {
        #[serde(default)]
        folder: Option<String>,
    },
    /// Makes a folder for a new project. If there is one with this name already, it is meant. Answered with its path.
    NewFolder {
        name: String,
        /// Among the projects when left out.
        #[serde(default)]
        within: Option<String>,
    },
    /// Lets the AI work in a folder, as freely as the last time if that is left out. Answered with the [`Freedom`].
    UseFolder {
        folder: String,
        #[serde(default)]
        freedom: Option<Freedom>,
    },
    /// The folders that the person has chosen for the AI there. Answered with [`ChosenFolder`]s, the last one first.
    ChosenFolders,
    /// The AI may not work in a folder any more. Nothing happens to the folder itself. Answered with nothing.
    ForgetFolder { folder: String },
    /// Makes a folder for the files of a conversation without one, or finds the one that it got before. Answered with its
    /// path.
    OwnFolder {
        conversation: Uuid,
        /// What it is about, for the name of the folder.
        name: String,
        /// Whether the person wrote it at this computer.
        is_from_here: bool,
    },
    /// The files in a folder, those that were changed last first. Answered with their paths in it.
    Names { folder: String },
    /// Answered with a [`FileThere`].
    ReadFile { folder: String, path: String },
    /// Puts a file into a folder. Answered with what it is called there.
    AddFile { folder: String, name: String, data: Bytes },
    /// Gets a file from the hub, however large, and puts it into a folder. Answered with what it is called there.
    Fetch {
        folder: String,
        /// The way from there to where it goes, such as `Weekly menu/scripts`. Folders that are missing are made.
        #[serde(default)]
        within: String,
        name: String,
        parcel: Uuid,
    },
    /// Says what the hub has to know about a file before it takes it. Answered with a [`FileKnown`].
    Measure { folder: String, path: String },
    /// Sends a file to the hub, however large. Answered with nothing.
    Send { folder: String, path: String, parcel: Uuid },
    /// What lies in a folder, to compare it with one on another computer. Answered with [`FilesThere`].
    Compare {
        folder: String,
        /// Files and folders in it. If there are none, everything but what `.gitignore` leaves out.
        #[serde(default)]
        paths: Vec<String>,
    },
    /// Sends several files to the hub in one parcel. Answered with nothing.
    SendFiles { folder: String, paths: Vec<String>, parcel: Uuid },
    /// Makes a folder like one on another computer, in a step that can be undone. Answered with [`FilesTaken`].
    TakeFiles {
        folder: String,
        files: Vec<FileToTake>,
        /// With everything that isn't deleted.
        #[serde(default)]
        parcel: Option<Uuid>,
        /// As in [`FilesThere::is_all_own`] of the other folder.
        #[serde(default)]
        is_all_own: bool,
        step: Step,
    },
    /// Copies a file from the same computer into a folder, unless it is in there already. Answered with what it is called
    /// there.
    BringIn { folder: String, file: String },
    /// What some steps of the AI did together. Answered with [`StepsThere`].
    Steps { steps: Vec<Step> },
    /// Puts files back to how they were before some steps, or with `again` to how they were after them. Answered with
    /// [`Undone`].
    Undo {
        folder: String,
        steps: Vec<Step>,
        #[serde(default)]
        again: bool,
        /// Even if somebody has changed them since.
        #[serde(default)]
        anyway: bool,
    },
    /// Stops a command that runs there. Answered with nothing.
    StopCommand { conversation: Uuid, number: u32 },
}

/// What came of an [`Ask`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "went", rename_all = "snake_case")]
pub enum Told {
    Well {
        answer: Value,
    },
    /// In words for people.
    Wrong {
        why: String,
    },
}

/// The folders in a folder, for whoever chooses one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldersThere {
    pub folder: String,
    /// The one around it, if there is one that can be chosen from.
    pub around: Option<String>,
    pub folders: Vec<FolderThere>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderThere {
    pub name: String,
    pub path: String,
    /// Whether somebody already makes something in it.
    pub is_project: bool,
}

/// A folder where the AI may work, and how freely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChosenFolder {
    /// The complete path on that computer.
    pub folder: String,
    pub freedom: Freedom,
}

/// A file on one of the person's computers that is about to go to the hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileKnown {
    pub name: String,
    pub size: u64,
    /// The BLAKE3 of what is in it.
    pub content: Bytes,
}

/// What lies in a folder of one of the person's computers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesThere {
    pub files: Vec<FileInFolder>,
    /// What was asked for and isn't there.
    #[serde(default)]
    pub missing: Vec<String>,
    /// Everything in the folder was made in the conversation that it belongs to, so nothing private of the person can be
    /// in it.
    #[serde(default)]
    pub is_all_own: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInFolder {
    /// Relative to the folder, with `/` on every system.
    pub path: String,
    pub size: u64,
    /// The BLAKE3 of what is in it. A text has the same one on every system, however its lines end there.
    pub content: Bytes,
}

/// What becomes of a file when a folder is made like one on another computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileToTake {
    pub path: String,
    /// How it has to be, as [`FileInFolder::content`], or it stays as it is. None if it must not be there.
    pub before: Option<Bytes>,
    /// None to delete it.
    pub after: Option<Bytes>,
}

/// What came of [`Ask::TakeFiles`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesTaken {
    /// Only the first ones if there are many.
    pub changes: Vec<FileChange>,
    /// What stayed as it was.
    pub left: Vec<FileLeft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLeft {
    pub path: String,
    /// In words for the AI.
    pub why: String,
}

/// A file from the folder of a conversation that the person wants to have among their own files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeepFile {
    pub folder: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileThere {
    /// The complete path on that computer.
    pub path: String,
    pub data: Bytes,
}

/// What the AI did with one call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub conversation: Uuid,
    /// Refers to [`AiPart::Call::id`](super::AiPart::Call::id).
    pub call: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepsThere {
    /// One change for each file.
    pub changes: Vec<FileChange>,
    /// Whether they are undone. Nothing if that computer cannot undo them.
    pub is_undone: Option<bool>,
}

/// How undoing went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Undone {
    /// The files that are now as they were.
    Done(Vec<String>),
    /// Somebody has changed these since. Nothing was touched.
    ChangedSince(Vec<String>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_computer_is_there_once() {
        let computer = |id, name: &str, machine: &str, is_on| KnownComputer {
            id: Uuid::from_u128(id),
            name: name.into(),
            platform: "windows".into(),
            is_helper: false,
            is_on,
            last_seen_at: Timestamp::UNIX_EPOCH,
            about: AboutComputer { machine: machine.into(), ..Default::default() },
            lent_by: None,
            open_to: Audience::Private,
            used_now: Vec::new(),
        };
        let known = [
            // From before somebody signed in again, with an app that didn't say yet which computer it is on.
            computer(1, "Emil-stationary", "", false),
            computer(2, "Emil-stationary", "a", true),
            // Renamed since then.
            computer(3, "The big one", "a", false),
            computer(4, "Emil-stationary", "b", false),
        ];
        let ids = |first| {
            let each = KnownComputer::each_once(&known, |id| id == Uuid::from_u128(first));
            each.iter().map(|computer| computer.id.as_u128()).collect::<Vec<_>>()
        };
        assert_eq!(ids(0), [2, 4]);
        assert_eq!(ids(3), [3, 4]);

        // Somebody shares the computer where this person is signed in, too.
        let shared = KnownComputer { lent_by: Some(Uuid::from_u128(9)), ..computer(5, "Family PC", "a", true) };
        let own = |is_on| KnownComputer { is_on, ..computer(2, "Emil-stationary", "a", true) };
        for (is_on, id) in [(true, 2), (false, 5)] {
            let known = [shared.clone(), own(is_on)];
            assert_eq!(KnownComputer::each_once(&known, |_| false)[0].id, Uuid::from_u128(id));
        }
    }
}
