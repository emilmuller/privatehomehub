//! Work that goes on at another computer: makes a folder there like the one here, without losing anything on either side.
//!
//! The hub remembers what was in the files of both folders when they were the same. So it knows on which side something has
//! changed since, and never takes an old version for a new one. It works without git, and also for what isn't committed yet.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use hub_protocol::{
    Bytes,
    ai::{
        Computer,
        computers::{Ask, FileInFolder, FileToTake, FilesTaken, FilesThere, Step},
    },
};
use sqlx::types::Json;

use crate::{
    account::Account,
    computers::{NotDone, understood},
    tools::runs_by_itself,
};

/// More than this at once is for a drive, not for the network.
const LARGEST: u64 = 4 * 1024 * 1024 * 1024;

/// What was in each file.
type Contents = BTreeMap<String, Bytes>;

/// What the AI wants to have copied.
#[derive(Debug, Default)]
pub struct Selection {
    /// Files and folders, as [`written_in`] returns them. Everything that `.gitignore` doesn't leave out if there are none.
    pub paths: Vec<String>,
    /// Those that may be replaced whatever has happened to them there. An empty one stands for all.
    pub replace: Vec<String>,
}

impl Selection {
    fn has(&self, path: &str) -> bool {
        self.paths.is_empty() || is_in(path, &self.paths)
    }
}

/// How a copy went, for the AI.
#[derive(Debug, Default)]
pub struct Copied {
    pub new: Vec<String>,
    pub changed: Vec<String>,
    pub deleted: Vec<String>,
    pub taken: FilesTaken,
    /// What stayed as it was at the other computer.
    pub differs: Differs,
    /// Nothing private of the person can be in either folder.
    pub is_all_own: bool,
}

/// What isn't the same afterwards, and why.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Differs {
    /// Changed on both sides.
    pub both: Vec<String>,
    /// Only changed there.
    pub there: Vec<String>,
    /// Other programs start what is in them, so somebody has to name them.
    pub sets_off: Vec<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    files: Vec<FileToTake>,
    differs: Differs,
}

/// Whether a path is one of these or lies in one of them.
fn is_in(path: &str, places: &[String]) -> bool {
    places.iter().any(|place| {
        place.is_empty()
            || path.strip_prefix(place.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// Whether it names a place on purpose where other programs start what they find.
pub fn sets_off(place: &str) -> bool {
    runs_by_itself(&format!("{place}/"))
}

/// A path in the folder of a computer, the way that computer writes it. Empty for the folder itself.
pub fn written_in(place: &Computer, path: &str) -> String {
    let tidy = |path: &str| {
        let path = path.trim().replace('\\', "/");
        path.split('/').filter(|part| !matches!(*part, "" | ".")).collect::<Vec<_>>().join("/")
    };
    let (written, folder) = (tidy(path), tidy(&place.folder));
    let starts_in_it = written.get(..folder.len()).is_some_and(|start| match place.platform.as_str() {
        "windows" => start.eq_ignore_ascii_case(&folder),
        _ => start == folder && path.trim().starts_with('/'),
    });
    match written.get(folder.len()..).filter(|rest| starts_in_it && (rest.is_empty() || rest.starts_with('/'))) {
        Some(rest) => rest.trim_start_matches('/').to_owned(),
        None => written,
    }
}

/// `last` is how the files were when both sides were the same.
fn plan(here: &Contents, there: &Contents, last: &Contents, select: &Selection) -> Plan {
    let mut plan = Plan::default();
    let gone = last.keys().filter(|path| select.has(path));
    let named: Vec<_> = select.paths.iter().filter(|path| sets_off(path)).cloned().collect();
    for path in here.keys().chain(gone).collect::<BTreeSet<_>>() {
        let (now, other, last) = (here.get(path), there.get(path), last.get(path));
        if now == other {
            continue;
        }
        let differs = &mut plan.differs;
        if other != last && !is_in(path, &select.replace) {
            match now == last {
                true => differs.there.push(path.clone()),
                false => differs.both.push(path.clone()),
            }
        } else if runs_by_itself(path) && !is_in(path, &named) {
            differs.sets_off.push(path.clone());
        } else {
            plan.files.push(FileToTake { path: path.clone(), before: other.cloned(), after: now.cloned() });
        }
    }
    plan
}

fn contents(files: Vec<FileInFolder>) -> Contents {
    files.into_iter().map(|file| (file.path, file.content)).collect()
}

/// One side of a copy: the computer and the folder.
type Side = (String, String);

impl Account {
    /// Asks a computer what is in its folder.
    async fn compare(self: &Arc<Self>, place: &Computer, paths: Vec<String>) -> Result<FilesThere, NotDone> {
        let ask = Ask::Compare { folder: place.folder.clone(), paths };
        Ok(understood(self.ask_computer(place.device_id, ask).await?)?)
    }

    /// Makes the folder of one computer like the one of another, or the places in it that are named.
    pub async fn copy_files(
        self: &Arc<Self>,
        from: &Computer,
        to: &Computer,
        select: &Selection,
        step: Step,
    ) -> Result<Copied, NotDone> {
        let (from_there, to_there) =
            futures::try_join!(self.compare(from, select.paths.clone()), self.compare(to, select.paths.clone()))?;
        let is_all_own = from_there.is_all_own && to_there.is_all_own;
        let mut sizes: HashMap<_, _> = from_there.files.iter().map(|file| (file.path.clone(), file.size)).collect();
        let (mut here, mut there) = (contents(from_there.files), contents(to_there.files));
        let sides = [self.side(from).await?, self.side(to).await?];
        let last = self.last_copy(&sides).await?;
        // What was deleted since the last time is no mistake.
        let was_there = |place: &String| last.keys().any(|path| is_in(path, std::slice::from_ref(place)));
        let nowhere: Vec<_> = from_there.missing.into_iter().filter(|path| !was_there(path)).collect();
        if !nowhere.is_empty() {
            return Err(NotDone::Wrong(format!("There is no {} on “{}”", nowhere.join(", "), from.name)));
        }
        // A side may leave out what somebody has once copied by its name, and that must not look as if it had been deleted.
        let known: BTreeSet<_> = last.keys().filter(|path| select.has(path)).collect();
        let unclear: Vec<_> =
            known.iter().filter(|path| !here.contains_key(**path)).map(|path| path.to_string()).collect();
        if !unclear.is_empty() {
            let files = self.compare(from, unclear).await?.files;
            sizes.extend(files.iter().map(|file| (file.path.clone(), file.size)));
            here.extend(contents(files));
        }
        let replaced = here.keys().filter(|path| is_in(path, &select.replace));
        let unclear: BTreeSet<_> = known.iter().copied().chain(replaced).collect();
        let unclear: Vec<_> = unclear.into_iter().filter(|path| !there.contains_key(*path)).cloned().collect();
        if !unclear.is_empty() {
            there.extend(contents(self.compare(to, unclear).await?.files));
        }

        let Plan { files, differs } = plan(&here, &there, &last, select);
        let coming = files.iter().filter(|file| file.after.is_some());
        let size: u64 = coming.filter_map(|file| sizes.get(&file.path)).sum();
        if size > LARGEST {
            let size = size / (1024 * 1024 * 1024);
            return Err(NotDone::Wrong(format!(
                "That would be {size} GB, which is too much. Name what is needed there"
            )));
        }
        let taken = match files.is_empty() {
            true => FilesTaken::default(),
            false => self.pass_on(from, to, files.clone(), size, is_all_own, step).await?,
        };
        let is_left = |path: &str| taken.left.iter().any(|left| left.path == path);
        let done: Vec<_> = files.into_iter().filter(|file| !is_left(&file.path)).collect();
        for FileToTake { path, after, .. } in &done {
            match after {
                Some(content) => drop(there.insert(path.clone(), content.clone())),
                None => drop(there.remove(path)),
            }
        }
        let gone = known.into_iter().filter(|path| !here.contains_key(*path) && !there.contains_key(*path));
        let same = here
            .iter()
            .filter(|(path, content)| there.get(*path) == Some(*content) && last.get(*path) != Some(*content));
        self.remember_copy(&sides, same.collect(), gone.collect()).await?;

        let mut copied = Copied { taken, differs, is_all_own, ..Copied::default() };
        for FileToTake { path, before, after } in done {
            let list = match (before, after) {
                (_, None) => &mut copied.deleted,
                (None, _) => &mut copied.new,
                _ => &mut copied.changed,
            };
            list.push(path);
        }
        Ok(copied)
    }

    async fn side(&self, place: &Computer) -> anyhow::Result<Side> {
        let machine = self.about_computer(place.device_id).await?.machine;
        let machine = if machine.is_empty() { place.device_id.to_string() } else { machine };
        Ok((machine, place.folder.clone()))
    }

    /// How the files were when they were the same on both sides, in whichever direction somebody copied.
    async fn last_copy(&self, sides: &[Side; 2]) -> anyhow::Result<Contents> {
        let [one, other] = in_order(sides);
        let last: Option<Json<Contents>> = sqlx::query_scalar(
            "select files from copies
             where one_machine = $1 and one_folder = $2 and other_machine = $3 and other_folder = $4",
        )
        .bind(&one.0)
        .bind(&one.1)
        .bind(&other.0)
        .bind(&other.1)
        .fetch_optional(&self.books.pool)
        .await?;
        Ok(last.unwrap_or_default().0)
    }

    async fn remember_copy(
        &self,
        sides: &[Side; 2],
        same: BTreeMap<&String, &Bytes>,
        gone: Vec<&String>,
    ) -> anyhow::Result<()> {
        if same.is_empty() && gone.is_empty() {
            return Ok(());
        }
        let [one, other] = in_order(sides);
        sqlx::query(
            "insert into copies (one_machine, one_folder, other_machine, other_folder, files)
             values ($1, $2, $3, $4, $5)
             on conflict (one_machine, one_folder, other_machine, other_folder)
             do update set files = (copies.files || excluded.files) - $6::text[], copied_at = now()",
        )
        .bind(&one.0)
        .bind(&one.1)
        .bind(&other.0)
        .bind(&other.1)
        .bind(Json(same))
        .bind(gone)
        .execute(&self.books.pool)
        .await?;
        // Without it, nothing is lost. It only takes a question more.
        sqlx::query("delete from copies where copied_at < now() - interval '1 year'").execute(&self.books.pool).await?;
        Ok(())
    }
}

fn in_order([one, other]: &[Side; 2]) -> [&Side; 2] {
    if one <= other { [one, other] } else { [other, one] }
}

#[cfg(test)]
mod tests {
    use hub_protocol::ai::Freedom;
    use uuid::Uuid;

    use super::*;

    fn known(files: &[(&str, u8)]) -> Contents {
        files.iter().map(|(path, content)| ((*path).to_owned(), vec![*content].into())).collect()
    }

    fn selected(paths: &[&str], replace: &[&str]) -> Selection {
        let owned = |paths: &[&str]| paths.iter().map(|path| (*path).to_owned()).collect();
        Selection { paths: owned(paths), replace: owned(replace) }
    }

    #[test]
    fn only_what_is_newer_goes_to_the_other_side() {
        let here = known(&[("both", 2), ("here", 2), ("new", 1), ("same", 1), ("there", 1), (".husky/pre-push", 1)]);
        let there = known(&[("both", 3), ("here", 1), ("same", 1), ("there", 2), ("gone", 1), ("kept", 2), ("own", 1)]);
        let last = known(&[("both", 1), ("here", 1), ("same", 1), ("there", 1), ("gone", 1), ("kept", 1), ("old", 1)]);
        let went = |select: &Selection| {
            let Plan { files, differs } = plan(&here, &there, &last, select);
            let files: Vec<_> = files.into_iter().map(|file| (file.path, file.after.is_some())).collect();
            (files, differs)
        };
        let all = |files: &[(&str, bool)]| files.iter().map(|(path, is)| ((*path).to_owned(), *is)).collect::<Vec<_>>();
        let (files, differs) = went(&selected(&[], &[]));
        assert_eq!(files, all(&[("gone", false), ("here", true), ("new", true)]));
        assert_eq!(differs.both, ["both", "kept"]);
        assert_eq!(differs.there, ["there"]);
        assert_eq!(differs.sets_off, [".husky/pre-push"]);

        let (files, differs) = went(&selected(&[], &["both"]));
        assert_eq!(files.len(), 4);
        assert_eq!(differs.both, ["kept"]);
        let (files, differs) = went(&selected(&[], &[""]));
        assert_eq!(files.len(), 6);
        assert!(differs.both.is_empty() && differs.there.is_empty());

        // What is named counts, and nothing else is missed.
        let here = known(&[(".husky/pre-push", 1), ("src/new", 1)]);
        let select = selected(&[".husky", "src"], &[]);
        let Plan { files, differs } = plan(&here, &known(&[]), &last, &select);
        assert_eq!(files.iter().map(|file| &*file.path).collect::<Vec<_>>(), [".husky/pre-push", "src/new"]);
        assert_eq!(differs, Differs::default());
    }

    #[test]
    fn paths_are_written_as_the_computer_does() {
        let place = |folder: &str, platform: &str| Computer {
            device_id: Uuid::nil(),
            name: String::new(),
            folder: folder.into(),
            platform: platform.into(),
            freedom: Freedom::Files,
            is_own: false,
        };
        let pc = place(r"C:\Users\Bob\shop", "windows");
        assert_eq!(written_in(&pc, r"c:\users\bob\shop\src\main.rs"), "src/main.rs");
        assert_eq!(written_in(&pc, r".\src\"), "src");
        assert_eq!(written_in(&pc, r"C:\Users\Bob\shopping"), "C:/Users/Bob/shopping");
        let mac = place("/Users/bob/shop", "macos");
        assert_eq!(written_in(&mac, "/Users/bob/shop/App"), "App");
        assert_eq!(written_in(&mac, "."), "");
        assert_eq!(written_in(&mac, "../garden"), "../garden");
    }
}
