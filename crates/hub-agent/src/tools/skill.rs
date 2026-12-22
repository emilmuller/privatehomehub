use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Request, Work, sharing};
use crate::skills::{self, Change};

#[derive(Deserialize, JsonSchema)]
pub struct ReadInput {
    /// Leave it out to see the names of all skills.
    #[serde(default)]
    name: Option<String>,
    /// True to see all earlier versions with their ids.
    #[serde(default)]
    history: bool,
}

pub struct ReadSkill;

impl Job for ReadSkill {
    type Input = ReadInput;
    const NAME: &'static str = "read_skill";
    const ABOUT: &'static str = "Reads a skill. Do it before work that one of your skills is about.";

    fn title(input: &Self::Input) -> String {
        input.name.as_ref().map_or("Looking at its skills".into(), |name| format!("Using the skill “{name}”"))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let known = skills::list(&work.account).await?;
        let Some(name) = input.name else {
            let lines = known.iter().map(|skill| format!("{}: {}", skill.name, skill.about));
            let private = known.iter().any(|skill| skill.private);
            return Ok(Output { text: lines.collect::<Vec<_>>().join("\n"), private });
        };
        if input.history {
            let mut text = String::new();
            for shared in [false, true] {
                for version in skills::versions(&work.account, &name, shared).await? {
                    let owner = if shared { "shared" } else { "personal" };
                    let removed = if version.removed { ", removed" } else { "" };
                    let (id, skill) = (version.id, version.skill);
                    let at = skill.changed_at;
                    text.push_str(&format!(
                        "{id} ({owner}{removed}, {at}): {}\n{}\n\n",
                        skill.about, skill.instructions
                    ));
                }
            }
            let text = if text.is_empty() { "There never was such a skill.".into() } else { text };
            // Earlier versions may know more than the current one.
            return Ok(Output { text, private: true });
        }
        let skill = known.into_iter().find(|skill| skill.name == name);
        let skill = skill.ok_or_else(|| Failure(format!("There is no skill called {name}")))?;
        Ok(Output { text: format!("{}\n\n{}", skill.about, skill.instructions), private: skill.private })
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// Short and lasting, such as "weekly-menu". Saving under a name that exists replaces it.
    name: String,
    /// When it is useful, in one sentence. This is what you see before you decide to read it.
    about: String,
    /// What you want to know next time: steps, queries that work, scripts, mistakes to avoid, how people like it.
    instructions: String,
    /// True if you should always have it in mind. Only for short texts that matter in most conversations.
    #[serde(default)]
    always: bool,
    /// True if it helps everyone in the household. Otherwise it is only for the person you work for.
    #[serde(default)]
    shared: bool,
    /// Instead of the instructions given here, brings back this earlier version from the history.
    #[serde(default)]
    go_back_to: Option<Uuid>,
}

pub struct SaveSkill;

impl Job for SaveSkill {
    type Input = SaveInput;
    const NAME: &'static str = "save_skill";
    const ABOUT: &'static str = "Writes down how to do something well, or changes your own instructions. This is how \
        you get better: use it on your own whenever you worked something out that will be useful again, when a skill \
        turned out to be wrong or incomplete, or when somebody corrects how you behave. The skill “character” replaces \
        your basic instructions about how to behave. Every version is kept.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Learning: {}", input.about)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let question = format!("Share the skill “{}” with everyone in the household?", input.name);
        Ok(input.shared.then(|| sharing(work, &question, input.instructions.clone())).flatten())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        if let Some(version) = input.go_back_to {
            let done = skills::go_back(&work.account, &input.name, input.shared, version).await?;
            return if done { Ok("Brought back.".into()) } else { Err(Failure("There is no such version".into())) };
        }
        let private = work.is_private() && !input.shared;
        let Self::Input { name, about, instructions, always, shared, .. } = input;
        skills::save(&work.account, Change { name, about, instructions, always, removed: false, shared, private })
            .await?;
        Ok("Saved. It counts from the next message on.".into())
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ForgetInput {
    name: String,
    /// Whether the shared one is meant or the personal one.
    #[serde(default)]
    shared: bool,
}

pub struct ForgetSkill;

impl Job for ForgetSkill {
    type Input = ForgetInput;
    const NAME: &'static str = "forget_skill";
    const ABOUT: &'static str = "Removes a skill that is no longer useful. Its history stays.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Forgetting the skill “{}”", input.name)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let question = format!("Remove the shared skill “{}”?", input.name);
        Ok(input.shared.then(|| sharing(work, &question, String::new())).flatten())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        if !skills::forget(&work.account, &input.name, input.shared).await? {
            return Err(Failure("There is no such skill".into()));
        }
        Ok("Removed.".into())
    }
}
