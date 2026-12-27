//! Why a model doesn't answer, in words.

use hub_protocol::ai::{Absence, AiModel, AiTrouble, Instead};

/// What is wrong with this model or with everything its provider has.
pub fn trouble<'a>(model: &AiModel, troubles: &'a [AiTrouble]) -> Option<&'a AiTrouble> {
    troubles.iter().find(|trouble| match &trouble.provider {
        Some(provider) => *provider == model.provider,
        None => trouble.model == model.name,
    })
}

/// Behind the name of the model.
pub fn in_words(why: Absence) -> &'static str {
    match why {
        Absence::Unreachable | Absence::Failed => "isn't responding",
        Absence::NoCredit => "is out of credit",
        Absence::PlanUsedUp => "has reached its usage limit",
        Absence::KeyRefused => "rejected the API key",
        Absence::SignedOut => "needs you to sign in again",
        Absence::LimitReached => "is paused until next month because you've reached the limit",
    }
}

/// Why another model answered.
pub fn why_absent(Instead { of, why }: &Instead) -> String {
    match why {
        Absence::Unreachable => format!("{of} didn't respond."),
        Absence::NoCredit => format!("The account for {of} is out of credit."),
        Absence::PlanUsedUp => format!("Your plan for {of} has reached its usage limit."),
        Absence::SignedOut => format!("{of} needs you to sign in to its provider again."),
        Absence::KeyRefused => format!("The provider of {of} rejected the API key."),
        Absence::LimitReached => format!("{of} is paused because you've reached this month's limit."),
        Absence::Failed => format!("{of} couldn't continue this chat."),
    }
}
