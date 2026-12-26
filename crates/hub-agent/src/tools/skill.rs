use hub_protocol::ai::{Skill, SkillName};
use hub_words::shortened;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Request, Spot, Work, sharing};
use crate::skills::{self, Change};

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// Short and lasting, such as "weekly menu". A skill with this name gets a new version.
    name: String,
    /// When it is useful, in one sentence. This is what you see before you decide to read it. Leave it out to keep the
    /// one there is.
    #[serde(default)]
    about: Option<String>,
    /// The whole skill in Markdown: steps, queries that work, scripts, mistakes to avoid.
    #[serde(default)]
    text: Option<String>,
    /// Instead of the text, replaces parts of the skill there is.
    #[serde(default)]
    edits: Vec<Edit>,
    /// True if you should always have it in mind. Only for short texts that matter in most conversations.
    #[serde(default)]
    always: Option<bool>,
    /// True for a skill that works for the whole household. Otherwise it is only for the person you work for.
    #[serde(default)]
    shared: bool,
    /// What is new and how you found out, in one sentence.
    why: String,
    /// Instead of everything else, brings back this earlier version from the history.
    #[serde(default)]
    go_back_to: Option<Uuid>,
}

#[derive(Deserialize, JsonSchema)]
pub struct Edit {
    /// Text that is there exactly once. Empty to add something at the end.
    pub old: String,
    pub new: String,
}

pub struct SaveSkill;

impl Job for SaveSkill {
    type Input = SaveInput;
    const NAME: &'static str = "save_skill";
    const ABOUT: &'static str = "Writes down how you do something, for your later self. This is how you get better, so \
        use it on your own: when you worked out how to do something that will come up again, when a skill turned out \
        to be wrong, or when someone corrects how you work or behave. The skill “character” replaces your basic \
        instructions about how to behave. Every version is kept. What you know about people and things does not \
        belong here. That is what remember and write_page are for.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Saving a skill: {}", input.name)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        if !input.shared {
            return Ok(None);
        }
        let mut details = vec![input.about.as_deref().unwrap_or_default(), input.text.as_deref().unwrap_or_default()];
        details.extend(input.edits.iter().map(|edit| edit.new.as_str()));
        details.push(&input.why);
        let question = |who: &str| format!("Share the skill “{}” with {who}?", input.name);
        sharing(work, &[Spot::HOME], question, details.join("\n\n")).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        may_change(work, input.shared)?;
        let known = skills::list(account).await?;
        if let Some(version) = input.go_back_to {
            for private in [false, true] {
                let name = SkillName { name: input.name.clone(), shared: input.shared, private };
                if skills::go_back(account, &name, version).await? {
                    return Ok(Output::new("Restored.", private));
                }
            }
            return Err(Failure("There is no such version".into()));
        }
        // What the new version starts from, which is never a skill of somebody else or for somebody else.
        let same = known.iter().filter(|skill| skill.shared == input.shared).cloned().collect::<Vec<_>>();
        let before = skills::seen(&same, work.is_private(), true).into_iter().find(|skill| skill.name == input.name);
        let text = match (input.text, input.edits.is_empty(), before) {
            (Some(text), true, _) => text,
            (Some(_), false, _) => return Err(Failure("Give either the text or edits".into())),
            (None, _, Some(before)) => edited(&before.text, &input.edits)?,
            (None, _, None) => return Err(Failure("There is no such skill yet, so it needs a text".into())),
        };
        let private = !input.shared && (work.is_private() || before.is_some_and(|before| before.private));
        let change = Change {
            about: input.about.or(before.map(|before| before.about.clone())).unwrap_or_default(),
            always: input.always.or(before.map(|before| before.always)).unwrap_or_default(),
            name: SkillName { name: input.name, shared: input.shared, private },
            text,
            why: input.why,
            removed: false,
            learned_in: account.opens(&work.talk.shown),
        };
        skills::save(account, change).await?;
        Ok("Saved.".into())
    }
}

fn may_change(work: &Work, shared: bool) -> Result<(), Failure> {
    match shared && work.is_tidying() {
        true => Err(Failure("While tidying up you only change skills of the person".into())),
        false => Ok(()),
    }
}

/// What these would put there, for whoever has to allow it.
pub fn new_parts(edits: &[Edit]) -> String {
    edits.iter().map(|edit| edit.new.as_str()).collect::<Vec<_>>().join("\n\n")
}

pub fn edited(text: &str, edits: &[Edit]) -> Result<String, Failure> {
    let mut text = text.to_owned();
    for edit in edits {
        if edit.old.is_empty() {
            text = format!("{}\n{}", text.trim_end(), edit.new);
            continue;
        }
        match text.matches(&edit.old).count() {
            1 => text = text.replacen(&edit.old, &edit.new, 1),
            0 => return Err(Failure(format!("It does not contain “{}”", shortened(&edit.old, 100)))),
            count => {
                let old = shortened(&edit.old, 100);
                return Err(Failure(format!("“{old}” is there {count} times. Give more of the text around it")));
            }
        }
    }
    Ok(text)
}

#[derive(Deserialize, JsonSchema)]
pub struct RemoveInput {
    name: String,
    /// Whether the shared one is meant or the personal one.
    #[serde(default)]
    shared: bool,
    /// The reason, in one sentence.
    why: String,
}

pub struct RemoveSkill;

impl Job for RemoveSkill {
    type Input = RemoveInput;
    const NAME: &'static str = "remove_skill";
    const ABOUT: &'static str = "Removes a skill that is no longer useful. Its history stays.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Removing its skill “{}”", input.name)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        if !input.shared {
            return Ok(None);
        }
        let question = |_: &str| format!("Remove the shared skill “{}”?", input.name);
        sharing(work, &[Spot::HOME], question, input.why.clone()).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        may_change(work, input.shared)?;
        let known: Vec<_> = skills::list(&work.account).await?.into_iter().map(Skill::from).collect();
        // Without knowing anything private, only the open one can be meant.
        let wanted = |private: bool| {
            known.iter().find(|skill| {
                let SkillName { name, shared, private: is_private } = &skill.name;
                *name == input.name && *shared == input.shared && *is_private == private
            })
        };
        let skill = if work.is_private() { wanted(true).or(wanted(false)) } else { wanted(false) };
        let skill = skill.ok_or_else(|| Failure("There is no such skill".into()))?;
        skills::remove(&work.account, &skill.name, input.why).await?;
        Ok("Removed.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_change_exactly_one_place() {
        let edit = |old: &str, new: &str| Edit { old: old.into(), new: new.into() };
        let text = "Milk on Monday\nBread on Friday";
        let edits = [edit("Monday", "Tuesday"), edit("", "Eggs never")];
        assert_eq!(edited(text, &edits).unwrap(), "Milk on Tuesday\nBread on Friday\nEggs never");
        assert!(edited(text, &[edit(" on ", " at ")]).unwrap_err().0.contains("2 times"));
        assert!(edited(text, &[edit("Sunday", "")]).is_err());
    }
}
