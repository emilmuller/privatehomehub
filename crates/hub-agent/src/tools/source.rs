//! How the app and the hub work. Their own source code says so, in exactly the version that runs, see [`hub_source_code`].
//!
//! People ask how something is done, why the hub did something, or for a feature that is there already under another name.
//! What the AI remembers from its training knows nothing of that, and a guess sends them to a page that doesn't exist.

use std::fmt::Write;

use hub_protocol::{
    Me, Role,
    customize::{ArrangedPage, SETTINGS, built_in},
};
use hub_source_code::{Code, File, Found};
use hub_words::{listed, shortened};
use serde_json::Value;

use super::{Failure, Work, open::Asked, open::Opened};
use crate::{account::WorksFor, deeds::HubRequest, notes, secrecy::Secrecy};

/// The place in [`super::open`] that this is, with the path of a file or folder behind a slash.
pub(super) const PLACE: &str = "source_code";
/// Characters of a file at once. The next ones are one step away, and most questions need only a few lines.
const AT_ONCE: usize = 16_000;
/// Of a file that is longer, so much of its beginning.
const BEGINNING: usize = 2_000;
/// Items of an outline. Whoever needs more of them looks for words.
const MOST_ITEMS: usize = 150;
/// Files that are only named because they have some of the words, too.
const MOST_OTHERS: usize = 10;

/// The first line of what the AI is told together with the first thing that it looks up here. It gets that once in a
/// conversation.
const MARK: &str = "[Before you answer from the source code]";

const HOW_TO_ANSWER: &str = "\
This is the app and the hub that {whom} uses, in the version that runs here. You look things up in it, and they hear how it \
works for them:
- Say the way there with the words that they see, such as Settings > Updates. Those stand in quotes in the crates that end \
with -ui and in hub-desktop, and what is on the page To-do in crates/hub-screens/src/to_do.js. Say nothing of code, files or names in \
it, unless they ask for that.
- What is in the code may not be there for them: some of it is only for administrators, only for some systems, off until \
someone turns it on, or only there once they have something to do it with. So read the lines around it before you send \
them there, and look with your tools how it is here.
- If you can do it for them, offer that, too.";

/// What is asked about, and the words that are looked for.
pub(super) async fn read(work: &Work, path: &str, asked: &Asked<'_>) -> Result<Opened, Failure> {
    let source = work.account.hub.source_code.clone();
    let (path, room) = (path.trim_matches('/').to_owned(), asked.room().min(AT_ONCE));
    let (find, line) = (asked.find.map(str::to_owned), asked.line);
    let title = match &find {
        _ if path.is_empty() => String::new(),
        _ => path.rsplit('/').next().unwrap_or_default().to_owned(),
    };
    // It is unpacked and searched each time, which takes a small computer long enough to hold up others.
    let look = move || Ok::<_, anyhow::Error>(shown(&source.open()?, &path, find.as_deref(), line, room));
    let text = tokio::task::spawn_blocking(look).await??.map_err(Failure)?;
    let (told, secrecy) = how_to_answer(work).await?;
    Ok(Opened::new(told + &text, secrecy).titled("Checking how the app works", title))
}

/// Opens it if a file or a folder has this path. The AI sees such paths in the code and in what it finds there.
pub(super) async fn by_path(work: &Work, path: &str, asked: &Asked<'_>) -> Result<Option<Opened>, Failure> {
    let path = path.trim_matches('/');
    let is_one = !path.contains(char::is_whitespace) && (path.contains('/') || path.ends_with(".md"));
    if !is_one || !has(work, path).await? {
        return Ok(None);
    }
    read(work, path, asked).await.map(Some)
}

async fn has(work: &Work, path: &str) -> Result<bool, Failure> {
    let (source, path) = (work.account.hub.source_code.clone(), path.to_owned());
    Ok(tokio::task::spawn_blocking(move || Ok::<_, anyhow::Error>(source.open()?.has(&path))).await??)
}

/// Where in the source code something belongs, for a feature request: the `paths` that are there. If there is none, it says
/// what has to do with these words.
pub(super) async fn check(work: &Work, paths: &[String], words: String) -> Result<Vec<String>, Failure> {
    let source = work.account.hub.source_code.clone();
    let paths: Vec<String> = paths.iter().map(|path| plain(path).to_owned()).collect();
    let look = move || {
        let code = source.open()?;
        let there: Vec<String> = paths.into_iter().filter(|path| !path.is_empty() && code.has(path)).collect();
        let found = if there.is_empty() { places(&code, &words, "") } else { String::new() };
        anyhow::Ok((there, found))
    };
    match tokio::task::spawn_blocking(look).await? {
        // Whoever has none of it can still say what is missing.
        Err(error) => {
            tracing::warn!("The source code can't be read: {error:#}");
            Ok(Vec::new())
        }
        Ok((there, found)) if there.is_empty() => Err(Failure(format!(
            "Nothing was noted yet, because source_code has no such file or folder. Look first whether the app does this \
             already, maybe under another name. If so, tell them how. Otherwise, note it again with the files or folders it \
             belongs to. This has to do with it:\n\n{found}"
        ))),
        Ok((there, _)) => Ok(there),
    }
}

/// The path without the name of the place in front of it.
fn plain(path: &str) -> &str {
    let path = path.trim();
    path.strip_prefix(PLACE).unwrap_or(path).trim_matches('/')
}

/// What is known about whoever asks that the code can't say, once in a conversation.
async fn how_to_answer(work: &Work) -> Result<(String, Secrecy), Failure> {
    if !work.is_elsewhere() && notes::has_heard(work, MARK).await? {
        return Ok((String::new(), Secrecy::Open));
    }
    work.has_heard_now(MARK.into());
    let (whom, here, secrecy) = match &work.account.works_for {
        WorksFor::Person { user, .. } if !work.is_outside => {
            let name = work.account.whom().await?;
            let (here, secrecy) = for_them(work, *user, &name).await?;
            (name, here, secrecy)
        }
        WorksFor::Person { .. } => (work.account.whom().await?, String::new(), Secrecy::Open),
        _ => ("the family".into(), String::new(), Secrecy::Open),
    };
    Ok((format!("{MARK}\n{}{here}\n\n", HOW_TO_ANSWER.replace("{whom}", &whom)), secrecy))
}

/// What they may do, and what is different about their pages. Nobody else has to know the latter.
async fn for_them(work: &Work, user: uuid::Uuid, name: &str) -> Result<(String, Secrecy), Failure> {
    let Some(hands) = work.account.hub.hands() else { return Ok((String::new(), Secrecy::Open)) };
    let ask = async |path: &str| -> anyhow::Result<Value> {
        Ok(hands.ask(user, HubRequest { method: "GET", path: path.into(), body: None }).await?.1)
    };
    let (me, pages) = tokio::try_join!(ask("/me"), ask("/arrangement/pages"))?;
    let me: Me = serde_json::from_value(me)?;
    let pages: Vec<ArrangedPage> = serde_json::from_value(pages)?;
    let mut text = match me.role {
        role if role.is_in_charge() => format!("\n- {name} is an administrator of this hub."),
        Role::Child => format!("\n- {name} has the account of a child, and is no administrator of this hub."),
        _ => format!("\n- {name} is no administrator of this hub."),
    };
    let differences = differences(&pages);
    if differences.is_empty() {
        return Ok((text, Secrecy::Open));
    }
    write!(text, "\n- In their menu, {}. Settings > Customize has all pages.", listed(differences))?;
    Ok((text, Secrecy::Own))
}

/// What our own pages are called instead, and which ones are hidden.
fn differences(pages: &[ArrangedPage]) -> Vec<String> {
    let ours = pages.iter().filter(|page| page.key != SETTINGS);
    let ours = ours.filter_map(|page| Some((built_in(&page.key)?.name, page)));
    ours.filter_map(|(name, page)| match (page.name == name, page.hidden) {
        (true, false) => None,
        (true, true) => Some(format!("{name} is hidden")),
        (false, false) => Some(format!("{name} is called “{}”", page.name)),
        (false, true) => Some(format!("{name} is called “{}” and hidden", page.name)),
    })
    .collect()
}

/// What the AI gets to see of the file or folder with this path.
fn shown(code: &Code, path: &str, find: Option<&str>, line: Option<usize>, room: usize) -> Result<String, String> {
    if !path.is_empty() && !code.has(path) {
        return Err(format!("There is no {PLACE}/{path}. Open {PLACE} with find to see where something is"));
    }
    Ok(match (find, code.file(path)) {
        (Some(words), _) => places(code, words, path),
        (None, Some(file)) => part(file, line, room),
        (None, None) => list(code, path),
    })
}

/// Where these words are in a file, or in all files of a folder.
fn places(code: &Code, words: &str, below: &str) -> String {
    let finds = code.find(words, below);
    if finds.found.is_empty() {
        return "None of these words is there. Try others, in English, such as those that the app would show.".into();
    }
    let mut text = String::new();
    for Found { file, places } in &finds.found {
        text += &heading(file);
        for (nr, line) in places.iter().flat_map(|place| &place.lines) {
            text += &format!("{nr}: {line}\n");
        }
        text.push('\n');
    }
    match &finds.others[..] {
        [] => text += "[Open one with line to read on there.]",
        others => {
            let more = others.len().saturating_sub(MOST_OTHERS);
            let named = others.iter().take(MOST_OTHERS).copied().collect::<Vec<_>>().join(", ");
            let more = if more > 0 { format!(" and {more} more files") } else { String::new() };
            text += &format!(
                "[Some of the words are also in {named}{more}. Open a file with line to read on there, or a folder with find \
                 to look only in it.]"
            );
        }
    }
    text
}

fn heading(file: &File) -> String {
    match file.about() {
        about if about.is_empty() => format!("# {PLACE}/{}\n", file.path),
        about => format!("# {PLACE}/{}: {}\n", file.path, shortened(&about, 160)),
    }
}

/// A file from a line on, or its beginning and what is where.
fn part(file: &File, line: Option<usize>, room: usize) -> String {
    let count = file.text.lines().count();
    let is_all = line.is_none() && file.text.chars().count() <= room;
    let first = line.unwrap_or(1).max(1);
    let mut left = if is_all || line.is_some() { room } else { BEGINNING.min(room) };
    let mut text = format!("{}{count} lines", heading(file));
    if first > count {
        return text + ", so there is nothing from there on";
    }
    text += &if first > 1 { format!(", from line {first}:\n\n") } else { ":\n\n".into() };
    let mut next = None;
    for (nr, line) in (1..).zip(file.text.lines()).skip(first - 1) {
        let length = line.chars().count() + 1;
        if length > left {
            // One that never fits would never end.
            if nr == first {
                text += &line.chars().take(left).collect::<String>();
                text += "…\n";
                next = (nr < count).then_some(nr + 1);
            } else {
                next = Some(nr);
            }
            break;
        }
        left -= length;
        text += line;
        text.push('\n');
    }
    let Some(next) = next else { return text };
    text += &format!("\n[It goes on with line {next}.]\n");
    if line.is_none() {
        let items = file.outline();
        let shown = items.iter().take(MOST_ITEMS);
        let shown: String = shown.map(|item| format!("{}: {}\n", item.line, item.text)).collect();
        if !shown.is_empty() {
            text += &format!("\n# What is where\n{shown}");
        }
        if items.len() > MOST_ITEMS {
            text += "[There is more. Use find to get to the right line.]\n";
        }
    }
    text
}

fn list(code: &Code, folder: &str) -> String {
    let mut text = match folder {
        "" => format!(
            "# All of the source code\nLook with find for the words that the app would show, or that people would use for \
             it. {PLACE}/docs/architecture.md says how the parts fit together, and {PLACE}/NEWS.md what is new. Every folder \
             in crates is one part, listed in {PLACE}/crates.\n"
        ),
        folder => format!("# {PLACE}/{folder}\n"),
    };
    for entry in code.list(folder) {
        let name = entry.path.rsplit('/').next().unwrap_or(entry.path);
        let count = entry.files.map(|count| format!("/ ({count} files)")).unwrap_or_default();
        let about = if entry.about.is_empty() { String::new() } else { format!(": {}", shortened(&entry.about, 120)) };
        text += &format!("- {name}{count}{about}\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code() -> Code {
        let file = |path: &str, text: String| File { path: path.into(), text };
        let long: String = (1..400).map(|nr| format!("    let cake_{nr} = bake({nr}); // of many\n")).collect();
        Code::new(vec![
            file("README.md", "# Private Home Hub\n".into()),
            file(
                "crates/hub-cakes-ui/src/lib.rs",
                "//! What people see of cakes.\n\nbutton(\"Bake together\");\n".into(),
            ),
            file("crates/hub-cakes/src/lib.rs", format!("//! Bakes.\n\npub fn all() {{\n{long}}}\n\nfn last() {{}}\n")),
        ])
    }

    fn look(path: &str, find: Option<&str>, line: Option<usize>) -> String {
        shown(&code(), path, find, line, 3_000).unwrap()
    }

    #[test]
    fn it_finds_what_people_see() {
        let found = look("", Some("“bake together”"), None);
        assert!(
            found.starts_with("# source_code/crates/hub-cakes-ui/src/lib.rs: What people see of cakes\n3: button"),
            "{found}"
        );
        assert!(!found.contains("hub-cakes/src"), "{found}");
        assert!(look("crates/hub-cakes", Some("together"), None).starts_with("None of these words"));
    }

    #[test]
    fn a_long_file_is_read_bit_by_bit() {
        let short = look("README.md", None, None);
        assert_eq!(short, "# source_code/README.md: Private Home Hub\n1 lines:\n\n# Private Home Hub\n");
        let long = look("crates/hub-cakes/src/lib.rs", None, None);
        assert!(long.contains("\n3: pub fn all()\n405: fn last()"), "{long}");
        let Some((_, rest)) = long.split_once("It goes on with line ") else { panic!("{long}") };
        let next = rest.split('.').next().unwrap().parse().unwrap();
        let more = look("crates/hub-cakes/src/lib.rs", None, Some(next));
        assert!(more.contains(&format!("from line {next}:\n\n    let cake_{} =", next - 3)), "{more}");
        assert!(!more.contains("What is where") && more.chars().count() < 3_200, "{more}");
        assert!(look("README.md", None, Some(5)).contains("nothing from there on"));
    }

    #[test]
    fn folders_and_what_is_not_there() {
        let folder = look("crates", None, None);
        assert_eq!(folder, "# source_code/crates\n- hub-cakes-ui/ (1 files)\n- hub-cakes/ (1 files)\n");
        assert!(look("", None, None).contains("\n- README.md: Private Home Hub\n- crates/ (2 files)\n"));
        assert!(shown(&code(), "crates/none", None, None, 3_000).is_err());
        assert_eq!(plain(" source_code/crates/hub-cakes/ "), "crates/hub-cakes");
        assert_eq!(plain("crates/hub-cakes"), "crates/hub-cakes");
    }

    #[test]
    fn only_what_is_different_about_the_pages_is_said() {
        let page = |key: &str, name: &str, hidden| ArrangedPage {
            key: key.into(),
            name: name.into(),
            about: String::new(),
            screen: None,
            hidden,
        };
        let pages = [
            page("calendar", "Calendar", false),
            page("mail", "Post", false),
            page("map", "Map", true),
            page("screen/7", "Presents", true),
            page("settings", "Settings", false),
        ];
        assert_eq!(differences(&pages), ["Mail is called “Post”", "Map is hidden"]);
    }
}
