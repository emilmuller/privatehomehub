//! A conversation with the assistant, as somebody sees it: the hub's entries, live events and open calls put together
//! into [`Row`]s.
//!
//! Texts are [`Arc<str>`], because the rows are made anew with every word that comes.

pub mod acts;
pub mod asks;
pub mod begin;
pub mod code;
pub mod json;
pub mod made;
pub mod mention;
pub mod places;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use hub_protocol::{
    access::Saved,
    activity::Sent,
    ai::{
        self as protocol, AiEvent, AiPart, AnswerPart, Call, ChatAnswer, ChatStep, Computer, Content, Conversation,
        ConversationDetails, ConversationKind, ConversationState, Draft, Effects, Entry, EntryBody, Made, Queued,
        RunsOn, SAID_NO, STOPPED, WaitsFor,
        computer::{ChangeKind, CommandState, FileChange, Picture, RunningCommand},
        record::{Did, Record, WebPage},
    },
    plan::{PLAN, WorkPlan},
    screens::Look,
};
use hub_written::in_words;
use jiff::Timestamp;
use serde_json::Value;
use uuid::Uuid;

/// One thing in the conversation, from top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Person(Said),
    /// Markdown. `number` counts the answers of the conversation, so an answer that is still being written is the same
    /// one when it is finished.
    Answer {
        number: usize,
        text: Arc<str>,
        is_writing: bool,
    },
    /// What the AI thought and did between two answers.
    Work {
        number: usize,
        steps: Vec<Step>,
    },
    /// Something to look at and use, in the middle of the answer.
    Piece(Shown),
    /// A letter that the AI has read, with what the hub would add because of it. `call` is where it did so.
    Letter {
        call: Arc<str>,
        paper: Uuid,
    },
    /// The files on somebody's computer that are different now.
    Changed {
        number: usize,
        changed: Arc<Changed>,
    },
    /// What the AI has saved, changed or deleted in the hub since somebody said something, and who can see it.
    Saved {
        number: usize,
        saved: Arc<[Saved]>,
    },
    /// The end of everything the AI did and said without anybody in between.
    Foot {
        number: usize,
        turn: Arc<Turn>,
    },
    /// A screen that the AI built and that is in the app now.
    Built(Built),
    /// The AI needs somebody before it can go on.
    Wait(Call),
    /// Something happened that made the AI go on by itself.
    Notice(Arc<str>),
    /// The AI has begun, but there is nothing to show yet.
    Beginning,
    Interrupted,
    /// The AI only remembers a summary of what is above.
    Shortened,
    Problem(Arc<str>),
}

/// How an answer came about, for those who want to know.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Turn {
    /// Those that show as something else in the conversation, such as a picture or a list.
    pub steps: Vec<Step>,
    /// Each time a model was asked.
    pub made: Vec<Made>,
    /// How many milliseconds the models and the steps took together, without the time that somebody was waited for.
    pub took: u64,
    /// The last thing that a model wrote, by which the hub knows what it got to read for it.
    pub last: Option<Uuid>,
    /// What left the home, besides what the models read.
    pub sent: Vec<Sent>,
    /// What it may have changed, which can be undone.
    pub deeds: Vec<Uuid>,
    /// The web pages that the answer is based on.
    pub sources: Vec<WebPage>,
}

/// What the AI did to files between two things that somebody said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changed {
    /// The calls that did it, first to last.
    pub calls: Vec<Arc<str>>,
    pub files: Vec<ChangedFile>,
    /// Where they are.
    pub on: Option<Computer>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChangedFile {
    pub path: Arc<str>,
    pub kind: ChangeKind,
    pub added: usize,
    pub removed: usize,
    /// One for each time it was changed.
    pub diffs: Vec<Arc<str>>,
    /// How it looks, if it is a picture.
    pub shot: Option<Shot>,
}

impl From<FileChange> for ChangedFile {
    fn from(change: FileChange) -> Self {
        let FileChange { path, kind, added, removed, diff } = change;
        let diffs = if diff.is_empty() { vec![] } else { vec![diff.into()] };
        Self { path: path.into(), kind, added, removed, diffs, shot: None }
    }
}

impl Changed {
    /// What the steps did on each computer, in the order in which they came to them.
    pub fn on_each(steps: &[Step]) -> Vec<Self> {
        let place = |step: &Step| step.changed_on.as_ref().map(|on| (on.device_id, on.folder.clone()));
        let mut places: Vec<_> = steps.iter().filter(|step| !step.changes.is_empty()).map(place).collect();
        let mut seen = HashSet::new();
        places.retain(|one| seen.insert(one.clone()));
        places.iter().map(|one| Self::by(steps.iter().filter(|step| place(step) == *one))).collect()
    }

    pub fn by<'a>(steps: impl Iterator<Item = &'a Step>) -> Self {
        let mut calls = Vec::new();
        let mut files: BTreeMap<&str, ChangedFile> = BTreeMap::new();
        let mut on = None;
        for step in steps.filter(|step| !step.changes.is_empty()) {
            calls.push(step.call.clone());
            on = step.changed_on.clone().or(on);
            for change in step.changes.iter() {
                let file = files.entry(&change.path).or_insert_with(|| ChangedFile {
                    path: change.path.clone().into(),
                    kind: change.kind,
                    added: 0,
                    removed: 0,
                    diffs: Vec::new(),
                    shot: None,
                });
                let is_it = |seen: &&Seen| seen.file.as_ref().is_some_and(|file| **file == *change.path);
                file.shot = step.pictures.iter().find(is_it).map(|seen| seen.shot.clone());
                file.kind = match (file.kind, change.kind) {
                    // What is new stays new, whatever was done to it afterwards.
                    (ChangeKind::Created, ChangeKind::Changed) => ChangeKind::Created,
                    (ChangeKind::Deleted, ChangeKind::Created) => ChangeKind::Changed,
                    (_, last) => last,
                };
                file.added += change.added;
                file.removed += change.removed;
                file.diffs.extend((!change.diff.is_empty()).then(|| change.diff.as_str().into()));
            }
        }
        Self { calls, files: files.into_values().collect(), on }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// How many lines are new, and how many are gone.
    pub fn lines(&self) -> (usize, usize) {
        self.files.iter().fold((0, 0), |(added, removed), file| (added + file.added, removed + file.removed))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub name: Arc<str>,
    pub is_for_all: bool,
    /// Whether it was there before.
    pub is_changed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// The call that made it, by which the hub knows it.
    pub call: Arc<str>,
    pub title: Arc<str>,
    /// Whether it takes something from a database, so that it can change by itself.
    pub is_live: bool,
    /// What it showed when it was made, if that came with the answer.
    pub look: Option<Arc<Look>>,
}

impl Shown {
    fn of(tool: &str, call: &str, input: &Value) -> Option<Self> {
        let code = input["code"].as_str().filter(|_| tool == "show")?;
        // An element that it uses can change as well.
        let is_live = code.contains("sql") || code.split('<').skip(1).any(is_own_element);
        Some(Self {
            call: call.to_owned().into(),
            title: input["title"].as_str()?.to_owned().into(),
            is_live,
            look: None,
        })
    }
}

/// Whether a tag that begins like this is one of a saved element, such as `boarding-pass`.
fn is_own_element(tag: &str) -> bool {
    let name = tag.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').next().unwrap_or_default();
    name.starts_with(|c: char| c.is_ascii_lowercase()) && name.contains('-')
}

impl Built {
    fn of(tool: &str, input: &Value) -> Option<Self> {
        let text = |name: &str| input[name].as_str().map(str::trim).filter(|text| !text.is_empty());
        (tool == "save_screen").then_some(())?;
        Some(Self {
            name: text("rename_to").or(text("name"))?.to_owned().into(),
            is_for_all: text("place") != Some("private"),
            is_changed: text("code").is_none(),
        })
    }
}

impl Row {
    /// Two rows that are alike are the same one at another time.
    pub fn is_like(&self) -> (std::mem::Discriminant<Self>, usize) {
        let number = match self {
            Self::Answer { number, .. }
            | Self::Work { number, .. }
            | Self::Changed { number, .. }
            | Self::Saved { number, .. }
            | Self::Foot { number, .. } => *number,
            _ => 0,
        };
        (std::mem::discriminant(self), number)
    }

    /// What somebody who can't see the conversation has to hear when it comes: an answer once all of it is there, what the
    /// AI needs from them, and what went wrong.
    pub fn read_aloud(&self) -> Option<String> {
        Some(match self {
            Self::Answer { text, is_writing: false, .. } => in_words(text),
            Self::Problem(text) => text.to_string(),
            Self::Wait(call) => in_words(&call.waits_for.as_ref()?.asks()?),
            Self::Beginning => "Thinking".into(),
            Self::Interrupted => "Stopped".into(),
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    pub text: Arc<str>,
    pub pictures: Arc<[Shot]>,
    /// What came with it, by id and name.
    pub files: Arc<[(Uuid, Arc<str>)]>,
    /// Set while the AI has not seen it, to take it back.
    pub queued: Option<Uuid>,
    /// Still on its way to the hub.
    pub is_sending: bool,
    /// Where it stands in the conversation, once it is a part of it.
    pub entry: Option<Uuid>,
}

/// A picture, with its size, so that it has its place before it is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    /// Such as `image/png`.
    pub media_type: Arc<str>,
    pub bytes: Arc<[u8]>,
    /// Its width divided by its height.
    pub shape: f32,
    /// In its own dots. Larger than that, it would only be blurry.
    pub width: f32,
}

impl Shot {
    fn read(media_type: &str, data: &str) -> Option<Self> {
        let bytes = STANDARD.decode(data).ok()?;
        let size = imagesize::blob_size(&bytes).ok()?;
        let (width, height) = (size.width.max(1) as f32, size.height.max(1) as f32);
        Some(Self { media_type: media_type.into(), bytes: bytes.into(), shape: width / height, width })
    }
}

/// A picture that the AI looked at.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// The file that it is, if it has just made one.
    pub file: Option<Arc<str>>,
    pub shot: Shot,
}

impl Seen {
    fn read(picture: Picture) -> Option<Self> {
        let shot = Shot::read(&picture.media_type, &picture.data)?;
        Some(Self { file: picture.file.map(Arc::from), shot })
    }
}

impl Said {
    /// What was sent, to write it again.
    pub fn content(&self) -> Vec<Content> {
        let pictures = self
            .pictures
            .iter()
            .map(|shot| Content::Image { media_type: shot.media_type.to_string(), data: STANDARD.encode(&shot.bytes) });
        let files = self.files.iter().map(|(id, name)| Content::File { id: *id, name: name.to_string() });
        let words = (!self.text.is_empty()).then(|| Content::Text { text: self.text.to_string() });
        pictures.chain(files).chain(words).collect()
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.text == other.text && self.pictures.len() == other.pictures.len() && self.files == other.files
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Step {
    pub kind: StepKind,
    pub title: Arc<str>,
    pub state: StepState,
    /// The call it is, to find the helper that it started. Empty for what is no call.
    pub call: Arc<str>,
    /// What went in, in short and exactly.
    pub input: Arc<str>,
    pub given: Arc<Value>,
    pub output: Arc<str>,
    /// What the AI looked at.
    pub pictures: Arc<[Seen]>,
    /// What it did to files on somebody's computer.
    pub changes: Arc<[FileChange]>,
    pub changed_on: Option<Computer>,
    /// The computer that it ran on. Nothing for what the hub did.
    pub runs_on: Option<RunsOn>,
    /// The command that it started there, while it runs.
    pub command: Option<Arc<RunningCommand>>,
    /// What left the home with it.
    pub sent: Arc<[Sent]>,
    /// What it saved, changed or deleted in the hub.
    pub saved: Arc<[Saved]>,
    /// What it did on the way, so far or in the end.
    pub record: Arc<Record>,
    /// Since when it runs, as long as it does.
    pub began: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StepKind {
    Screen,
    Thinking,
    Data,
    Web,
    /// The browser on the hub.
    Browser,
    Knowledge,
    Computer,
    Calendar,
    Time,
    Helper,
    Showing,
    Search,
    Mail,
    Chats,
    Files,
    Places,
    /// What is connected with the home, such as lights.
    Devices,
    Plugins,
    Projects,
    ToDos,
    /// The steps of a long job.
    Plan,
    /// What became of earlier changes.
    Undo,
    #[default]
    Other,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StepState {
    Running,
    #[default]
    Done,
    Failed,
    /// Somebody did not allow it.
    Declined,
    Stopped,
}

impl StepState {
    /// How it went, if it did not do what it was for.
    pub fn problem(self) -> Option<&'static str> {
        match self {
            Self::Running | Self::Done => None,
            Self::Failed => Some("Failed"),
            Self::Declined => Some("Not allowed"),
            Self::Stopped => Some("Stopped"),
        }
    }
}

impl Step {
    pub fn has_failed(&self) -> bool {
        self.state == StepState::Failed
    }

    /// Whether there is more to see than its words. In a chat with others, what is behind a step comes only when somebody
    /// wants to see it.
    pub fn has_more(&self, is_in_chat: bool) -> bool {
        let is_known = !(self.input.is_empty()
            && self.output.is_empty()
            && self.changes.is_empty()
            && self.sent.is_empty()
            && self.record.acts.is_empty());
        self.kind != StepKind::Thinking && (is_known || (is_in_chat && !self.call.is_empty()))
    }

    /// What it does, or did once it is over.
    pub fn words(&self) -> Arc<str> {
        match self.state {
            StepState::Done => in_the_past(&self.title).map_or(self.title.clone(), Into::into),
            // It did not do it.
            _ => self.title.clone(),
        }
    }
}

/// The computers that steps ran on, each once, in the order in which they came to them.
pub fn computers_of(steps: &[Step]) -> Vec<&RunsOn> {
    let mut seen = HashSet::new();
    steps.iter().filter_map(|step| step.runs_on.as_ref()).filter(|on| seen.insert(on.device_id)).collect()
}

/// What the hub and the AI call a step while it runs, and what it is called afterwards.
const VERBS: [(&str, &str); 100] = [
    ("Adding", "Added"),
    ("Analyzing", "Analyzed"),
    ("Applying", "Applied"),
    ("Archiving", "Archived"),
    ("Asking", "Asked"),
    ("Blowing", "Blew"),
    ("Browsing", "Browsed"),
    ("Building", "Built"),
    ("Calculating", "Calculated"),
    ("Changing", "Changed"),
    ("Checking", "Checked"),
    ("Choosing", "Chose"),
    ("Cleaning", "Cleaned"),
    ("Clearing", "Cleared"),
    ("Clicking", "Clicked"),
    ("Closing", "Closed"),
    ("Collecting", "Collected"),
    ("Committing", "Committed"),
    ("Comparing", "Compared"),
    ("Compiling", "Compiled"),
    ("Completing", "Completed"),
    ("Confirming", "Confirmed"),
    ("Converting", "Converted"),
    ("Copying", "Copied"),
    ("Counting", "Counted"),
    ("Creating", "Created"),
    ("Deleting", "Deleted"),
    ("Downloading", "Downloaded"),
    ("Drawing", "Drew"),
    ("Editing", "Edited"),
    ("Exporting", "Exported"),
    ("Extracting", "Extracted"),
    ("Fetching", "Fetched"),
    ("Filling", "Filled"),
    ("Finding", "Found"),
    ("Fixing", "Fixed"),
    ("Flagging", "Flagged"),
    ("Forgetting", "Forgot"),
    ("Formatting", "Formatted"),
    ("Generating", "Generated"),
    ("Getting", "Got"),
    ("Going", "Went"),
    ("Importing", "Imported"),
    ("Installing", "Installed"),
    ("Launching", "Launched"),
    ("Letting", "Let"),
    ("Listing", "Listed"),
    ("Loading", "Loaded"),
    ("Looking", "Looked"),
    ("Making", "Made"),
    ("Marking", "Marked"),
    ("Measuring", "Measured"),
    ("Moving", "Moved"),
    ("Notifying", "Notified"),
    ("Opening", "Opened"),
    ("Organizing", "Organized"),
    ("Packing", "Packed"),
    ("Pausing", "Paused"),
    ("Planning", "Planned"),
    ("Playing", "Played"),
    ("Preparing", "Prepared"),
    ("Pressing", "Pressed"),
    ("Printing", "Printed"),
    ("Pushing", "Pushed"),
    ("Querying", "Queried"),
    ("Reading", "Read"),
    ("Reloading", "Reloaded"),
    ("Remembering", "Remembered"),
    ("Removing", "Removed"),
    ("Renaming", "Renamed"),
    ("Replacing", "Replaced"),
    ("Resizing", "Resized"),
    ("Restoring", "Restored"),
    ("Running", "Ran"),
    ("Saving", "Saved"),
    ("Scrolling", "Scrolled"),
    ("Searching", "Searched"),
    ("Seeing", "Saw"),
    ("Sending", "Sent"),
    ("Setting", "Set"),
    ("Showing", "Showed"),
    ("Sorting", "Sorted"),
    ("Starting", "Started"),
    ("Stopping", "Stopped"),
    ("Switching", "Switched"),
    ("Tagging", "Tagged"),
    ("Taking", "Took"),
    ("Testing", "Tested"),
    ("Trying", "Tried"),
    ("Typing", "Typed"),
    ("Unflagging", "Unflagged"),
    ("Unpacking", "Unpacked"),
    ("Updating", "Updated"),
    ("Using", "Used"),
    ("Verifying", "Verified"),
    ("Viewing", "Viewed"),
    ("Waiting", "Waited"),
    ("Watching", "Watched"),
    ("Working", "Worked"),
    ("Writing", "Wrote"),
];

/// “Reading the news” is “Read the news” afterwards. What is not known here stays as it is.
pub fn in_the_past(title: &str) -> Option<String> {
    let (first, rest) = title.split_once(' ')?;
    let (_, did) = VERBS[VERBS.binary_search_by_key(&first, |(does, _)| does).ok()?];
    Some(format!("{did} {rest}"))
}

/// A finished piece of the conversation, ready to be put into rows.
enum Piece {
    Person(Said),
    Thought(Arc<str>),
    Text(Arc<str>),
    Call {
        id: String,
        kind: StepKind,
        title: Arc<str>,
        input: Arc<str>,
        given: Arc<Value>,
        built: Option<Built>,
        shown: Option<Shown>,
    },
    /// With what a helper has to say, and what it did.
    Notice(Arc<str>, Option<Arc<str>>, Effects),
    Interrupted,
    Shortened,
    /// With what the model wrote.
    Made(Made, Option<Uuid>),
}

/// What the assistant is doing, for its icon.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Doing {
    #[default]
    Nothing,
    /// Somebody writes to it, or it has asked something.
    Listening,
    Thinking,
    /// Its answer grows.
    Speaking,
}

/// A conversation, kept up to date with [`Talk::apply`].
pub struct Talk {
    pub conversation: Conversation,
    pieces: Vec<Piece>,
    /// When each entry came, and how many pieces there were before it.
    places: Vec<(Uuid, Timestamp, usize)>,
    last: Option<Uuid>,
    results: HashMap<String, Came>,
    /// By the call that started them.
    commands: HashMap<String, Arc<RunningCommand>>,
    calls: Vec<Call>,
    /// What calls in a chat between people have done so far, for the ones that somebody looked into.
    records: HashMap<String, Arc<Record>>,
    queued: Vec<Queued>,
    /// How those look. Their pictures are only unpacked once.
    waiting: HashMap<Uuid, Said>,
    /// The message that the AI starts with now. It does not have to wait, so nobody is told that it does.
    next: Option<Uuid>,
    /// Written here, but the hub has not confirmed it.
    sending: Vec<Said>,
    draft: Draft,
    plan: Option<Arc<WorkPlan>>,
    /// A message was sent that replaces a part of the conversation, and the hub has not done that yet. What still comes
    /// belongs to that part.
    is_replacing: bool,
}

/// What came after a message, for whoever replaces it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Since {
    /// Every [`Change`](hub_protocol::changes::Change) that the assistant may have made there.
    pub deeds: Vec<Uuid>,
    /// How many files it changed on computers.
    pub files: usize,
}

/// What came back from a call.
#[derive(Clone, Default)]
struct Came {
    output: Arc<str>,
    has_failed: bool,
    pictures: Arc<[Seen]>,
    changes: Arc<[FileChange]>,
    changed_on: Option<Computer>,
    ran_on: Option<RunsOn>,
    paper: Option<Uuid>,
    sent: Arc<[Sent]>,
    deed: Option<Uuid>,
    saved: Arc<[Saved]>,
    record: Arc<Record>,
}

impl Came {
    fn state(&self) -> StepState {
        match &*self.output {
            _ if !self.has_failed => StepState::Done,
            output if output.starts_with(SAID_NO) => StepState::Declined,
            STOPPED => StepState::Stopped,
            _ => StepState::Failed,
        }
    }
}

/// What an event did to a conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Nothing,
    Changed,
    /// Something was missed, so the conversation has to be loaded again.
    Stale,
}

impl Talk {
    pub fn new(details: ConversationDetails) -> Self {
        let mut talk = Self {
            conversation: details.conversation,
            pieces: Vec::new(),
            places: Vec::new(),
            last: None,
            results: HashMap::new(),
            commands: details.commands.into_iter().map(|one| (one.call.clone(), Arc::new(one))).collect(),
            calls: details.calls,
            records: HashMap::new(),
            queued: Vec::new(),
            waiting: HashMap::new(),
            next: None,
            sending: Vec::new(),
            draft: details.draft.unwrap_or_default(),
            plan: None,
            is_replacing: false,
        };
        details.entries.into_iter().for_each(|entry| talk.add(entry));
        details.results.into_iter().for_each(|result| talk.done(result));
        talk.wait(details.queued);
        talk
    }

    /// Loaded again, with what came since somebody asked for it, first to last. `before` is what was shown until now.
    pub fn again(details: ConversationDetails, since: Vec<AiEvent>, before: Option<Self>) -> Self {
        let mut talk = Self::new(details);
        // The hub does not know of it yet.
        talk.sending = before.map(|before| before.sending).unwrap_or_default();
        // Whatever came before an entry that is here already is a part of it.
        let is_here = |event: &AiEvent| match event {
            AiEvent::Entry { entry, .. } => talk.last.is_some_and(|last| entry.id <= last),
            _ => false,
        };
        let known = since.iter().rposition(is_here).map_or(0, |at| at + 1);
        for event in since.into_iter().skip(known) {
            talk.apply(event);
        }
        talk
    }

    /// An answer in a chat between people, as a conversation of its own.
    pub fn of_answer(answer: &ChatAnswer, at: Timestamp, is_writing: bool) -> Self {
        let state = if is_writing { ConversationState::Working } else { ConversationState::Idle };
        let conversation = Conversation {
            id: Uuid::nil(),
            title: String::new(),
            kind: ConversationKind::Chat,
            parent: None,
            calls: Vec::new(),
            state,
            problem: None,
            asks: None,
            model: None,
            effort: None,
            project: None,
            computer: None,
            also_on: Vec::new(),
            task: None,
            archived: false,
            created_at: at,
            updated_at: at,
        };
        let details = ConversationDetails {
            conversation,
            entries: vec![],
            calls: vec![],
            queued: vec![],
            draft: None,
            commands: vec![],
            results: vec![],
        };
        let mut talk = Self::new(details);
        talk.places.push((Uuid::nil(), at, 0));
        let call = |id: &str, kind, title: &str, shown| Piece::Call {
            id: id.to_owned(),
            kind,
            title: title.to_owned().into(),
            input: Arc::default(),
            given: Arc::default(),
            built: None,
            shown,
        };
        let mut parts = answer.parts.iter().peekable();
        while let Some(part) = parts.next() {
            match part {
                AnswerPart::Text { text } if is_writing && parts.peek().is_none() => talk.draft.text.clone_from(text),
                AnswerPart::Text { text } if text.trim().is_empty() => {}
                AnswerPart::Text { text } => talk.pieces.push(Piece::Text(text.trim().to_owned().into())),
                AnswerPart::Thought { title } if is_writing && parts.peek().is_none() => {
                    talk.draft.thinking.clone_from(title);
                }
                AnswerPart::Thought { title } => talk.pieces.push(Piece::Thought(title.clone().into())),
                AnswerPart::Step { call: id, name, title, state } => {
                    if *state != protocol::StepState::Working {
                        let has_failed = *state == protocol::StepState::Failed;
                        talk.results.insert(id.clone(), Came { has_failed, ..Came::default() });
                    }
                    talk.pieces.push(call(id, StepKind::of(name, &Value::Null), title, None));
                }
                AnswerPart::Piece { call: id, title, look, is_live } => {
                    let shown = Shown {
                        call: id.clone().into(),
                        title: title.clone().into(),
                        is_live: *is_live,
                        look: Some(Arc::new(look.clone())),
                    };
                    talk.results.insert(id.clone(), Came::default());
                    talk.pieces.push(call(id, StepKind::Showing, title, Some(shown)));
                }
                AnswerPart::Unknown(all) => {
                    let words = all["text"].as_str().map(str::trim).filter(|words| !words.is_empty());
                    talk.pieces.extend(words.map(|words| Piece::Text(words.to_owned().into())));
                }
            }
        }
        talk.pieces.extend(answer.made.clone().map(|made| Piece::Made(made, answer.entry)));
        talk
    }

    /// What went into a step and what came out, for one that came without that.
    pub fn look_into(&mut self, step: &str, found: &ChatStep) {
        for piece in &mut self.pieces {
            if let Piece::Call { id, input, given, .. } = piece
                && id == step
            {
                *input = readable(&found.input).into();
                *given = Arc::new(found.input.clone());
            }
        }
        let record = Arc::new(found.record.clone());
        self.records.insert(step.to_owned(), record.clone());
        if let Some(came) = self.results.get_mut(step) {
            came.record = record;
            came.output = found.output.clone().unwrap_or_default().into();
            (came.sent, came.deed) = (found.sent.clone().into(), found.deed);
            came.saved = found.saved.clone().into();
        }
    }

    /// Commands that go on while the AI does something else, first to last.
    pub fn in_background(&self) -> Vec<Arc<RunningCommand>> {
        let is_there = |one: &&Arc<RunningCommand>| one.in_background && one.state == CommandState::Running;
        let mut all: Vec<_> = self.commands.values().filter(is_there).cloned().collect();
        all.sort_by_key(|one| one.number);
        all
    }

    /// The steps of the job that it is at, as they are now. Once all of them are done, the next message begins something else,
    /// also while it is still on its way.
    pub fn plan(&self) -> Option<&Arc<WorkPlan>> {
        let is_step = |piece: &&Piece| matches!(piece, Piece::Call { kind: StepKind::Plan, .. });
        let since = || self.pieces.iter().rev().take_while(move |piece| !is_step(piece));
        let is_on_its_way = !self.sending.is_empty() || !self.queued.is_empty();
        let is_over = || is_on_its_way || since().any(|piece| matches!(piece, Piece::Person(_)));
        self.plan.as_ref().filter(|plan| !plan.is_done() || !is_over())
    }

    /// Everything that the AI did to files so far.
    pub fn changed(&self) -> Changed {
        let steps = self.rows().into_iter().flat_map(|row| match row {
            Row::Work { steps, .. } => steps,
            _ => vec![],
        });
        Changed::by(steps.collect::<Vec<_>>().iter())
    }

    pub fn is_working(&self) -> bool {
        self.conversation.state == ConversationState::Working || !self.sending.is_empty() || self.begins()
    }

    /// Whether the hub has a message that the AI starts with now, and has not said yet that it is at work.
    fn begins(&self) -> bool {
        self.queued.iter().any(|queued| self.next == Some(queued.id))
    }

    /// What it does right now, and how many letters of its answer there are.
    pub fn doing(&self) -> (Doing, usize) {
        let letters = self.draft.text.len();
        // After its last word, the hub says in a moment that it is done.
        let has_spoken = self.draft == Draft::default()
            && self.sending.is_empty()
            && !self.begins()
            && matches!(self.pieces.iter().rfind(|piece| !matches!(piece, Piece::Made(..))), Some(Piece::Text(_)));
        let doing = match self.is_working() {
            true if has_spoken || !self.draft.text.trim().is_empty() => Doing::Speaking,
            true => Doing::Thinking,
            // It has asked something.
            false if self.conversation.state == ConversationState::Waiting => Doing::Listening,
            false => Doing::Nothing,
        };
        (doing, letters)
    }

    /// Shows what somebody wrote before the hub knows about it.
    pub fn sending(&mut self, content: &[Content]) {
        self.sending.push(Said { is_sending: true, ..said(content, None) });
    }

    /// Shows the conversation without this message and everything after it, and what replaces them. Without any content, the
    /// same message gets another answer.
    pub fn replacing(&mut self, entry: Uuid, content: &[Content]) {
        let earlier = self.pieces.iter().find_map(|piece| match piece {
            Piece::Person(said) if said.entry == Some(entry) => Some(said.clone()),
            _ => None,
        });
        self.cut(entry);
        self.is_replacing = true;
        match earlier.filter(|_| content.is_empty()) {
            Some(earlier) => self.sending.push(Said { is_sending: true, entry: None, ..earlier }),
            None => self.sending(content),
        }
    }

    /// Whether a part of what the hub still has is not shown here any more.
    pub fn is_replacing(&self) -> bool {
        self.is_replacing
    }

    /// Takes away this entry and everything after it.
    fn cut(&mut self, entry: Uuid) {
        // They have their order from their ids.
        let Some(at) = self.places.iter().position(|(id, ..)| *id >= entry) else { return };
        self.pieces.truncate(self.places[at].2);
        self.places.truncate(at);
        self.last = self.places.last().map(|(id, ..)| *id);
        self.draft = Draft::default();
        self.calls.clear();
        self.commands.retain(|_, command| command.in_background);
        let plans = self.pieces.iter().rev().filter_map(|piece| match piece {
            Piece::Call { id, kind: StepKind::Plan, .. } => self.results.get(id).filter(|came| !came.has_failed),
            _ => None,
        });
        self.plan = plans.filter_map(|came| WorkPlan::read(&came.output)).next().map(Arc::new);
    }

    /// The last message of the person that a new answer can be given to.
    pub fn last_question(&self) -> Option<Uuid> {
        self.pieces.iter().rev().find_map(|piece| match piece {
            Piece::Person(said) => said.entry,
            _ => None,
        })
    }

    /// What the assistant did after this message.
    pub fn since(&self, entry: Uuid) -> Since {
        let start = self.places.iter().find(|(id, ..)| *id == entry).map_or(self.pieces.len(), |(_, _, start)| *start);
        let (mut deeds, mut files): (Vec<Uuid>, HashSet<_>) = Default::default();
        for piece in &self.pieces[start..] {
            let (deed, changes, on) = match piece {
                Piece::Call { id, .. } => match self.results.get(id) {
                    Some(came) => (came.deed, &came.changes[..], came.changed_on.as_ref().map(|on| on.device_id)),
                    None => continue,
                },
                Piece::Notice(_, _, effects) => (effects.deed, &[][..], None),
                _ => continue,
            };
            deeds.extend(deed.filter(|deed| !deeds.contains(deed)));
            files.extend(changes.iter().map(|change| (on, change.path.clone())));
        }
        Since { deeds, files: files.len() }
    }

    /// The hub has it, or it did not get there.
    pub fn sent(&mut self, queued: Option<Queued>) {
        if !self.sending.is_empty() {
            self.sending.remove(0);
        }
        // The event that says the same can be earlier or later.
        if let Some(queued) = queued
            && self.last.is_none_or(|last| last < queued.id)
            && self.queued.iter().all(|other| other.id != queued.id)
        {
            self.wait(self.queued.iter().cloned().chain([queued]).collect());
        }
    }

    fn wait(&mut self, queued: Vec<Queued>) {
        let is_busy = matches!(self.conversation.state, ConversationState::Working | ConversationState::Waiting);
        if self.queued.is_empty() && !is_busy {
            self.next = queued.first().map(|queued| queued.id);
        }
        let mut before = std::mem::take(&mut self.waiting);
        let looks =
            queued.iter().map(|one| (one.id, before.remove(&one.id).unwrap_or_else(|| said(&one.content, None))));
        self.waiting = looks.collect();
        self.queued = queued;
    }

    /// Lets the question disappear as soon as it was answered.
    pub fn answered(&mut self, call: Uuid) {
        self.calls.retain(|other| other.id != call);
        self.conversation.state = ConversationState::Working;
    }

    pub fn apply(&mut self, event: AiEvent) -> Effect {
        match event {
            AiEvent::Conversation { conversation } => self.conversation = conversation,
            AiEvent::Queued { queued, .. } => self.wait(queued),
            AiEvent::Replaced { entry, .. } => {
                self.cut(entry);
                self.is_replacing = false;
            }
            AiEvent::Entry { .. } | AiEvent::Thinking { .. } | AiEvent::Text { .. } if self.is_replacing => {
                return Effect::Nothing;
            }
            AiEvent::Entry { entry, .. } => {
                if self.last.is_some_and(|last| entry.id <= last) {
                    return Effect::Nothing;
                }
                if matches!(entry.body, EntryBody::Ai { .. }) {
                    self.draft = Draft::default();
                }
                self.add(entry);
            }
            AiEvent::Thinking { at, text, .. } => return write(&mut self.draft.thinking, at, &text),
            AiEvent::Text { at, text, .. } => return write(&mut self.draft.text, at, &text),
            AiEvent::DraftDropped { .. } => self.draft = Draft::default(),
            // It comes again whenever the call has done something new.
            AiEvent::Call { call } => match self.calls.iter_mut().find(|other| other.id == call.id) {
                Some(known) => *known = call,
                None => self.calls.push(call),
            },
            AiEvent::CallDone { call, result, .. } => {
                self.calls.retain(|other| other.call != call);
                result.into_iter().for_each(|result| self.done(result));
            }
            AiEvent::Command { command } => {
                self.commands.insert(command.call.clone(), Arc::new(command));
            }
            _ => return Effect::Nothing,
        }
        Effect::Changed
    }

    fn add(&mut self, entry: Entry) {
        self.last = Some(entry.id);
        self.places.push((entry.id, entry.created_at, self.pieces.len()));
        match entry.body {
            EntryBody::Person { content } => {
                self.queued.retain(|queued| queued.content != content);
                self.pieces.push(Piece::Person(Said { entry: Some(entry.id), ..said(&content, None) }));
            }
            EntryBody::Notice { text, report, effects } => {
                self.pieces.push(Piece::Notice(text.into(), report.map(Into::into), effects));
            }
            EntryBody::Ai { parts, interrupted, made } => {
                self.pieces.extend(parts.into_iter().filter_map(piece));
                self.pieces.extend(made.map(|made| Piece::Made(made, Some(entry.id))));
                if interrupted {
                    self.pieces.push(Piece::Interrupted);
                }
            }
            result @ EntryBody::Result { .. } => self.done(result),
            EntryBody::Summary { .. } => self.pieces.push(Piece::Shortened),
        }
    }

    /// Takes in what came back from a call. The hub says it as soon as the call is done, and again as an entry when all
    /// calls that the AI made together are.
    fn done(&mut self, result: EntryBody) {
        let EntryBody::Result {
            call,
            output,
            failed,
            pictures,
            changes,
            changed_on,
            ran_on,
            paper,
            sent,
            deed,
            saved,
            record,
        } = result
        else {
            return;
        };
        self.commands.retain(|started_by, command| *started_by != call || command.in_background);
        let is_plan = |piece: &Piece| matches!(piece, Piece::Call { id, kind: StepKind::Plan, .. } if *id == call);
        if !failed && self.pieces.iter().rev().any(is_plan) {
            self.plan = WorkPlan::read(&output).map(Arc::new).or(self.plan.take());
        }
        let pictures = pictures.into_iter().filter_map(Seen::read).collect();
        let (changes, record) = (changes.into(), Arc::new(record));
        let (output, sent, saved) = (output.into(), sent.into(), saved.into());
        let came = Came {
            output,
            has_failed: failed,
            pictures,
            changes,
            changed_on,
            ran_on,
            paper,
            sent,
            deed,
            saved,
            record,
        };
        self.results.insert(call, came);
    }

    /// Everything from top to bottom. Texts are shared, so this is quick for long conversations too.
    pub fn rows(&self) -> Vec<Row> {
        self.dated_rows().0
    }

    /// The rows and when each of them came. What is being written right now is newer than everything else.
    pub fn dated_rows(&self) -> (Vec<Row>, Vec<Timestamp>) {
        let mut rows = Rows::default();
        let mut places = self.places.iter().peekable();
        for (index, piece) in self.pieces.iter().enumerate() {
            rows.date();
            while let Some((_, at, _)) = places.next_if(|(_, _, start)| *start <= index) {
                rows.at = *at;
            }
            match piece {
                Piece::Person(said) => {
                    rows.finish();
                    rows.push(Row::Person(said.clone()));
                }
                Piece::Thought(text) => rows.step(thought(text.clone(), StepState::Done)),
                Piece::Text(text) => rows.answer(text.clone(), false),
                Piece::Call { id, kind, title, input, given, built, shown } => {
                    let (came, state) = match self.results.get(id) {
                        Some(came) => (came.clone(), came.state()),
                        // The question itself is shown instead.
                        None if self.waiting().any(|call| call.call == *id) => continue,
                        // An interrupted call has no result.
                        None if self.conversation.state == ConversationState::Idle => {
                            (Came::default(), StepState::Done)
                        }
                        None => (Came::default(), StepState::Running),
                    };
                    // Why it isn't there yet.
                    let runs = self.calls.iter().find(|call| call.call == *id).filter(|_| state == StepState::Running);
                    let record = match runs {
                        Some(call) => Arc::new(call.record.clone()),
                        None if state == StepState::Running => self.records.get(id).cloned().unwrap_or_default(),
                        None => came.record,
                    };
                    // What models did inside of a step is a part of what the answer took.
                    rows.turn.made.extend(record.requests().cloned());
                    rows.turn.took += record.milliseconds.unwrap_or_default();
                    rows.look_up(&record);
                    rows.turn.sent.extend(came.sent.iter().cloned());
                    rows.turn.deeds.extend(came.deed.filter(|deed| !rows.turn.deeds.contains(deed)));
                    came.saved.iter().cloned().for_each(|one| one.add_to(&mut rows.saved));
                    let title = record.title.as_ref().map_or_else(|| title.clone(), |title| title.clone().into());
                    let title = match &record.about {
                        Some(about) => format!("{title}: {about}").into(),
                        None => title,
                    };
                    let step = Step {
                        kind: *kind,
                        title,
                        state,
                        call: id.clone().into(),
                        input: input.clone(),
                        given: given.clone(),
                        output: came.output,
                        pictures: came.pictures,
                        changes: came.changes,
                        changed_on: came.changed_on,
                        runs_on: came.ran_on.or_else(|| runs?.runs_on.clone()),
                        command: self.commands.get(id).cloned(),
                        sent: came.sent,
                        saved: came.saved,
                        record,
                        began: runs.and_then(|call| call.began_at),
                    };
                    if state == StepState::Done
                        && self.results.contains_key(id)
                        && let Some(shown) = shown
                    {
                        rows.turn.steps.push(step);
                        rows.push(Row::Piece(shown.clone()));
                        continue;
                    }
                    if let Some(paper) = came.paper {
                        rows.turn.steps.push(step);
                        rows.push(Row::Letter { call: id.clone().into(), paper });
                        continue;
                    }
                    if state == StepState::Done
                        && let Some(built) = built
                    {
                        rows.built(built);
                    }
                    rows.step(step);
                }
                Piece::Made(made, wrote) => {
                    rows.turn.made.push(made.clone());
                    rows.turn.took += made.milliseconds;
                    rows.turn.last = *wrote;
                }
                Piece::Notice(text, Some(report), Effects { sent, deed, saved }) => {
                    rows.finish();
                    // The rest of what happens by itself are commands on somebody's computer.
                    let kind = match () {
                        () if text.starts_with("Task “") => StepKind::Time,
                        () if text.starts_with("Helper “") => StepKind::Helper,
                        () if text.starts_with("New email from ") => StepKind::Mail,
                        () if text.starts_with("Message from “") => StepKind::Chats,
                        () if text.starts_with("The plan ") => StepKind::Plan,
                        () if text.ends_with("changes undone") || text.starts_with("Changes ") => StepKind::Undo,
                        () => StepKind::Computer,
                    };
                    // What a helper did belongs to the answer that is based on its report.
                    rows.turn.sent.extend(sent.iter().cloned());
                    rows.turn.deeds.extend(deed);
                    saved.iter().cloned().for_each(|one| one.add_to(&mut rows.saved));
                    rows.step(Step {
                        kind,
                        title: text.clone(),
                        output: report.clone(),
                        sent: sent.clone().into(),
                        saved: saved.clone().into(),
                        ..Step::default()
                    });
                    // Why it does something is not a part of what it does.
                    rows.has_begun = matches!(kind, StepKind::Time | StepKind::Mail);
                }
                Piece::Notice(text, None, _) => {
                    rows.finish();
                    rows.push(Row::Notice(text.clone()));
                }
                Piece::Interrupted => rows.push(Row::Interrupted),
                Piece::Shortened => rows.push(Row::Shortened),
            }
        }
        rows.date();
        let last = rows.at;
        // It thinks since the last step came back, and that is no row of its own.
        let since = self.places.last().map(|(_, at, _)| *at);
        if !self.draft.thinking.trim().is_empty() {
            let state = if self.draft.text.is_empty() { StepState::Running } else { StepState::Done };
            let thinks = thought(self.draft.thinking.trim().to_owned().into(), state);
            rows.step(Step { began: since.filter(|_| state == StepState::Running), ..thinks });
        }
        if !self.draft.text.trim().is_empty() {
            rows.date();
            rows.at = Timestamp::MAX;
            rows.answer(self.draft.text.clone().into(), true);
            rows.date();
            rows.at = last;
        }
        // With a message that begins something new, what was before is done, even if the hub is already at work on it. While
        // that message is still on its way to the hub, nothing is at work.
        let is_busy = matches!(self.conversation.state, ConversationState::Working | ConversationState::Waiting);
        if self.begins() || !is_busy {
            rows.finish();
        }
        // Nobody should have to wait for the end to see what is saved already. A question or what they say next is below it.
        let is_last = self.waiting().next().is_none() && self.queued.is_empty() && self.sending.is_empty();
        if !is_last {
            rows.show_saved();
        }
        rows.date();
        for call in self.waiting() {
            rows.at = made_at(call.id).unwrap_or(rows.at);
            rows.push(Row::Wait(call.clone()));
            rows.date();
        }
        for queued in &self.queued {
            rows.at = made_at(queued.id).unwrap_or(rows.at);
            let waits = Some(queued.id).filter(|id| self.next != Some(*id));
            let said = self.waiting.get(&queued.id).cloned();
            rows.push(Row::Person(Said { queued: waits, ..said.unwrap_or_default() }));
            rows.date();
        }
        for sending in &self.sending {
            rows.at = Timestamp::MAX;
            rows.push(Row::Person(sending.clone()));
            rows.date();
        }
        // There is always a sign that something goes on, and always in the same line.
        if self.is_working() && self.draft.text.trim().is_empty() && !rows.shows_work() {
            match rows.all.last() {
                Some(Row::Work { .. }) => {
                    rows.step(Step { began: since, ..thought(Arc::default(), StepState::Running) });
                }
                // It is probably done, and the hub says so in a moment.
                Some(Row::Answer { .. } | Row::Piece(_) | Row::Letter { .. }) if self.draft == Draft::default() => {}
                _ => rows.push(Row::Beginning),
            }
        }
        if is_last {
            rows.show_saved();
        }
        if let Some(problem) = &self.conversation.problem {
            rows.push(Row::Problem(problem.clone().into()));
        }
        rows.date();
        (rows.all, rows.dates)
    }

    /// The row that shows what was said in an entry.
    pub fn row_of(&self, entry: Uuid) -> Option<usize> {
        let (_, _, start) = self.places.iter().find(|(id, ..)| *id == entry)?;
        // Each of these pieces is exactly one row.
        let is_said = |piece: &&Piece| matches!(piece, Piece::Person(_) | Piece::Text(_));
        let before = self.pieces[..*start].iter().filter(is_said).count();
        let rows = self.rows().into_iter().enumerate();
        let mut said = rows.filter(|(_, row)| matches!(row, Row::Person(_) | Row::Answer { .. }));
        said.nth(before).map(|(index, _)| index)
    }

    fn waiting(&self) -> impl Iterator<Item = &Call> {
        let is_for_people = |waits_for: &WaitsFor| match waits_for {
            WaitsFor::Approval { .. }
            | WaitsFor::Question { .. }
            | WaitsFor::WhoSees { .. }
            | WaitsFor::Folder { .. }
            | WaitsFor::Preview { .. }
            | WaitsFor::TakeOver { .. }
            | WaitsFor::Form { .. }
            | WaitsFor::Connect { .. }
            | WaitsFor::SignIn(_) => true,
            WaitsFor::Computer { .. } => false,
        };
        self.calls.iter().filter(move |call| call.waits_for.as_ref().is_some_and(is_for_people))
    }
}

/// What the icon of the assistant shows while somebody has written so many letters to it. An answer goes first.
pub fn listening((doing, letters): (Doing, usize), written: usize) -> (Doing, usize) {
    match doing {
        Doing::Nothing | Doing::Listening if written > 0 => (Doing::Listening, written),
        _ => (doing, letters),
    }
}

/// Adds a part of the draft that comes after the first `at` bytes.
fn write(draft: &mut String, at: usize, text: &str) -> Effect {
    if at > draft.len() {
        return Effect::Stale;
    }
    match text.get(draft.len() - at..) {
        Some(new) if !new.is_empty() => {
            draft.push_str(new);
            Effect::Changed
        }
        _ => Effect::Nothing,
    }
}

#[derive(Default)]
struct Rows {
    all: Vec<Row>,
    answers: usize,
    works: usize,
    /// The next step gets a row of its own.
    has_begun: bool,
    /// They wait for the end of the answer, which is where people look for what they got.
    built: Vec<Built>,
    /// What the AI did since somebody said something, and how often that happened.
    turn: Turn,
    /// The steps since then that did something to files.
    did: Vec<Step>,
    /// What it saved since then, each thing once.
    saved: Vec<Saved>,
    has_answered: bool,
    /// What it said since then, and the pages that it saw, with whether it used each of them for certain.
    said: String,
    pages: Vec<(WebPage, bool)>,
    turns: usize,
    /// When what comes next was said, and when the rows before it were.
    at: Timestamp,
    dates: Vec<Timestamp>,
}

impl Rows {
    /// Everything since the last time came at the same moment. Nothing is older than what stands above it.
    fn date(&mut self) {
        let at = self.dates.last().map_or(self.at, |last| self.at.max(*last));
        self.dates.resize(self.all.len(), at);
    }

    fn built(&mut self, built: &Built) {
        // Often the AI improves one a few times before it is done.
        match self.built.iter_mut().find(|before| before.name == built.name) {
            Some(before) => before.is_changed &= built.is_changed,
            None => self.built.push(built.clone()),
        }
    }

    /// Nobody else said anything until here.
    fn finish(&mut self) {
        // It belongs to what was said last, not to what comes now.
        let at = self.dates.last().copied().unwrap_or(self.at);
        self.all.extend(self.built.drain(..).map(Row::Built));
        let did = std::mem::take(&mut self.did);
        for changed in Changed::on_each(&did) {
            self.push(Row::Changed { number: self.turns, changed: Arc::new(changed) });
        }
        self.show_saved();
        self.saved.clear();
        let mut turn = std::mem::take(&mut self.turn);
        let (said, pages) = (std::mem::take(&mut self.said), std::mem::take(&mut self.pages));
        let used = pages.into_iter().filter(|(page, is_used)| *is_used || said.contains(&page.address));
        turn.sources = used.map(|(page, _)| page).collect();
        if std::mem::take(&mut self.has_answered) || !turn.steps.is_empty() || !turn.made.is_empty() {
            self.push(Row::Foot { number: self.turns, turn: Arc::new(turn) });
            self.turns += 1;
        }
        self.dates.resize(self.all.len(), at);
    }

    /// What it saved so far. It may still be at work.
    fn show_saved(&mut self) {
        if !self.saved.is_empty() {
            self.push(Row::Saved { number: self.turns, saved: self.saved.clone().into() });
        }
    }

    fn push(&mut self, row: Row) {
        self.all.push(row);
    }

    /// An answer is based on the pages that were quoted for it or opened. What a search only found may be about something
    /// else, unless the answer leads there.
    fn look_up(&mut self, record: &Record) {
        let opened = record.acts.iter().filter_map(|act| match &act.did {
            Did::Opened { page, .. } | Did::Used { page, .. } if act.problem.is_none() => Some(&page.address),
            _ => None,
        });
        let opened: Vec<&String> = opened.collect();
        for page in record.pages() {
            let is_used = !page.quotes.is_empty() || opened.contains(&&page.address);
            match self.pages.iter_mut().find(|(known, _)| known.address == page.address) {
                Some((_, known)) => *known |= is_used,
                None => self.pages.push((page, is_used)),
            }
        }
    }

    fn answer(&mut self, text: Arc<str>, is_writing: bool) {
        self.has_answered = true;
        self.said.push_str(&text);
        self.all.push(Row::Answer { number: self.answers, text, is_writing });
        self.answers += 1;
    }

    fn step(&mut self, step: Step) {
        if !step.changes.is_empty() {
            self.did.push(step.clone());
        }
        if !std::mem::take(&mut self.has_begun)
            && let Some(Row::Work { steps, .. }) = self.all.last_mut()
        {
            steps.push(step);
            return;
        }
        self.all.push(Row::Work { number: self.works, steps: vec![step] });
        self.works += 1;
    }

    /// Whether the last row already says that something is going on.
    fn shows_work(&self) -> bool {
        matches!(self.all.last(), Some(Row::Work { steps, .. }) if steps.iter().any(|s| s.state == StepState::Running))
    }
}

/// The hub makes ids that begin with the time.
fn made_at(id: Uuid) -> Option<Timestamp> {
    let (seconds, nanoseconds) = id.get_timestamp()?.to_unix();
    Timestamp::new(seconds.try_into().ok()?, nanoseconds.try_into().ok()?).ok()
}

pub fn said(content: &[Content], queued: Option<Uuid>) -> Said {
    let texts: Vec<&str> = content
        .iter()
        .filter_map(|c| if let Content::Text { text } = c { Some(text.as_str()) } else { None })
        .collect();
    let files = content.iter().filter_map(|content| match content {
        Content::File { id, name } => Some((*id, name.clone().into())),
        _ => None,
    });
    let files: Arc<[_]> = files.collect();
    let pictures = content.iter().filter_map(|content| match content {
        Content::Image { media_type, data } => Shot::read(media_type, data),
        _ => None,
    });
    let text = texts.join("\n\n").into();
    Said { text, pictures: pictures.collect(), files, queued, is_sending: false, entry: None }
}

fn piece(part: AiPart) -> Option<Piece> {
    let text = |text: String| (!text.trim().is_empty()).then(|| Arc::from(text.trim()));
    match part {
        AiPart::Thinking { text: thoughts } => text(thoughts).map(Piece::Thought),
        AiPart::Text { text: words } => text(words).map(Piece::Text),
        AiPart::Provider { title } => Some(Piece::Call {
            id: String::new(),
            kind: StepKind::Web,
            title: title.into(),
            input: Arc::default(),
            given: Arc::default(),
            built: None,
            shown: None,
        }),
        AiPart::Call { id, name, title, input } => {
            let built = Built::of(&name, &input);
            let shown = Shown::of(&name, &id, &input);
            let (kind, short) = (StepKind::of(&name, &input), readable(&input).into());
            Some(Piece::Call { id, kind, title: title.into(), input: short, given: Arc::new(input), built, shown })
        }
    }
}

/// What a thought is called if nobody knows what it is about.
const THINKING: &str = "Thinking";

fn thought(text: Arc<str>, state: StepState) -> Step {
    // Some models only give short titles, which say more than that they think.
    let is_title = !text.is_empty() && !text.contains('\n') && text.chars().count() <= 80;
    Step {
        kind: StepKind::Thinking,
        title: if is_title { text.clone() } else { THINKING.into() },
        state,
        output: text,
        ..Step::default()
    }
}

/// What a tool was given, the way a person would write it down: one line for each value, and programs as they are.
fn readable(input: &Value) -> String {
    let Value::Object(fields) = input else { return String::new() };
    let lines = fields.iter().filter_map(|(name, value)| {
        let value = match value {
            Value::String(text) => text.clone(),
            Value::Array(items) if items.iter().all(Value::is_string) => {
                items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")
            }
            Value::Null => return None,
            other => other.to_string(),
        };
        Some(if value.contains('\n') || value.len() > 60 { value } else { format!("{name}: {value}") })
    });
    lines.collect::<Vec<_>>().join("\n")
}

impl StepKind {
    fn of(tool: &str, input: &Value) -> Self {
        Self::named(tool, input["what"][0].as_str().unwrap_or_default())
    }

    /// Of a step with this tool, which opened `place` if it opens something.
    pub fn named(tool: &str, place: &str) -> Self {
        match tool {
            "open" => Self::of_place(place),
            "agenda" | "save_event" | "delete_event" | "use_calendars" => Self::Calendar,
            "describe_data" | "query" | "change_data" | "run_script" => Self::Data,
            "search_web" => Self::Web,
            "browser_open" | "browser_use" | "browser_look" | "browser_confirm" | "browser_take_over"
            | "browser_sites" | "visit_site" => Self::Browser,
            "search" => Self::Search,
            "write_page" | "leave_out" | "save_field" | "remember" | "forget" | "use_people" | "use_groups"
            | "use_history" => Self::Knowledge,
            "create_schedule" | "change_schedule" | "notify" => Self::Time,
            "open_screen" | "save_screen" | "remove_screen" | "save_element" | "preview_design" => Self::Screen,
            "show" => Self::Showing,
            "delegate" | "tell" | "ask_home" | "ask_person" | "ask_who_sees" => Self::Helper,
            "send_message" => Self::Chats,
            "change_files" | "arrange_photos" | "keep_file" | "read_letter" | "use_letters" | "use_photos" => {
                Self::Files
            }
            "find_places" | "whereabouts" | "use_places" => Self::Places,
            "use_devices" | "use_house" | "use_rooms" | "use_electricity" => Self::Devices,
            "look_at_plugins" | "save_plugin" | "use_plugin" => Self::Plugins,
            "save_project" => Self::Projects,
            PLAN => Self::Plan,
            "use_to_dos" => Self::ToDos,
            "answer_invitation" | "unsubscribe" | "set_automatic_reply" => Self::Mail,
            _ if tool.contains("mail") => Self::Mail,
            _ if tool.contains("file") || tool.contains("command") => Self::Computer,
            _ => Self::Other,
        }
    }

    /// Of a step that opens something, by where that is. Its id alone tells nothing.
    fn of_place(what: &str) -> Self {
        match what.split('/').next().unwrap_or_default() {
            "http:" | "https:" => Self::Web,
            "mail" => Self::Mail,
            "chats" => Self::Chats,
            "tasks" => Self::Time,
            "projects" => Self::Projects,
            _ => Self::Files,
        }
    }

    /// What went into such a step, in the words that people know from other apps.
    pub fn input_name(self) -> &'static str {
        if self == Self::Data { "Query" } else { "Input" }
    }

    /// What came out of it.
    pub fn output_name(self) -> &'static str {
        if self == Self::Data { "Result" } else { "Output" }
    }
}

/// Whether the AI uses its browser right now, or thinks about what to do there next.
pub fn is_browsing(steps: &[Step]) -> bool {
    let last = steps.iter().rev().find(|step| step.kind != StepKind::Thinking);
    last.is_some_and(|step| step.kind == StepKind::Browser) && steps.iter().any(|step| step.state == StepState::Running)
}

/// The command that the AI waits for right now.
pub fn awaited(steps: &[Step]) -> Option<Arc<RunningCommand>> {
    let is_live = |command: &&Arc<RunningCommand>| command.state == CommandState::Running && !command.in_background;
    let steps = steps.iter().rev().filter(|step| step.state == StepState::Running);
    steps.filter_map(|step| step.command.as_ref()).find(is_live).cloned()
}

/// The conversation that an event is about, if it is about what goes on in one.
pub fn conversation_of(event: &AiEvent) -> Option<Uuid> {
    match event {
        AiEvent::Conversation { conversation } => Some(conversation.id),
        AiEvent::Queued { conversation, .. }
        | AiEvent::Entry { conversation, .. }
        | AiEvent::Replaced { conversation, .. }
        | AiEvent::Thinking { conversation, .. }
        | AiEvent::Text { conversation, .. }
        | AiEvent::DraftDropped { conversation }
        | AiEvent::CallDone { conversation, .. } => Some(*conversation),
        AiEvent::Call { call } => Some(call.conversation),
        AiEvent::Command { command } => Some(command.conversation),
        _ => None,
    }
}

/// Something to look at, which people want to open, unlike the code of a program.
pub fn is_result(path: &str) -> bool {
    const RESULTS: [&str; 11] = ["html", "htm", "pdf", "docx", "xlsx", "pptx", "odt", "ods", "svg", "mp3", "wav"];
    is_for_photos(path) || ends_with(path, &RESULTS)
}

/// What the hub shows in Photos.
pub fn is_for_photos(path: &str) -> bool {
    ends_with(path, &["png", "jpg", "jpeg", "gif", "webp", "mp4", "mov"])
}

fn ends_with(path: &str, endings: &[&str]) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ending)| endings.iter().any(|one| ending.eq_ignore_ascii_case(one)))
}
