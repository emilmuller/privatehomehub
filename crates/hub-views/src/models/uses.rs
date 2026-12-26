//! Which model does which kind of work, and who pays for it.

use hub_protocol::ai::{AiChoice, AiUse};

pub fn name(what: AiUse) -> &'static str {
    match what {
        AiUse::Assistant => "Chats",
        AiUse::Coding => "Coding",
        AiUse::Messages => "Messages",
        AiUse::Tasks => "Scheduled tasks",
        AiUse::Suggestions => "Suggestions",
        AiUse::Reading => "Email and documents",
        AiUse::Photos => "Photos",
        AiUse::Wiki => "Wiki",
        AiUse::Small => "Small tasks",
        AiUse::Other => "Other",
    }
}

pub fn about(what: AiUse) -> &'static str {
    match what {
        AiUse::Assistant => "Answers in chats with the assistant",
        AiUse::Coding => "Chats that work in a folder on a computer",
        AiUse::Messages => "Replies in chats between people",
        AiUse::Tasks => "Run on a schedule or when something happens",
        AiUse::Suggestions => "Looks for things to help with",
        AiUse::Reading => "Sorts and summarizes email, and reads documents",
        AiUse::Photos => "Names albums and picks the best photos",
        AiUse::Wiki => "Keeps the pages up to date",
        AiUse::Small => "Titles and yes or no decisions",
        AiUse::Other => "",
    }
}

/// Who pays for a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pays {
    Home,
    /// This person, for what they use.
    Person,
    /// This person has a subscription there that includes it.
    Plan(String),
}

impl From<&AiChoice> for Pays {
    fn from(choice: &AiChoice) -> Self {
        match (choice.own, choice.plan) {
            (true, true) => Self::Plan(choice.provider.clone()),
            (true, false) => Self::Person,
            (false, _) => Self::Home,
        }
    }
}
