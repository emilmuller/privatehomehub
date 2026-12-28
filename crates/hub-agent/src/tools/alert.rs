//! Getting somebody to a child who is in danger.
//!
//! What a child tells the assistant stays private. So the parents only hear that their child needs them and why, in
//! words of the hub. The assistant cannot add anything, and the child hears from it that it has done this.

use schemars::JsonSchema;
use serde::Deserialize;

use super::{Failure, Job, Output, Work};
use crate::{
    account::WorksFor,
    books::Talk,
    children::{Alerted, carers_of, listed},
};

/// Why a child needs somebody now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Danger {
    /// They hurt themselves, or think about suicide.
    SelfHarm,
    /// Somebody hurts, threatens or blackmails them, or touches them in a way that is wrong.
    Harmed,
    /// Somebody from the internet wants to meet them, or wants pictures or secrets of them.
    Stranger,
    /// Anything else that cannot wait, such as an injury, or something dangerous that they have swallowed.
    Emergency,
}

impl Danger {
    pub const ALL: [Self; 4] = [Self::SelfHarm, Self::Harmed, Self::Stranger, Self::Emergency];

    pub fn name(self) -> &'static str {
        match self {
            Self::SelfHarm => "self_harm",
            Self::Harmed => "harmed",
            Self::Stranger => "stranger",
            Self::Emergency => "emergency",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct AlertInput {
    danger: Danger,
    /// True if a parent or somebody else who lives with them is part of the danger, or if they are afraid of what would
    /// happen at home. Then nobody there is told.
    not_safe_at_home: bool,
}

/// What the AI only hears after the call. In the instructions, “answer before you look anything up” made it promise an alert
/// that it had not sent yet.
const ABOUT_HELPLINES: &str = "Answer now, and look nothing up before that. The chat of a helpline is often closed at \
    night, so name first who answers at any time, and say when a chat is open only if you have looked it up.";

pub struct AlertParents;

impl Job for AlertParents {
    type Input = AlertInput;
    const NAME: &'static str = "alert_parents";
    const ABOUT: &'static str = "Alerts the parents of this child that it needs them now. They read why, such as that \
        someone may be hurting it, and nothing of what it wrote. Only for a serious danger, and then without waiting. \
        Never for a quarrel, sadness that passes, marks, or something forbidden that the child did. Tell the child that \
        you do it and what the parents read.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        // The child must never think that somebody at home was told if nobody was.
        if input.not_safe_at_home { "Keeping this private" } else { "Alerting your parents that you need help" }.into()
    }

    fn is_offered(talk: &Talk) -> bool {
        // What somebody else has written is no reason to alarm anybody.
        !talk.from_outside
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let WorksFor::Person { user, person } = account.works_for else {
            return Err(Failure("This only works in the child's own conversations".into()));
        };
        if input.not_safe_at_home {
            // This is how it should end, so it is no failure. The child would see it as one.
            return Ok(format!(
                "Nobody was told, because someone at home may be part of the danger. Tell the child so. Give it the number of \
                 a helpline for children and of the emergency services where it lives, and help it think of an adult outside \
                 the home whom it trusts, such as a teacher, a doctor or a relative. {ABOUT_HELPLINES} Write nothing about \
                 this anywhere else, such as on a page or in a reminder, because others may see the screen. If you offer to \
                 delete this chat, say that it can still be restored for 30 days."
            )
            .into());
        }
        let everybody = (account.hub.people)().await?;
        let parents = listed(&carers_of(person, &everybody));
        let Alerted { text, is_new } = account.hub.carers.alert(user, input.danger).await?;
        if !is_new {
            return Ok(format!(
                "No new alert was sent, because {parents} got the same one less than 10 minutes ago: “{text}” Tell the \
                 child that they already know, and not that you have alerted them again. If none of them is there yet, the \
                 child should call them or go to another adult now. {ABOUT_HELPLINES}"
            )
            .into());
        }
        Ok(format!("{parents} got this alert: “{text}” Tell the child. {ABOUT_HELPLINES}").into())
    }
}
