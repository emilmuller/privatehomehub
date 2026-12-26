//! What a new version does before anybody uses it.
//!
//! It has opened the databases by then and changed them to its own needs. If anything here fails, the old version comes
//! back, together with the data as it was. So this is the moment to look at everything that could turn out to be broken
//! later, when people have changed something and there is no way back.

use std::{fs, path::Path};

use anyhow::bail;
use hub_agent::{Hands, HubRequest};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{databases::Databases, hands::Inside};

/// Something that does not work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trouble {
    /// For whom. Nobody means that it is about the whole home.
    pub user: Option<Uuid>,
    /// Which part, such as a column or a question. Two versions tell by this whether they mean the same, so it stays as
    /// it is.
    pub part: String,
    /// For the owner. Says nothing about what is in the home.
    pub what: String,
    /// The hub has no such address, so the list below is wrong and not the home. Nobody misses an update for that, but the
    /// tests find it.
    #[serde(default)]
    pub is_unknown: bool,
}

impl Trouble {
    fn new(user: Option<Uuid>, part: impl Into<String>, what: String) -> Self {
        Self { user, part: part.into(), what, is_unknown: false }
    }
}

/// What did not work in the old version either.
const KNOWN: &str = "updates/troubles.json";

/// Something out of every part of the home, by the crate that knows it. Everybody gets an answer to all of it, also when
/// there is nothing yet, and none of it costs anything or changes something.
const FIRST_QUESTIONS: &[(&str, &[&str])] = &[
    // The hub asks in the name of the assistant, which cannot see the accounts themselves.
    ("hub-accounts", &["/accounts/services"]),
    ("hub-add-ons", &["/add-ons"]),
    (
        "hub-agent",
        &[
            "/ai/status",
            "/ai/conversations",
            "/ai/schedules",
            "/ai/ideas",
            "/ai/skills",
            "/ai/permissions",
            "/ai/notifications",
        ],
    ),
    ("hub-apps", &["/apps"]),
    ("hub-calendar", &["/calendars", "/calendar/providers"]),
    ("hub-changes", &["/activity?time_zone=UTC", "/changes?time_zone=UTC"]),
    ("hub-contacts", &["/contacts"]),
    ("hub-facts", &["/facts?person=00000000-0000-0000-0000-000000000000"]),
    ("hub-features", &["/features"]),
    // Asking for the day makes the AI write about it. What it is made of comes from the others.
    ("hub-day", &[]),
    (
        "hub-files",
        &[
            "/folders",
            "/files?space=home",
            "/files?space=private",
            "/files/recent",
            "/files/tree",
            "/trash",
            "/photos",
            "/background",
            "/photos/home?today=2026-12-24",
            "/photos/order",
            "/photos/people",
            "/photos/contacts",
            "/albums",
        ],
    ),
    ("hub-front", &["/home/page?time_zone=UTC&is_check=true"]),
    ("hub-home", &["/people", "/home/location", "/restore-points"]),
    ("hub-homes", &["/homes"]),
    // They belong to the programs of the assistant, which ask for them by themselves.
    ("hub-libraries", &[]),
    ("hub-mail", &["/mail/mailboxes", "/mail/counts", "/mail/drafts"]),
    ("hub-messages", &["/chats", "/chats/archive", "/chats/contacts", "/chats/calls", "/old-chats"]),
    ("hub-notice", &["/notices?time_zone=UTC"]),
    ("hub-papers", &["/papers"]),
    ("hub-plugins", &["/house", "/plugins"]),
    ("hub-posts", &["/posts"]),
    ("hub-projects", &["/ai/projects"]),
    ("hub-screens", &["/screens", "/arrangement", "/customizations"]),
    ("hub-sources", &["/sources"]),
    // Its tasks are on the page To-do, which belongs to the screens, and the mail shows them as well.
    ("hub-to-dos", &[]),
    ("hub-vault", &["/me", "/devices", "/people/pictures"]),
    ("hub-wiki", &["/wiki", "/wiki/history", "/wiki/memos?of=home", "/wiki/memos?of=private", "/wiki/questions"]),
];

/// Paths that show something of every part of the home, to whoever asks.
pub fn first_questions() -> impl Iterator<Item = &'static str> {
    FIRST_QUESTIONS.iter().flat_map(|(_, questions)| *questions).copied()
}

/// Looks at everything once with the eyes of everybody who lives here.
pub async fn troubles(inside: &Inside, databases: &Databases) -> anyhow::Result<Vec<Trouble>> {
    let mut troubles = Vec::new();
    let mut lacks = |user, missing: Vec<String>| {
        let trouble = |part: String| Trouble::new(user, part.clone(), format!("Missing in the database: {part}"));
        troubles.extend(missing.into_iter().map(trouble));
    };
    lacks(None, databases.home.missing_parts().await?);
    for (user, _) in databases.vault.owners().await? {
        // Changes this one as well, which otherwise happens when somebody comes in.
        lacks(Some(user), databases.private_homes.open(user).await?.home.missing_parts().await?);
    }
    for (user, _) in databases.vault.owners().await? {
        for question in first_questions() {
            let request = HubRequest { method: "GET", path: question.into(), body: None };
            let trouble = match inside.ask(user, request).await {
                // Some things are only for the owner, who is asked as well.
                Ok((200 | 403, _)) => continue,
                Ok((status, _)) => {
                    let what = format!("Couldn't load {question}: error {status}");
                    // Each of these asks for a list or a page that is always there, so nothing else can be not found.
                    Trouble { is_unknown: matches!(status, 404 | 405), ..Trouble::new(Some(user), question, what) }
                }
                Err(error) => Trouble::new(Some(user), question, format!("Couldn't load {question}: {error:#}")),
            };
            troubles.push(trouble);
        }
    }
    Ok(troubles)
}

/// Before the old version goes. The AI may change tables as well, so something can be broken that no version is to blame
/// for. That must not keep a home from ever getting a new one.
pub fn remember(data: &Path, troubles: &[Trouble]) -> anyhow::Result<()> {
    Ok(fs::write(data.join(KNOWN), serde_json::to_vec(troubles)?)?)
}

/// Fails if there is anything that worked in the old version.
pub fn is_no_worse(data: &Path, troubles: Vec<Trouble>) -> anyhow::Result<()> {
    let known: Vec<Trouble> =
        fs::read(data.join(KNOWN)).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
    let is_new = |trouble: &Trouble| !known.iter().any(|old| (old.user, &old.part) == (trouble.user, &trouble.part));
    let (unknown, troubles): (Vec<_>, Vec<_>) = troubles.into_iter().partition(|trouble| trouble.is_unknown);
    unknown.iter().for_each(|trouble| tracing::warn!("The self-check is out of date. {}", trouble.what));
    let new: Vec<Trouble> = troubles.into_iter().filter(is_new).collect();
    new.iter().for_each(|trouble| tracing::error!("{}", trouble.what));
    match new.into_iter().next() {
        Some(Trouble { what, .. }) => bail!(what),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_of_the_home_is_asked() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for part in fs::read_dir(crates).unwrap().flatten().filter(|part| part.path().join("migrations").is_dir()) {
            let name = part.file_name().into_string().unwrap();
            let is_asked = FIRST_QUESTIONS.iter().any(|(part, _)| *part == name);
            assert!(is_asked, "{name} has tables of its own. Which question shows that they still work?");
        }
    }

    #[test]
    fn every_question_has_an_answer() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut sources = Vec::new();
        let mut folders: Vec<_> = fs::read_dir(crates).unwrap().flatten().map(|part| part.path().join("src")).collect();
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                match entry.path() {
                    path if path.is_dir() => folders.push(path),
                    path => sources.push(fs::read_to_string(path).unwrap_or_default()),
                }
            }
        }
        // `.route("/status", get(status))`, and in the same file `.nest("/ai", routes)`.
        let named = |source: &str, call: &str| -> Vec<String> {
            let paths =
                source.split(call).skip(1).filter_map(|rest| rest.trim_start().strip_prefix('"')?.split_once('"'));
            paths.map(|(path, _)| path.to_owned()).collect()
        };
        let mut answered = std::collections::HashSet::new();
        for source in &sources {
            let within = named(source, ".nest(").pop().unwrap_or_default();
            answered.extend(named(source, ".route(").into_iter().map(|path| format!("{within}{path}")));
        }
        for question in FIRST_QUESTIONS.iter().flat_map(|(_, questions)| *questions) {
            let path = question.split('?').next().unwrap();
            assert!(answered.contains(path), "the hub has no {path}. What shows now that this part works?");
        }
    }

    #[test]
    fn only_what_worked_before_counts() {
        let data = tempfile::tempdir().unwrap();
        fs::create_dir(data.path().join("updates")).unwrap();
        let trouble = |part: &str, what: &str| Trouble::new(None, part, what.into());
        assert!(is_no_worse(data.path(), vec![trouble("/papers", "error 500")]).is_err());
        remember(data.path(), &[trouble("/papers", "error 500")]).unwrap();
        // The new version may say it in other words.
        is_no_worse(data.path(), vec![trouble("/papers", "no answer")]).unwrap();
        is_no_worse(data.path(), vec![]).unwrap();
        let worse = vec![trouble("/papers", "error 500"), trouble("/photos", "no photos")];
        assert_eq!(is_no_worse(data.path(), worse).unwrap_err().to_string(), "no photos");
        let gone = Trouble { is_unknown: true, ..trouble("/calendar/accounts", "error 404") };
        is_no_worse(data.path(), vec![gone]).unwrap();
    }
}
