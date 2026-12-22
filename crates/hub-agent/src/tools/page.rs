use hub_protocol::ai::{ConversationKind, Page, PageKind, PageName};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Request, Work, sharing};
use crate::{
    account::Account,
    clock,
    pages::{self, Change},
};

#[derive(Deserialize, JsonSchema)]
pub struct ReadInput {
    name: String,
    /// True to see all earlier versions with their ids and the reasons for the changes.
    #[serde(default)]
    history: bool,
}

pub struct ReadPage;

impl Job for ReadPage {
    type Input = ReadInput;
    const NAME: &'static str = "read_page";
    const ABOUT: &'static str = "Reads one of your pages, with what it links to and what links to it. Read a skill \
        before work that it is about, and follow links when they help.";

    fn title(input: &Self::Input) -> String {
        format!("Reading its notes “{}”", input.name)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let zone = clock::zone(&account.books.time_zone().await?);
        if input.history {
            let mut text = String::new();
            for (shared, private) in [(false, false), (false, true), (true, false)] {
                let name = PageName { name: input.name.clone(), shared, private };
                for version in pages::versions(account, &name).await? {
                    let owner = if shared { "shared" } else { "personal" };
                    let removed = if version.removed { ", removed" } else { "" };
                    let (id, page) = (version.id, version.page);
                    let at = clock::written(page.changed_at, &zone);
                    text.push_str(&format!("{id} ({owner}{removed}, {at}): {}\n{}\n\n", version.why, page.text));
                }
            }
            let text = if text.is_empty() { "There never was such a page.".into() } else { text };
            // Earlier versions may know more than the current one.
            return Ok(Output { text, private: true });
        }
        let known = pages::list(account).await?;
        let seen = pages::seen(&known, work.is_private(), true);
        let Some(page) = seen.iter().find(|page| page.name == input.name) else {
            return Err(Failure(format!("There is no page called “{}”. recall searches all pages", input.name)));
        };
        let mut text = format!("{}\n\n{}", page.about, page.text);
        let links: Vec<_> = pages::links(&page.text).into_iter().collect();
        let things = things(account, &links).await;
        if !things.is_empty() {
            let things = things.iter().map(|(id, kind, name)| format!("{name} ({kind} {id})")).collect::<Vec<_>>();
            text.push_str(&format!("\n\nIn the home database: {}", things.join(", ")));
        }
        // Names of private pages must not get into a conversation that is not private.
        let open = pages::seen(&known, work.is_private() || page.private, false);
        let from = pages::linked_from(&open, &page.name);
        if !from.is_empty() {
            text.push_str(&format!("\n\nPages that link here: {}", from.join(", ")));
        }
        Ok(Output { text, private: page.private })
    }
}

/// The entities of the home that have one of these names. A page is as good without them.
async fn things(account: &Account, names: &[String]) -> Vec<(Uuid, String, String)> {
    let found = async {
        let mut home = account.home.home.connection().await?;
        let query = sqlx::query_as("select id, kind, name from entities where name = any($1) order by name limit 50");
        anyhow::Ok(query.bind(names).fetch_all(&mut *home).await?)
    };
    found.await.unwrap_or_default()
}

/// Which of these names belong to something in the home database.
pub async fn known_things(account: &Account, names: &[String]) -> Vec<String> {
    things(account, names).await.into_iter().map(|(_, _, name)| name).collect()
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// Short and lasting, such as "Garden" or "weekly menu". A page with this name gets a new version.
    name: String,
    /// What it is about or when it is useful, in one sentence. This is what you see before you decide to read it.
    /// Leave it out to keep the one there is.
    #[serde(default)]
    about: Option<String>,
    /// The whole page in Markdown. Link other pages and things or people of the home as [[name]].
    #[serde(default)]
    text: Option<String>,
    /// Instead of the text, replaces parts of the page there is.
    #[serde(default)]
    edits: Vec<Edit>,
    /// "skill" for how to do something well: steps, queries that work, scripts, mistakes to avoid. "knowledge" for
    /// everything else.
    #[serde(default)]
    kind: Option<Kind>,
    /// True if you should always have it in mind. Only for short texts that matter in most conversations.
    #[serde(default)]
    always: Option<bool>,
    /// True for the page of the whole household, which everybody can see. Otherwise it is only for the person you
    /// work for.
    #[serde(default)]
    shared: bool,
    /// What is new and where it comes from, in one sentence.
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

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Knowledge,
    Skill,
}

impl From<Kind> for PageKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Knowledge => Self::Knowledge,
            Kind::Skill => Self::Skill,
        }
    }
}

pub struct SavePage;

impl Job for SavePage {
    type Input = SaveInput;
    const NAME: &'static str = "save_page";
    const ABOUT: &'static str = "Writes a page for your later self. This is how you get better, so use it on your own: \
        when you worked out how to do something that will come up again, when you learned a lot about something, when \
        a page turned out to be wrong, or when somebody corrects how you behave. The skill “character” replaces your \
        basic instructions about how to behave. Every version is kept. Data such as lists and appointments belongs \
        in a database instead.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Writing down what it learned: {}", input.name)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        if !input.shared {
            return Ok(None);
        }
        let mut details = vec![input.about.as_deref().unwrap_or_default(), input.text.as_deref().unwrap_or_default()];
        details.extend(input.edits.iter().map(|edit| edit.new.as_str()));
        details.push(&input.why);
        let question = format!("Share the page “{}” with everyone in the household?", input.name);
        Ok(sharing(work, &question, details.join("\n\n")))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        if input.shared && work.talk.shown.kind == ConversationKind::Tidying {
            return Err(Failure("While tidying up you only change pages of the person".into()));
        }
        let known = pages::list(account).await?;
        if let Some(version) = input.go_back_to {
            for private in [false, true] {
                let name = PageName { name: input.name.clone(), shared: input.shared, private };
                if pages::go_back(account, &name, version).await? {
                    return Ok(Output { text: "Brought back.".into(), private });
                }
            }
            return Err(Failure("There is no such version".into()));
        }
        // What the new version starts from, which is never a page of somebody else or for somebody else.
        let seen = known.iter().filter(|page| page.shared == input.shared).cloned().collect::<Vec<_>>();
        let before = pages::seen(&seen, work.is_private(), true).into_iter().find(|page| page.name == input.name);
        let text = match (input.text, input.edits.is_empty(), before) {
            (Some(text), true, _) => text,
            (Some(_), false, _) => return Err(Failure("Give either the text or edits".into())),
            (None, _, Some(before)) => edited(&before.text, &input.edits)?,
            (None, _, None) => return Err(Failure("There is no such page yet, so it needs a text".into())),
        };
        let private = !input.shared && (work.is_private() || before.is_some_and(|before| before.private));
        let change = Change {
            about: input.about.or(before.map(|before| before.about.clone())).unwrap_or_default(),
            kind: input.kind.map(PageKind::from).or(before.map(|before| before.kind())).unwrap_or_default(),
            always: input.always.or(before.map(|before| before.always)).unwrap_or_default(),
            name: PageName { name: input.name, shared: input.shared, private },
            text,
            why: input.why,
            removed: false,
        };
        pages::save(account, change).await?;
        Ok("Saved.".into())
    }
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
            0 => return Err(Failure(format!("It does not contain “{}”", super::first_words(&edit.old, 100)))),
            count => {
                let old = super::first_words(&edit.old, 100);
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

pub struct RemovePage;

impl Job for RemovePage {
    type Input = RemoveInput;
    const NAME: &'static str = "remove_page";
    const ABOUT: &'static str = "Removes a page that is no longer useful. Its history stays.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Removing its notes “{}”", input.name)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let question = format!("Remove the shared page “{}”?", input.name);
        Ok(input.shared.then(|| sharing(work, &question, input.why.clone())).flatten())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        if input.shared && work.talk.shown.kind == ConversationKind::Tidying {
            return Err(Failure("While tidying up you only change pages of the person".into()));
        }
        let known: Vec<_> = pages::list(&work.account).await?.into_iter().map(Page::from).collect();
        // Without knowing anything private, only the open one can be meant.
        let wanted = |private: bool| {
            known.iter().find(|page| {
                let PageName { name, shared, private: is_private } = &page.name;
                *name == input.name && *shared == input.shared && *is_private == private
            })
        };
        let page = if work.is_private() { wanted(true).or(wanted(false)) } else { wanted(false) };
        let page = page.ok_or_else(|| Failure("There is no such page".into()))?;
        pages::remove(&work.account, &page.name, input.why).await?;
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
