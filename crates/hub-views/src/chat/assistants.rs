//! The assistants in a chat. Every home with people in it can have its own there, and all of these homes have to agree.

use hub_messenger::{Address, AiModels, Body, ChatView, HomeAi, HomeView, MemberRole, MemberView};
use hub_protocol::{HubKey, ai::AiChoice, chats::Contact};
use hub_words::{and, listed};

use super::first_name;
use crate::{conversation::made::name_of as name_of_model, models::where_it_goes};

/// What an assistant is until its home gives it a name.
const ASSISTANT: &str = "Assistant";

/// What all of them have in common in a chat with people from several homes.
pub const BETWEEN_HOMES: &str = "An assistant reads new messages on its home's hub, using the AI service that home has \
     chosen, and replies when it can help. With several homes in a chat, it only knows what's said here, not what's in \
     anyone's calendar, mail or files. Anyone can remove it.";

const WITH_IT: &str = "It can read this chat on your hub, replies when it can help, and remembers what's worth keeping \
     for the people in it. Everyone can see and delete what it remembers. If someone has something to do, it goes on \
     their own list in To-do, where only they can see it.";
const WITH_IT_IN_A_GROUP: &str = "It can read this chat on your hub, and replies when it can help. It can use and add \
     to the group's events, files and wiki pages, and remembers what's worth keeping. Everyone in the group can see and \
     delete what it remembers. If someone has something to do, it goes on their own list in To-do, where only they can \
     see it.";
const WITHOUT_IT: &str = "Only the people in the chat can read the messages.";

/// Whose assistant it is, for whoever looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose<'a> {
    /// Everybody in the chat lives here, so there is no other.
    Ours,
    /// Of this home, in a chat with others.
    Mine,
    /// Of the home with this name.
    Of(&'a str),
}

impl<'a> Whose<'a> {
    /// `home` is another home.
    pub fn new(home: Option<&'a str>, chat: &ChatView) -> Self {
        match home {
            Some(home) => Self::Of(home),
            None if chat.homes.len() < 2 => Self::Ours,
            None => Self::Mine,
        }
    }

    /// In a chat with several homes.
    fn in_company(home: &'a HomeView) -> Self {
        elsewhere(home).map_or(Self::Mine, Self::Of)
    }
}

/// The assistant of one home, in a chat with several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assistant {
    pub home: HubKey,
    /// What its home is called, if it is another one.
    pub elsewhere: Option<String>,
    /// Over its line, with its home.
    pub label: String,
    /// What the switch says that lets it in, for those who can't see it.
    pub include: String,
    pub is_included: bool,
    /// What it does in this chat, or whom it waits for.
    pub words: String,
    /// Whether it waits for whoever looks. Then there are two buttons instead of the switch.
    pub asks_me: bool,
}

/// An assistant that waits for a yes from this home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub home: HubKey,
    /// What its home is called, if it is another one.
    pub elsewhere: Option<String>,
    pub title: String,
    /// What a yes means for this home.
    pub words: String,
    /// Who can change it later, and who else has to agree.
    pub more: String,
}

/// For the middle of a sentence: “the assistant”, “your assistant”, “the assistant from The Hansens”, or its name.
pub fn called(name: &str, whose: Whose) -> String {
    let name = Some(name).filter(|name| *name != ASSISTANT && !name.is_empty());
    match (name, whose) {
        (None, Whose::Ours) => "the assistant".into(),
        (None, Whose::Mine) => "your assistant".into(),
        (Some(name), Whose::Ours | Whose::Mine) => name.into(),
        (name, Whose::Of(home)) => format!("{} from {home}", name.unwrap_or("the assistant")),
    }
}

/// Over what it says: “Assistant”, or “Assistant · The Hansens” for that of another home.
pub fn label(name: &str, home: Option<&str>) -> String {
    let name = if name.is_empty() { ASSISTANT } else { name };
    home.map_or_else(|| name.to_owned(), |home| format!("{name} · {home}"))
}

fn each_called(chat: &ChatView) -> impl Iterator<Item = String> {
    chat.ais().map(|ai| called(&ai.name, Whose::new(ai.home.as_deref(), chat)))
}

/// Everybody who can read a chat besides the people in it, such as “your assistant and Hubert from The Hansens”.
pub fn all_called(chat: &ChatView) -> String {
    listed(each_called(chat))
}

/// Everybody who can read a chat.
pub fn readers(chat: &ChatView) -> String {
    listed(std::iter::once("the people in this chat".to_owned()).chain(each_called(chat)))
}

/// What it means that the assistant of the only home in a chat is there or not. `of_a_group` is for the chat of a group
/// at home.
pub fn about_assistant(is_there: bool, of_a_group: bool) -> &'static str {
    match (is_there, of_a_group) {
        (true, true) => WITH_IT_IN_A_GROUP,
        (true, false) => WITH_IT,
        (false, _) => WITHOUT_IT,
    }
}

/// Whether the assistant of `home` takes part in a new chat unless somebody chose otherwise: only if everybody lives
/// here. People of other homes did not choose it, and it runs on a computer that is not theirs, so somebody has to want
/// it there.
pub fn is_there_from_the_start(home: HubKey, me: Address, others: &[Address]) -> bool {
    home == me.home && others.iter().all(|who| who.home == me.home)
}

/// The homes of the people in a new chat, without the one of whoever starts it. These have to be asked about their
/// assistants.
pub fn other_homes(me: Address, others: &[Address]) -> Vec<HubKey> {
    let mut homes: Vec<HubKey> = others.iter().map(|who| who.home).filter(|home| *home != me.home).collect();
    homes.sort_unstable();
    homes.dedup();
    homes
}

/// All homes in a new chat, for [`assistants_to_choose`].
pub fn homes_of(contacts: &[Contact], me: Address, others: &[Address]) -> Vec<HomeView> {
    let mut homes: Vec<HomeView> = Vec::new();
    for who in std::iter::once(&me).chain(others) {
        let contact = contacts.iter().find(|contact| contact.address == *who);
        if let Some(contact) = contact.filter(|_| homes.iter().all(|home| home.key != who.home)) {
            let (name, is_mine) = (contact.home.clone(), who.home == me.home);
            homes.push(HomeView { key: who.home, name, is_mine, ai: HomeAi::Not });
        }
    }
    homes
}

/// The assistant of each home. `ours` is what this home calls its own.
pub fn assistants(chat: &ChatView, ours: &str) -> Vec<Assistant> {
    let me = chat.my_home().map(|home| home.key);
    let one = |home: &HomeView| {
        let (words, asks_me) = match &home.ai {
            HomeAi::Not => ("Not in this chat".to_owned(), false),
            HomeAi::Here(ai) => {
                let model = model_of(chat, *ai).map(|model| format!(" · {}", name_of_model(model))).unwrap_or_default();
                (format!("Can read this chat{model}"), false)
            }
            HomeAi::Asked { by, missing } if me.is_some_and(|me| missing.contains(&me)) => {
                (format!("{} wants to add it", who_asked(chat, *by)), true)
            }
            HomeAi::Asked { missing, .. } => {
                (format!("Waiting for {} to allow it", homes_called(chat, missing)), false)
            }
        };
        Assistant { asks_me, ..assistant(home, name_of(chat, home, ours), home.ai != HomeAi::Not, words) }
    };
    chat.homes.iter().map(one).collect()
}

/// The same for a chat that is about to begin between `homes`. `is_wanted` says whom the person who starts it has
/// chosen.
pub fn assistants_to_choose(homes: &[HomeView], ours: &str, is_wanted: impl Fn(HubKey) -> bool) -> Vec<Assistant> {
    let one = |home: &HomeView| {
        let is_wanted = is_wanted(home.key);
        let words = match (home.is_mine, is_wanted) {
            (true, true) => "Can read this chat from the start".to_owned(),
            (false, true) if homes.len() > 2 => "Joins when every other home allows it".to_owned(),
            (false, true) => format!("Joins when {} allows it", home.name),
            (_, false) => "Not in this chat".to_owned(),
        };
        assistant(home, if home.is_mine { ours } else { ASSISTANT }, is_wanted, words)
    };
    homes.iter().map(one).collect()
}

fn assistant(home: &HomeView, name: &str, is_included: bool, words: String) -> Assistant {
    Assistant {
        home: home.key,
        elsewhere: elsewhere(home).map(str::to_owned),
        label: label(name, Some(home.name.as_str()).filter(|home| !home.is_empty())),
        include: format!("Include {}", called(name, Whose::in_company(home))),
        is_included,
        words,
        asks_me: false,
    }
}

/// What this home is asked for, in one line for those who are not looking at the chat: “Kari wants to add your
/// assistant”, with the home of that assistant.
pub fn asked(chat: &ChatView) -> impl Iterator<Item = (HubKey, String)> {
    chat.asks_me().filter_map(|home| match &home.ai {
        HomeAi::Asked { by, .. } => {
            let assistant = called("", Whose::in_company(home));
            Some((home.key, format!("{} wants to add {assistant}", who_asked(chat, *by))))
        }
        _ => None,
    })
}

/// The assistants that wait for a yes from this home, each with what a yes means. `ours` is what this home calls its
/// own.
pub fn requests(chat: &ChatView, ours: &str) -> Vec<Request> {
    let me = chat.my_home().map(|home| home.key);
    let people = chat.members.iter().filter(|it| it.role != MemberRole::Ai && Some(it.address.home) == me);
    let speaks_for_more = people.count() > 1;
    let request = |home: &HomeView| {
        let HomeAi::Asked { by, missing } = &home.ai else { return None };
        let who = who_asked(chat, *by);
        let (title, words) = match elsewhere(home) {
            None => (
                format!("{who} wants to add your assistant to this chat"),
                "It would read new messages here on your hub, using the AI service you've chosen, and count toward your \
                 AI usage. It can't use anything from your home while people from other homes are in the chat."
                    .to_owned(),
            ),
            Some(whose) => (
                format!("{who} wants to add {} to this chat", called(name_of(chat, home, ours), Whose::Of(whose))),
                format!(
                    "It would read new messages here on the hub of {whose}, using the AI service they've chosen. It \
                     can't read earlier messages or anything from your home."
                ),
            ),
        };
        let others: Vec<HubKey> = missing.iter().filter(|home| Some(**home) != me).copied().collect();
        let mut more = vec!["Everyone in this chat sees what it writes, and can remove the assistant.".to_owned()];
        if speaks_for_more {
            more.push("Your answer counts for everyone from your home.".into());
        }
        if !others.is_empty() {
            let have = if others.len() == 1 { "has" } else { "have" };
            more.push(format!("{} also {have} to allow it.", homes_called(chat, &others)));
        }
        let elsewhere = elsewhere(home).map(str::to_owned);
        Some(Request { home: home.key, elsewhere, title, words, more: more.join(" ") })
    };
    chat.asks_me().filter_map(request).collect()
}

/// For each assistant in a chat, which model it uses there and who gets to read the messages for that. `usual` is the
/// model of this home, for one that has not read anything yet.
pub fn who_reads(chat: &ChatView, usual: Option<&AiChoice>) -> Vec<String> {
    let of_one = |ai: &MemberView| {
        let told = chat.ai_models.get(&ai.address);
        let Some(home) = &ai.home else {
            let ours = if chat.homes.len() < 2 { "the assistant" } else { "your home's assistant" };
            let model = told.map(|told| &told.model).or(usual);
            let usual = usual.map(|usual| Vec::from_iter((!usual.at_home).then(|| usual.provider.clone())));
            let sends_to = told.map(|told| &told.sends_to).or(usual.as_ref());
            let goes = where_it_goes(&format!("What {ours} reads"), sends_to.map(Vec::as_slice));
            return match model {
                Some(model) => format!("{goes} It uses {}.", model.name),
                None => goes,
            };
        };
        let Some(AiModels { model, sends_to, .. }) = told else {
            return format!("The assistant from {home} uses models chosen by that home.");
        };
        let goes = match and(sends_to) {
            Some(outside) => format!("is sent to {outside}, where that home's models run"),
            None => "stays on the hub of that home, because its models run there".into(),
        };
        format!("What the assistant from {home} reads {goes}. It uses {}.", model.name)
    };
    chat.ais().map(of_one).collect()
}

/// What the home of an assistant is called, if it is another one.
fn elsewhere(home: &HomeView) -> Option<&str> {
    (!home.is_mine).then_some(home.name.as_str())
}

/// The name of an assistant that may not be in the chat yet.
fn name_of<'a>(chat: &'a ChatView, home: &HomeView, ours: &'a str) -> &'a str {
    match home.ai {
        HomeAi::Here(ai) => chat.member(ai).map_or("", |ai| &ai.name),
        _ if home.is_mine => ours,
        _ => ASSISTANT,
    }
}

/// The model that an AI uses here, as it said itself. An older one doesn't say that, but which model was behind an answer.
fn model_of(chat: &ChatView, ai: Address) -> Option<&AiChoice> {
    let last = || {
        chat.messages.iter().rev().filter(|message| message.from == ai).find_map(|message| match &message.body {
            Body::Text { answer: Some(answer), .. } => answer.made.as_ref().map(|made| &made.by),
            _ => None,
        })
    };
    chat.ai_models.get(&ai).map(|models| &models.model).or_else(last)
}

fn homes_called(chat: &ChatView, homes: &[HubKey]) -> String {
    let homes = chat.homes.iter().filter(|home| homes.contains(&home.key));
    listed(homes.map(|home| &home.name))
}

fn who_asked(chat: &ChatView, by: Address) -> &str {
    chat.member(by).map_or("Someone", |who| first_name(&who.name))
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::chat::tests::{address, chat, key};

    #[test]
    fn everybody_knows_which_assistant_is_meant() {
        assert_eq!(called("Assistant", Whose::Ours), "the assistant");
        assert_eq!(called("Assistant", Whose::Mine), "your assistant");
        assert_eq!(called("Assistant", Whose::Of("The Hansens")), "the assistant from The Hansens");
        assert_eq!(called("Hubert", Whose::Mine), "Hubert");
        assert_eq!(called("Hubert", Whose::Of("The Hansens")), "Hubert from The Hansens");
        assert_eq!(label("Hubert", None), "Hubert");
        assert_eq!(label("", Some("The Hansens")), "Assistant · The Hansens");
    }

    #[test]
    fn an_assistant_is_only_there_from_the_start_if_everybody_lives_here() {
        let at = |home: u8, account: u128| Address { home: key(home), account: Uuid::from_u128(account) };
        let (me, alice, guest) = (at(0, 0), at(0, 1), at(1, 0));
        assert!(is_there_from_the_start(key(0), me, &[alice]));
        assert!(!is_there_from_the_start(key(0), me, &[alice, guest]));
        assert!(!is_there_from_the_start(key(1), me, &[guest]));
        assert_eq!(other_homes(me, &[guest, alice, at(1, 5)]), [key(1)]);
    }

    #[test]
    fn whoever_starts_a_chat_knows_what_each_home_has_to_do() {
        let home = |key: u8, name: &str| HomeView {
            key: HubKey([key; 32]),
            name: name.into(),
            is_mine: key == 0,
            ai: HomeAi::Not,
        };
        let homes = [home(0, "The Bergs"), home(1, "The Hansens")];
        let chosen = assistants_to_choose(&homes, "Hubert", |_| true);
        assert_eq!(chosen[0].label, "Hubert · The Bergs");
        assert_eq!(chosen[0].include, "Include Hubert");
        assert_eq!(chosen[0].words, "Can read this chat from the start");
        assert_eq!(chosen[1].include, "Include the assistant from The Hansens");
        assert_eq!(chosen[1].words, "Joins when The Hansens allows it");
        assert!(assistants_to_choose(&homes, "Hubert", |_| false).iter().all(|one| one.words == "Not in this chat"));
    }

    #[test]
    fn everybody_sees_which_model_reads_a_chat() {
        let model = |name: &str, provider: &str| AiChoice {
            name: name.into(),
            provider: provider.into(),
            at_home: provider == "Ollama",
            ..AiChoice::default()
        };
        let (opus, qwen) = (model("Opus", "Claude"), model("Qwen", "Ollama"));
        let mut chat = chat(Vec::new());
        let ai = |number, home: Option<&str>| MemberView {
            address: address(number),
            role: MemberRole::Ai,
            home: home.map(str::to_owned),
            ..chat.members[0].clone()
        };
        let both = [ai(7, None), ai(8, Some("The Hansens"))];
        let home = |number: u8| HomeView {
            key: key(number),
            name: String::new(),
            is_mine: number == 1,
            ai: HomeAi::Here(both[usize::from(number) - 1].address),
        };
        chat.homes = vec![home(1)];
        chat.members.push(both[0].clone());
        assert_eq!(
            who_reads(&chat, Some(&opus)),
            ["What the assistant reads is sent to Claude, where the assistant's models run. It uses Opus."]
        );

        chat.members.push(both[1].clone());
        chat.homes = vec![home(1), home(2)];
        let says = |model: &AiChoice, sends_to: &[&str]| AiModels {
            model: model.clone(),
            sends_to: sends_to.iter().map(ToString::to_string).collect(),
            by: None,
            text: String::new(),
        };
        chat.ai_models.insert(address(7), says(&qwen, &[]));
        assert_eq!(
            who_reads(&chat, Some(&opus)),
            [
                "What your home's assistant reads stays at home, because the assistant's models run there. It uses Qwen.",
                "The assistant from The Hansens uses models chosen by that home.",
            ]
        );
        chat.ai_models.insert(address(8), says(&opus, &["Claude"]));
        assert_eq!(
            who_reads(&chat, None)[1],
            "What the assistant from The Hansens reads is sent to Claude, where that home's models run. It uses Opus."
        );
    }
}
