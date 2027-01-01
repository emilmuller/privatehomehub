//! Files that belong to a page, and pages that were written elsewhere, such as a skill that somebody shares.
//!
//! A skill is a page with instructions that apply when they fit. It can have files besides, which its text names by their
//! path: scripts, templates, longer explanations. They are a part of the page, so they have its versions, go where it goes
//! and are gone when it is.
//!
//! What is brought in stands on the page as if the person had written it who brought it, because the AI does what it says.
//! So nothing is ever brought in or updated without somebody who has read it and wants it. The page remembers where it is
//! from. An update changes what is different there, and leaves alone what people and the AI have changed here meanwhile.
//!
//! The pictures in the text of a page are such files too. They go when nothing shows them any more, and come back with the
//! line that does.
//!
//! Nothing on such a page comes from the databases by itself. A query or a program in it is only code to read, because the
//! person has said yes to a text.

use std::collections::BTreeSet;

use hub_protocol::{
    Bytes,
    skills::INCLUDED,
    wiki::{
        AppliesTo, BringWikiPage, SaveWikiPage, SaveWithPictures, SavedWikiPage, WikiFile, WikiFileCopy, WikiOrigin,
        pictures_in,
    },
};
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{
    Person, Result, Wiki, WikiError,
    edit::Draft,
    instructions::FOLDER,
    page::{Cover, Sight, known_as, written},
    refused, text,
};

/// Whoever needs more has a program and not a skill.
const MOST_FILES: usize = 500;
const LARGEST: usize = 20 * 1024 * 1024;
const LONGEST_PATH: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct PageFile {
    /// Such as `scripts/plan.py`, as the text of the page names it.
    pub path: String,
    #[sqlx(rename = "content")]
    pub bytes: Vec<u8>,
}

/// A page that was written elsewhere, as somebody wants to have it.
#[derive(Debug, Clone, PartialEq)]
pub struct Brought {
    /// The one that this is a newer version of. Nothing for a new page.
    pub page: Option<Uuid>,
    /// An update leaves the name as it is.
    pub name: String,
    pub about: String,
    pub text: String,
    /// For a skill, that is mostly [`AppliesTo::WhenItFits`].
    pub applies_to: AppliesTo,
    pub files: Vec<PageFile>,
    pub origin: Option<WikiOrigin>,
}

/// A page that is here already, and where it is from.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub page: Uuid,
    pub name: String,
    pub origin: WikiOrigin,
}

/// What a page gets besides its lines.
pub(crate) struct Besides<'a> {
    pub files: &'a [PageFile],
    pub origin: Option<WikiOrigin>,
    pub why: String,
}

impl Wiki {
    /// Brings in a page for somebody who has read it and wants it, or the newer version of one.
    pub async fn bring(&self, who: &Person, what: Brought) -> Result<Uuid> {
        let Brought { page, name, about, text, applies_to, files, origin } = what;
        check(&files)?;
        let applies_to = Some(applies_to);
        let new = SaveWikiPage {
            of: self.of(),
            id: None,
            folder: FOLDER.into(),
            name,
            about,
            always: false,
            applies_to,
            private: false,
            text,
            version: 0,
            shown: Vec::new(),
            sources: Vec::new(),
        };
        let change = match page {
            None => new,
            Some(page) => {
                let version = self.brought_as(page).await?;
                let lines = self.lines_of(page, Some(version)).await?;
                let then = self.cover_then(page, version).await?;
                // Whoever has turned a skill off since then, or on, wants that for the newer one as well.
                let is_changed = self.page_row(page).await?.cover.applies_to() != then.applies_to();
                SaveWikiPage {
                    id: Some(page),
                    applies_to: if is_changed { then.applies_to() } else { new.applies_to.clone() },
                    folder: then.folder,
                    name: then.name,
                    version: version as u32,
                    shown: lines.iter().filter(|line| !line.about).map(|line| line.number as u32).collect(),
                    ..new
                }
            }
        };
        let from = origin.as_ref().map(|origin| origin.from.as_str()).filter(|from| !from.is_empty());
        let from = match from {
            Some(from) if from.starts_with(INCLUDED) => " from the skills included with your hub".to_owned(),
            Some(from) => format!(" from {from}"),
            None => String::new(),
        };
        let why = format!("{}{from}", if page.is_some() { "Updated" } else { "Added" });
        Ok(self.save_with(who, &change, Some(Besides { files: &files, origin, why }), &[]).await?.page.card.id)
    }

    /// Saves what somebody wrote, with the pictures that they put into it.
    pub async fn save_with_pictures(&self, who: &Person, what: SaveWithPictures) -> Result<SavedWikiPage> {
        let pictures = copied(what.pictures);
        if let Some(other) = pictures.iter().find(|file| !is_picture(&file.path)) {
            return Err(refused(format!("“{}” isn't a picture", other.path)));
        }
        self.save_with(who, &what.page, None, &pictures).await
    }

    /// Brings in a page from another hub, with everything that belongs to it.
    pub async fn bring_along(&self, who: &Person, what: BringWikiPage) -> Result<SavedWikiPage> {
        let BringWikiPage { page, files, origin } = what;
        let files = copied(files);
        check(&files)?;
        let page = SaveWikiPage { id: None, version: 0, shown: Vec::new(), sources: Vec::new(), ..page };
        self.save_with(who, &page, Some(Besides { files: &files, origin, why: "Imported".into() }), &[]).await
    }

    /// The text of a page as it was when it was brought in the last time, to compare it with a newer one.
    pub async fn text_as_brought(&self, page: Uuid) -> Result<String> {
        let then = self.page(page, Some(self.brought_as(page).await? as u32), Sight::All).await?;
        Ok(text::write(
            &then.lines.iter().map(|line| text::Written { notes: Vec::new(), ..written(line) }).collect::<Vec<_>>(),
            &[],
        ))
    }

    /// The version with which a page got what it is from now.
    async fn brought_as(&self, page: Uuid) -> Result<i32> {
        let version: Option<i32> = sqlx::query_scalar(
            "select min(e.version) from edits e join pages p on p.id = e.page
             where p.id = $1 and p.gone_at is null and e.origin is not distinct from p.origin",
        )
        .bind(page)
        .fetch_one(&self.pool)
        .await?;
        version.ok_or(WikiError::NotFound)
    }

    /// Every page that was brought in, the oldest first.
    pub async fn brought(&self) -> Result<Vec<Known>> {
        let query = "select id, name, origin from pages where gone_at is null and origin is not null order by made_at";
        let known: Vec<(Uuid, String, Json<WikiOrigin>)> = sqlx::query_as(query).fetch_all(&self.pool).await?;
        Ok(known.into_iter().map(|(page, name, Json(origin))| Known { page, name, origin }).collect())
    }

    /// This name, or one like it with a number if there is such a page.
    pub async fn free_name(&self, name: &str) -> Result<String> {
        let taken: Vec<String> =
            sqlx::query_scalar("select known_as from pages where gone_at is null").fetch_all(&self.pool).await?;
        let mut name = name.to_owned();
        let first = name.clone();
        for number in 2.. {
            if !taken.contains(&known_as(&name)) {
                break;
            }
            name = format!("{first} {number}");
        }
        Ok(name)
    }

    /// Where a page was brought in from.
    pub async fn origin(&self, page: Uuid) -> Result<Option<WikiOrigin>> {
        Ok(self.page_row(page).await?.cover.origin.map(|Json(origin)| origin))
    }

    /// Everything that belongs to a page, with what is in it.
    pub async fn files(&self, page: Uuid, sight: Sight) -> Result<Vec<PageFile>> {
        let belongs = self.must_see(page, None, sight).await?;
        let query = "select path, content from page_files where page = $1 and gone_in is null order by path";
        let files: Vec<PageFile> = sqlx::query_as(query).bind(page).fetch_all(&self.pool).await?;
        Ok(files.into_iter().filter(|file| belongs.has(&file.path)).collect())
    }

    /// One of these, by its path, as it is now or was in an earlier version.
    pub async fn file(&self, page: Uuid, path: &str, version: Option<u32>, sight: Sight) -> Result<PageFile> {
        let version = version.map(|version| version as i32);
        if !self.must_see(page, version, sight).await?.has(path) {
            return Err(WikiError::NotFound);
        }
        let file = sqlx::query_as(
            "select path, content from page_files where page = $1 and path = $2
                 and case when $3::int is null then gone_in is null
                          else made_in <= $3 and (gone_in is null or gone_in > $3) end",
        );
        let file = file.bind(page).bind(path).bind(version).fetch_optional(&self.pool).await?;
        file.ok_or(WikiError::NotFound)
    }

    /// Whoever sees nothing of a page does not learn either what belongs to it.
    async fn must_see(&self, page: Uuid, version: Option<i32>, sight: Sight) -> Result<Belongs> {
        let row = self.page_row(page).await?;
        let seen = self.seen(self.lines_of(page, version).await?, sight, false).await?;
        if seen.lines.is_empty() {
            return Err(WikiError::NotFound);
        }
        Ok(Belongs::to(&row.cover, seen.lines.iter().map(|line| &*line.text)))
    }

    pub(crate) async fn files_of(&self, page: Uuid, version: Option<i32>) -> Result<Vec<WikiFile>> {
        let files: Vec<(String, i64)> = sqlx::query_as(
            "select path, octet_length(content)::bigint from page_files where page = $1
                 and case when $2::int is null then gone_in is null
                          else made_in <= $2 and (gone_in is null or gone_in > $2) end
             order by path",
        )
        .bind(page)
        .bind(version)
        .fetch_all(&self.pool)
        .await?;
        Ok(files.into_iter().map(|(path, size)| WikiFile { path, size: size as u64 }).collect())
    }
}

/// Which files of a page are there for whoever sees these lines of it.
pub(crate) struct Belongs {
    shown: BTreeSet<String>,
    /// A skill says in its own words what its files are for.
    all: bool,
}

impl Belongs {
    pub fn to<'a>(cover: &Cover, lines: impl Iterator<Item = &'a str>) -> Self {
        let shown = lines.flat_map(pictures_in).map(str::to_owned).collect();
        Self { shown, all: cover.applies_to().is_some_and(|applies_to| applies_to.is_skill()) }
    }

    /// A picture is part of the line that shows it, so nobody else learns that there is one.
    pub fn has(&self, path: &str) -> bool {
        self.all || !is_picture(path) || self.shown.contains(path)
    }
}

fn is_picture(path: &str) -> bool {
    let ending = path.rsplit_once('.').map(|(_, ending)| ending.to_lowercase());
    ending.is_some_and(|ending| ["jpg", "jpeg", "png", "webp", "gif"].contains(&&*ending))
}

fn copied(files: Vec<WikiFileCopy>) -> Vec<PageFile> {
    files.into_iter().map(|WikiFileCopy { path, content: Bytes(bytes) }| PageFile { path, bytes }).collect()
}

impl Draft {
    /// Adds the pictures that somebody put into the text.
    pub async fn take_pictures(&mut self, pictures: &[PageFile]) -> Result<()> {
        if pictures.is_empty() {
            return Ok(());
        }
        let mut files = self.files(None).await?;
        let new: Vec<_> = pictures.iter().filter(|picture| !files.contains(picture)).cloned().collect();
        files.extend(new);
        // Two with the same path are refused, because a line that is there already would show another one then.
        check(&files)?;
        self.has_files(&files).await
    }

    /// Takes away the pictures that no line shows any more, and brings back those that one shows again, such as when
    /// somebody undoes a change.
    pub async fn follow_pictures(&mut self) -> Result<()> {
        let belongs = Belongs::to(&self.page.cover, self.lines.iter().map(|line| &*line.text));
        if belongs.all {
            return Ok(());
        }
        let now = self.files(None).await?;
        let missing: Vec<&String> =
            belongs.shown.iter().filter(|path| !now.iter().any(|file| file.path == **path)).collect();
        let query = "select distinct on (path) path, content from page_files where page = $1 and path = any($2)
                     order by path, made_in desc";
        let former: Vec<PageFile> =
            sqlx::query_as(query).bind(self.page.id).bind(missing).fetch_all(&mut *self.tx).await?;
        let files: Vec<_> = now.into_iter().filter(|file| belongs.has(&file.path)).chain(former).collect();
        self.has_files(&files).await
    }

    /// From now on, exactly these files belong to the page.
    pub async fn has_files(&mut self, files: &[PageFile]) -> Result<()> {
        let query = "select path, content from page_files where page = $1 and gone_in is null";
        let before: Vec<PageFile> = sqlx::query_as(query).bind(self.page.id).fetch_all(&mut *self.tx).await?;
        let gone: Vec<&str> =
            before.iter().filter(|file| !files.contains(file)).map(|file| file.path.as_str()).collect();
        let new: Vec<&PageFile> = files.iter().filter(|file| !before.contains(file)).collect();
        if gone.is_empty() && new.is_empty() {
            return Ok(());
        }
        sqlx::query("update page_files set gone_in = $1 where page = $2 and gone_in is null and path = any($3)")
            .bind(self.version())
            .bind(self.page.id)
            .bind(gone)
            .execute(&mut *self.tx)
            .await?;
        for PageFile { path, bytes } in new {
            sqlx::query("insert into page_files (page, path, content, made_in) values ($1, $2, $3, $4)")
                .bind(self.page.id)
                .bind(path)
                .bind(bytes)
                .bind(self.version())
                .execute(&mut *self.tx)
                .await?;
        }
        self.has_changed();
        Ok(())
    }

    /// Makes the files as they were before this version, as far as nobody has changed them since. Says whether some stayed
    /// as they are.
    pub async fn files_before(&mut self, version: i32) -> Result<bool> {
        let (before, then) = (self.files(Some(version - 1)).await?, self.files(Some(version)).await?);
        let mut now = self.files(None).await?;
        let mut has_stayed = false;
        let paths: BTreeSet<&str> = before.iter().chain(&then).map(|file| file.path.as_str()).collect();
        for path in paths {
            let at = |files: &[PageFile]| files.iter().find(|file| file.path == path).cloned();
            let (was, became) = (at(&before), at(&then));
            if was == became {
                continue;
            }
            if at(&now) != became {
                has_stayed = true;
                continue;
            }
            now.retain(|file| file.path != path);
            now.extend(was);
        }
        self.has_files(&now).await?;
        Ok(has_stayed)
    }

    /// Those that belonged to it in an earlier version, or belong to it now.
    pub async fn files(&mut self, version: Option<i32>) -> Result<Vec<PageFile>> {
        let files = sqlx::query_as(
            "select path, content from page_files where page = $1
                 and case when $2::int is null then gone_in is null
                          else made_in <= $2 and (gone_in is null or gone_in > $2) end",
        );
        Ok(files.bind(self.page.id).bind(version).fetch_all(&mut *self.tx).await?)
    }
}

/// A path leads to a place below the page and nowhere else, also once the files lie in a folder.
fn check(files: &[PageFile]) -> Result<()> {
    if files.len() > MOST_FILES || files.iter().map(|file| file.bytes.len()).sum::<usize>() > LARGEST {
        return Err(refused(format!(
            "The files are too large. A page can have {MOST_FILES} files with {} MB in all",
            LARGEST / 1024 / 1024
        )));
    }
    let mut paths = BTreeSet::new();
    for PageFile { path, .. } in files {
        // Windows leaves out a dot at the end, and then it is another file.
        let is_step =
            |step: &str| !step.is_empty() && step == step.trim() && !step.ends_with('.') && !step.contains(['\\', ':']);
        let is_safe = path.len() <= LONGEST_PATH && path.split('/').all(is_step) && !path.contains(char::is_control);
        if !is_safe {
            return Err(refused(format!("“{path}” can't be the path of a file")));
        }
        // On some computers, both would be the same file.
        if !paths.insert(path.to_lowercase()) {
            return Err(refused(format!("There are two files called “{path}”")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_stay_below_their_page() {
        let files = |paths: &[&str]| -> Vec<PageFile> {
            paths.iter().map(|path| PageFile { path: (*path).into(), bytes: b"a".to_vec() }).collect()
        };
        assert!(check(&files(&["scripts/plan.py", "scripts/.config", "Menu (2).md"])).is_ok());
        for wrong in
            ["../plan.py", "/etc/passwd", "scripts//a", "scripts/../a", "a\\b", "C:/a", "", "a/", "a\nb", "con ./a"]
        {
            assert!(check(&files(&[wrong])).is_err(), "{wrong}");
        }
        assert!(check(&files(&["Plan.py", "plan.py"])).is_err());
    }
}
