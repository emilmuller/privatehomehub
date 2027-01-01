//! Which model does which kind of work, and who pays for it.

use hub_protocol::ai::{AiChoice, AiUse, AiUseNow, AiUses};
use hub_words::listed;

pub fn name(what: AiUse) -> &'static str {
    match what {
        AiUse::Assistant => "Chats",
        AiUse::Coding => "Coding",
        AiUse::Building => "Automations and pages",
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
        AiUse::Building => "Writes automations, pages and plugins when you ask for one in a chat",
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

/// What this model got wrong when the hub tried it out for the small decisions, and what happens instead.
pub fn too_small(uses: &AiUses, now: &AiUseNow) -> Option<String> {
    let model = now.model.as_ref().filter(|_| now.what == AiUse::Small)?;
    let tells = uses.too_small_for.get(&model.name)?;
    Some(format!("{} can't tell {}, so the hub asks people instead", model.name, listed(tells)))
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

#[cfg(test)]
mod tests {
    use hub_protocol::ai::ChosenBy;

    use super::*;

    #[test]
    fn it_says_what_a_model_is_too_small_for() {
        let model = AiChoice { name: "Granite".into(), ..AiChoice::default() };
        let now = |what| AiUseNow { what, model: Some(model.clone()), chosen_by: ChosenBy::Hub };
        let tells = vec!["if someone agreed".into(), "what is private".into()];
        let uses = AiUses { too_small_for: [("Granite".into(), tells)].into(), ..AiUses::default() };
        let words = "Granite can't tell if someone agreed and what is private, so the hub asks people instead";
        assert_eq!(too_small(&uses, &now(AiUse::Small)).as_deref(), Some(words));
        assert_eq!(too_small(&uses, &now(AiUse::Wiki)), None);
        assert_eq!(too_small(&AiUses::default(), &now(AiUse::Small)), None);
    }
}
