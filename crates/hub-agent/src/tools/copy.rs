//! Takes work from one of the person's computers to another.

use hub_protocol::ai::{
    Computer, Conversation,
    computers::{FileLeft, Step},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use super::{
    CALL, Failure, Job, Output, Request, Work,
    computer::{There, on_lent, place_called, place_of, to_change, works_with_files},
};
use crate::{
    books::Talk,
    copies::{Copied, Differs, Selection, sets_off, written_in},
    secrecy::Secrecy,
};

#[derive(Deserialize, JsonSchema)]
pub struct CopyFilesInput {
    /// The name of the computer that has the files.
    pub from: String,
    /// Files and folders in the folder where you work there. Leave it out for everything that .gitignore doesn't leave out.
    #[serde(default)]
    paths: Vec<String>,
    /// Files and folders to take from there although they were changed here as well. `.` for all.
    #[serde(default)]
    replace: Vec<String>,
}

pub struct CopyFiles;

impl Job for CopyFiles {
    type Input = There<CopyFilesInput>;
    const NAME: &'static str = "copy_files";
    const ABOUT: &'static str = "Copies files from the folder where you work on one computer to the one on another, which \
        `computer` names. So work can go on there, also what isn't committed yet. Afterwards both are the same: only what \
        has changed is copied, and what was deleted at `from` is deleted there too. What was changed there stays, and you \
        hear of it. Name what .gitignore leaves out if it's needed, such as builds and secrets. The folder .git doesn't \
        come along, so commit on one of them only.";
    const CHANGES: bool = true;
    const IS_ON_THE_COMPUTER: bool = true;
    const IS_WITH_THE_HUB: bool = true;

    fn title(input: &Self::Input) -> String {
        let what = match &input.what.paths[..] {
            [path] => path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path),
            _ => "files",
        };
        format!("Copying {what} from {}", input.what.from)
    }

    fn is_offered(talk: &Talk) -> bool {
        works_with_files(talk) && talk.has_choice
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let (from, to) = both(work, input)?;
        let select = selection(from, &input.what);
        let details = match select.paths.is_empty() {
            true => "Everything that has changed, except for what .gitignore leaves out".into(),
            false => select.paths.join("\n"),
        };
        let question = format!("Copy files from {} to this folder on {}?", from.name, to.name);
        // Those are asked for by name.
        let risky = select.paths.iter().find(|path| sets_off(path));
        let asked = to_change(to, &risky.map(|path| format!("{path}/")).unwrap_or_default(), question, details)?;
        // What the AI has made in a folder of its own is only as private as the conversation.
        on_lent(work, to, asked, (!from.is_own).into()).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let (from, to) = both(work, &input)?;
        for place in [from, to] {
            if !work.account.about_computer(place.device_id).await?.can_copy {
                return Err(Failure(format!(
                    "The hub's app on “{}” doesn't support this. It needs an update",
                    place.name
                )));
            }
        }
        let call = CALL.try_with(Clone::clone)?;
        let step = Step { conversation: work.talk.shown.id, call };
        let mut copied = work.account.copy_files(from, to, &selection(from, &input.what), step).await?;
        let secrecy = if copied.is_all_own { Secrecy::Open } else { Secrecy::Own };
        work.mark(secrecy.clone()).await?;
        let changes = std::mem::take(&mut copied.taken.changes);
        if !changes.is_empty() {
            work.show(|extras| (extras.changes, extras.changed_on) = (changes, Some(to.clone())));
        }
        Ok(Output::new(said(&copied, &from.name, &to.name), secrecy))
    }
}

/// Every place that a call has to do with.
pub fn places_of<'a>(talk: &'a Conversation, tool: &str, input: &Value) -> impl Iterator<Item = &'a Computer> {
    let from = input["from"].as_str().filter(|_| tool == CopyFiles::NAME);
    place_of(talk, input).into_iter().chain(from.and_then(|name| place_called(talk, Some(name))))
}

/// Where the files are, and where they go.
fn both<'a>(work: &'a Work, input: &There<CopyFilesInput>) -> Result<(&'a Computer, &'a Computer), Failure> {
    let (talk, name) = (&work.talk.shown, &input.what.from);
    let to = input.place(work)?;
    let Some(from) = place_called(talk, Some(name)) else {
        let known: Vec<_> = talk.places().map(|place| format!("“{}”", place.name)).collect();
        let known = known.join(" and ");
        return Err(Failure(format!(
            "You have no folder on “{name}”, so there is nothing to copy. You have one on {known}"
        )));
    };
    if from.device_id == to.device_id {
        let why = "Both are the same computer. `computer` is where the files go";
        return Err(Failure(why.into()));
    }
    Ok((from, to))
}

fn selection(from: &Computer, input: &CopyFilesInput) -> Selection {
    let written = |paths: &[String]| paths.iter().map(|path| written_in(from, path)).collect();
    Selection { paths: written(&input.paths), replace: written(&input.replace) }
}

fn said(copied: &Copied, from: &str, to: &str) -> String {
    let Copied { new, changed, deleted, taken, differs: Differs { both, there, sets_off }, .. } = copied;
    let mut said = Vec::new();
    let mut say = |files: &[String], what: String| {
        if !files.is_empty() {
            said.push(format!("{what}\n{}", listed(files)));
        }
    };
    say(new, format!("New on “{to}” ({}):", new.len()));
    say(changed, format!("Changed on “{to}” ({}):", changed.len()));
    say(deleted, format!("Deleted on “{to}” ({}):", deleted.len()));
    say(
        both,
        "Not copied, because they are different on both and it isn't clear which one is newer. If one side only has an \
         older version, such as an earlier commit, name them in `replace`. If both have changes, bring them together:"
            .into(),
    );
    say(there, format!("Only changed on “{to}”, so they stayed like that. Copy them to “{from}” if it needs them:"));
    say(
        sets_off,
        "Not copied, because other programs run what is in them without asking. Name them in `paths` if they're needed:"
            .into(),
    );
    let left: Vec<_> = taken.left.iter().map(|FileLeft { path, why }| format!("{path}: {why}")).collect();
    say(&left, "Not copied:".into());
    if said.is_empty() {
        said.push("Nothing to copy: both are the same already, except for what .gitignore leaves out".into());
    }
    said.join("\n\n")
}

fn listed(files: &[String]) -> String {
    const MOST: usize = 40;
    let mut lines: Vec<_> = files.iter().take(MOST).map(|file| format!("- {file}")).collect();
    if files.len() > MOST {
        lines.push(format!("- and {} more", files.len() - MOST));
    }
    lines.join("\n")
}
