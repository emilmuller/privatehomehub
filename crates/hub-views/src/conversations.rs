//! All chats with the assistant: which there are, what is new in them, and which deserve a look. One of them is in
//! [`conversation`](crate::conversation).

use std::collections::HashSet;

use hub_protocol::{
    ai::{Autonomy, Conversation, ConversationKind, ConversationState, Freedom, Notification},
    changes::Change,
    projects::Project,
};
use hub_words::many;
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

/// Somebody who has read something may want to see it once more for so long.
const LATELY: SignedDuration = SignedDuration::from_hours(12);

/// Until it gets a name.
pub const NEW_CHAT: &str = "New chat";

/// Everything that an app knows about them.
#[derive(Debug, Clone, Copy)]
pub struct Conversations<'a> {
    /// Newest first, with those that are not for people to see.
    pub all: &'a [Conversation],
    pub projects: &'a [Project],
    /// What the assistant said by itself, newest first.
    pub news: &'a [Notification],
    /// Those that have something to read since somebody looked at them the last time.
    pub unseen: &'a HashSet<Uuid>,
}

impl<'a> Conversations<'a> {
    pub fn get(&self, id: Uuid) -> Option<&'a Conversation> {
        self.all.iter().find(|one| one.id == id)
    }

    /// `None` until it has a name.
    pub fn title_of(&self, id: Uuid) -> Option<&'a str> {
        Some(self.get(id)?.title.trim()).filter(|title| !title.is_empty())
    }

    /// What people can find again, newest first: the chats, and the tasks that had something to say. What came in is with
    /// the other things of its kind, such as mail, so it is only here as long as it waits for an answer.
    pub fn chats(self) -> impl Iterator<Item = &'a Conversation> + Clone {
        self.all.iter().filter(move |one| !one.archived && self.is_chat(one))
    }

    pub fn archived(self) -> impl Iterator<Item = &'a Conversation> {
        self.all.iter().filter(move |one| one.archived && self.is_chat(one))
    }

    fn is_chat(&self, one: &Conversation) -> bool {
        let has_spoken = || self.news.iter().any(|news| news.conversation == Some(one.id) && news.about.is_none());
        match one.kind {
            ConversationKind::Chat => true,
            ConversationKind::Task => one.asks.is_some() || has_spoken(),
            _ => false,
        }
    }

    pub fn project(&self, id: Uuid) -> Option<&'a Project> {
        self.projects.iter().find(|project| project.id == id)
    }

    /// The project of a chat, if it is in one that people can still open.
    pub fn project_of(&self, chat: &Conversation) -> Option<&'a Project> {
        self.project(chat.project?)
    }

    pub fn of_project(self, project: Uuid) -> impl Iterator<Item = &'a Conversation> {
        self.chats().filter(move |chat| chat.project == Some(project))
    }

    /// Those that no project lists.
    pub fn of_no_project(self) -> impl Iterator<Item = &'a Conversation> {
        self.chats().filter(move |chat| self.project_of(chat).is_none_or(|project| project.archived))
    }

    /// Whether there is something in it that nobody has read, or a question.
    pub fn is_new(&self, chat: &Conversation) -> bool {
        let tells = |news: &Notification| !news.read && news.conversation == Some(chat.id);
        self.unseen.contains(&chat.id) || self.news.iter().any(tells)
    }

    /// The conversation that most deserves a look: one with a question, or else one the assistant is working on.
    pub fn at_hand(&self) -> Option<&'a Conversation> {
        // What it noticed by itself stands between everything else that people may look at when they like.
        let is_quiet = |kind| matches!(kind, ConversationKind::Helper | ConversationKind::Idea);
        let all = self.all.iter().filter(|other| !other.archived && !is_quiet(other.kind));
        let first = |state| all.clone().find(|one| one.state == state);
        first(ConversationState::Waiting).or_else(|| first(ConversationState::Working))
    }

    /// In how many of them something goes on. A chat and its helpers are one.
    pub fn at_work(self) -> usize {
        let is_busy = |one: &&Conversation| {
            matches!(one.state, ConversationState::Working | ConversationState::Waiting) && !one.archived
        };
        let whole = |one: &Conversation| match one.kind {
            ConversationKind::Helper => one.parent.unwrap_or(one.id),
            _ => one.id,
        };
        self.all.iter().filter(is_busy).map(whole).collect::<HashSet<_>>().len()
    }

    /// The chats with a question or an answer that nobody has seen, newest first.
    pub fn waiting(self) -> impl Iterator<Item = &'a Conversation> {
        self.all.iter().filter(move |chat| {
            let asks = chat.state == ConversationState::Waiting;
            chat.kind == ConversationKind::Chat && !chat.archived && (asks || self.unseen.contains(&chat.id))
        })
    }

    /// What the assistant said by itself lately, for whoever begins something new.
    pub fn latest_news(&self, now: Timestamp) -> impl Iterator<Item = &'a Notification> + use<'a> {
        const MOST: usize = 5;
        let since = now - LATELY;
        self.news.iter().filter(move |news| !news.repeats && (!news.read || news.created_at > since)).take(MOST)
    }

    /// What a notification says to whoever may only know that something is there. Everybody should know that the
    /// assistant can't go on without them.
    pub fn what_is_new_in(&self, chat: Option<Uuid>) -> &'static str {
        let chat = chat.and_then(|id| self.get(id));
        let asks = chat.is_some_and(|chat| chat.state == ConversationState::Waiting);
        if asks { "New question" } else { "New message" }
    }

    /// Those whose name has all of the [`words`], also when they were put away.
    pub fn named<'w>(self, words: &'w [String]) -> impl Iterator<Item = &'a Conversation> + use<'a, 'w> {
        let is_shown = |chat: &&Conversation| matches!(chat.kind, ConversationKind::Chat | ConversationKind::Task);
        self.all.iter().filter(is_shown).filter(|chat| has(&chat.title, words))
    }

    pub fn projects_named<'w>(self, words: &'w [String]) -> impl Iterator<Item = &'a Project> + use<'a, 'w> {
        self.projects.iter().filter(|project| has(&project.name, words))
    }
}

/// What somebody looks for, for [`Conversations::named`].
pub fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_lowercase).collect()
}

fn has(name: &str, words: &[String]) -> bool {
    let name = name.to_lowercase();
    !words.is_empty() && words.iter().all(|word| name.contains(word))
}

pub fn title(title: &str) -> &str {
    match title.trim() {
        "" => NEW_CHAT,
        title => title,
    }
}

/// Puts one that the hub tells about where it belongs by its time. Returns whether the assistant has just finished
/// something in a chat, or has a question there.
pub fn put(all: &mut Vec<Conversation>, conversation: Conversation) -> bool {
    let before = all.iter().position(|other| other.id == conversation.id).map(|at| all.remove(at).state);
    let is_done = before == Some(ConversationState::Working)
        && conversation.state != ConversationState::Working
        && conversation.kind == ConversationKind::Chat;
    let place = all.partition_point(|other| other.updated_at > conversation.updated_at);
    all.insert(place, conversation);
    is_done
}

/// How all that the assistant changed for an answer goes back, or is done again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WayBack {
    /// In this order, because an earlier change may be about the same things.
    pub changes: Vec<Uuid>,
    /// Everything is undone, so it only can be done again.
    pub is_undone: bool,
    /// Such as `Undo 3 changes`.
    pub words: String,
}

impl WayBack {
    /// `changes` come with the last one first. Nothing if none of them can go back.
    pub fn of(changes: &[Change]) -> Option<Self> {
        let changes = changes.iter().filter(|change| change.can_undo);
        let (undone, done): (Vec<_>, Vec<_>) = changes.partition(|change| change.undone.is_some());
        let is_undone = done.is_empty();
        let changes = if is_undone { undone } else { done };
        let does = if is_undone { "Redo" } else { "Undo" };
        let words = match changes.iter().map(|change| change.things.len() + change.more).sum() {
            0 => return None,
            1 => does.into(),
            count => format!("{does} {}", many(count, "change", "changes")),
        };
        Some(Self { changes: changes.iter().map(|change| change.id).collect(), is_undone, words })
    }
}

/// How freely the assistant works in a folder of a computer, from the least on.
pub const FREEDOMS: [Freedom; 4] = [Freedom::Look, Freedom::Ask, Freedom::Files, Freedom::Everything];

/// What that is called, in the words that say how much it does everywhere else, and what it means. In a sandbox, a command can do no more than change files, so it needs no
/// question of its own there.
pub fn freedom_in_words(freedom: Freedom, has_sandbox: bool) -> (&'static str, &'static str) {
    match freedom {
        Freedom::Look => ("Read only", "Reads files and makes a plan, but changes nothing"),
        Freedom::Ask => (Autonomy::Suggests.name(), "Asks before each change and each command"),
        Freedom::Files if has_sandbox => {
            (Autonomy::HelpsOut.name(), "Edits files and runs commands in a sandbox, asks if it needs more access")
        }
        Freedom::Files => (Autonomy::HelpsOut.name(), "Edits files without asking, asks before running commands"),
        Freedom::Everything if has_sandbox => {
            (Autonomy::WorksFreely.name(), "Runs commands without a sandbox, asks before leaving this folder")
        }
        Freedom::Everything => {
            (Autonomy::WorksFreely.name(), "Edits files and runs commands, asks before leaving this folder")
        }
    }
}

/// Such as `Xcode 26.2, swift, git`: those of the programs on a computer that say what it is good for.
pub fn programs_in_short(programs: &[String]) -> String {
    const TELLING: [&str; 14] = [
        "swift", "flutter", "adb", "node", "bun", "python3", "cargo", "go", "java", "dotnet", "docker", "godot",
        "blender", "git",
    ];
    let is_telling = |program: &&String| program.starts_with("Xcode") || TELLING.contains(&program.as_str());
    programs.iter().filter(is_telling).cloned().collect::<Vec<_>>().join(", ")
}

/// What people call the system of a computer.
pub fn system_name(platform: &str) -> &str {
    match platform {
        "windows" => "Windows",
        "macos" => "Mac",
        "linux" => "Linux",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::Audience;

    use super::*;

    fn chat(number: u128, minute: i64, state: ConversationState) -> Conversation {
        let at = Timestamp::from_second(minute * 60).unwrap();
        Conversation {
            id: Uuid::from_u128(number),
            title: format!("Chat {number}"),
            kind: ConversationKind::Chat,
            parent: None,
            task: None,
            calls: vec![],
            state,
            problem: None,
            asks: None,
            model: None,
            effort: None,
            project: None,
            computer: None,
            also_on: vec![],
            archived: false,
            created_at: at,
            updated_at: at,
        }
    }

    fn numbers<'a>(chats: impl Iterator<Item = &'a Conversation>) -> Vec<u128> {
        chats.map(|chat| chat.id.as_u128()).collect()
    }

    #[test]
    fn a_chat_that_goes_on_comes_first_and_is_new_once_it_is_done() {
        use ConversationState::{Idle, Waiting, Working};
        let mut all = vec![chat(1, 5, Idle), chat(2, 3, Idle)];
        assert!(!put(&mut all, chat(2, 6, Working)), "it has only begun");
        assert_eq!(numbers(all.iter()), [2, 1]);
        assert!(put(&mut all, chat(2, 7, Idle)));
        assert!(!put(&mut all, chat(2, 8, Idle)), "nothing new was said");
        put(&mut all, chat(2, 9, Working));
        let helper = Conversation { kind: ConversationKind::Helper, ..chat(3, 9, Working) };
        put(&mut all, helper.clone());
        assert!(!put(&mut all, Conversation { state: Idle, ..helper }), "nobody reads what a helper says");
        assert!(put(&mut all, chat(2, 10, Waiting)));

        let (news, unseen) = (vec![], HashSet::from([Uuid::from_u128(1)]));
        let lists = Conversations { all: &all, projects: &[], news: &news, unseen: &unseen };
        assert_eq!(numbers(lists.chats()), [2, 1], "without the helper");
        assert_eq!(numbers(lists.waiting()), [2, 1], "one asks something, and one has something to read");
        assert_eq!(lists.at_hand().unwrap().id.as_u128(), 2);
        assert_eq!(lists.what_is_new_in(Some(Uuid::from_u128(2))), "New question");
        assert!(lists.is_new(&all[2]) && !lists.is_new(&all[0]));
        assert_eq!(numbers(lists.named(&words("CHAT 1"))), [1]);
        assert_eq!(numbers(lists.named(&words(" "))), [0u128; 0]);
    }

    #[test]
    fn a_chat_in_an_archived_project_is_still_there() {
        let project = |number: u128, archived| Project {
            id: Uuid::from_u128(number),
            name: "Garden".into(),
            archived,
            icon: String::new(),
            audience: Audience::Private,
            made_by: None,
            computer: None,
            also_on: vec![],
            created_at: Timestamp::UNIX_EPOCH,
        };
        let projects = [project(8, false), project(9, true)];
        let within = |number, project| Conversation {
            project: Some(Uuid::from_u128(project)),
            ..chat(number, 1, ConversationState::Idle)
        };
        let all = [within(1, 8), within(2, 9), within(3, 7), chat(4, 1, ConversationState::Idle)];
        let unseen = HashSet::new();
        let lists = Conversations { all: &all, projects: &projects, news: &[], unseen: &unseen };
        assert_eq!(numbers(lists.of_no_project()), [2, 3, 4]);
        assert_eq!(numbers(lists.of_project(Uuid::from_u128(8))), [1]);
        assert_eq!(title(" "), NEW_CHAT);
        assert_eq!(lists.title_of(Uuid::from_u128(4)), Some("Chat 4"));
    }
}
