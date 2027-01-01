//! What was done to the pages, and what it changed.

use std::collections::HashMap;

use hub_protocol::{
    Person as Known,
    wiki::{AppliesTo, WikiChange, WikiEdit},
};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    Result, Sight, Wiki,
    page::{LINE, Line, short},
    text::{heading, plain, with_queries},
};

/// As many as somebody takes in at a glance.
const MOST_CHANGES: usize = 3;

#[derive(FromRow)]
pub(crate) struct Edit {
    pub page: Uuid,
    /// What it is called now.
    pub name: String,
    pub version: i32,
    /// The account of whoever wrote it. Nobody if the assistant did.
    pub by_person: Option<Uuid>,
    /// What they were called then.
    by_name: String,
    pub why: String,
    pub at: SqlTimestamp,
    is_gone: bool,
    moved_to: Option<String>,
    pub former_name: Option<String>,
    pub former_folder: Option<String>,
    pub new_name: String,
    pub new_folder: String,
    former_use: Option<String>,
    new_use: Option<String>,
    pub change: Option<Uuid>,
    pub person: Option<Uuid>,
    pub is_assistant: bool,
    pub is_move: bool,
    pub undone_by: Option<Uuid>,
    pub undone_at: Option<SqlTimestamp>,
    /// The page began with it.
    pub is_first: bool,
    /// Nothing was left on the page.
    pub is_last: bool,
}

/// Which edits somebody wants to see, the last first.
#[derive(Clone, Copy)]
pub(crate) enum Which<'a> {
    Page(Uuid),
    /// Those that are changes in Activity, before some moment.
    Changes(Option<Timestamp>),
    /// Those that belong to these changes in Activity.
    Among(&'a [Uuid]),
}

/// A line, and the edits in which it came and went.
#[derive(FromRow)]
struct Kept {
    #[sqlx(flatten)]
    line: Line,
    gone_in: Option<i32>,
    instead_of: Option<Uuid>,
}

impl Edit {
    /// Whoever did it as the page knows them. Edits from before Activity had them know nothing else.
    pub fn signed(&self) -> Option<Known> {
        self.by_person.map(|id| Known { id, name: self.by_name.clone() })
    }

    /// What the page is for since then.
    pub fn applies_to(&self) -> Option<AppliesTo> {
        self.new_use.as_deref()?.parse().ok()
    }

    /// When the assistant used the skill until then and since then, if this changed that.
    pub fn used(&self) -> Option<(AppliesTo, AppliesTo)> {
        let former = self.former_use.as_deref()?.parse().ok().filter(AppliesTo::is_skill)?;
        let new = self.applies_to().filter(AppliesTo::is_skill)?;
        (former != new).then_some((former, new))
    }
}

impl Wiki {
    /// What was done to a page, the last first.
    pub async fn history(&self, page: Uuid, most: u32, sight: Sight) -> Result<Vec<WikiEdit>> {
        let edits = self.edits(Which::Page(page), most, sight).await?;
        let mut changes = self.what_changed(&edits, sight).await?;
        let edits = edits.into_iter().map(|edit| {
            let new_use = edit.used().map(|(_, new)| new);
            let moved_to = edit.moved_to.and_then(|to| to.parse().ok());
            let mut changes = changes.remove(&(edit.page, edit.version)).unwrap_or_default();
            let more = changes.len().saturating_sub(MOST_CHANGES);
            changes.truncate(MOST_CHANGES);
            WikiEdit {
                // Others see it now, so that is where to find it.
                of: moved_to.unwrap_or_else(|| self.of()),
                page: edit.page,
                name: edit.name,
                version: edit.version as u32,
                by: edit.by_person.map(|_| edit.by_name),
                why: edit.why,
                at: edit.at.to_jiff(),
                is_gone: edit.is_gone && moved_to.is_none(),
                former_name: edit.former_name,
                former_folder: edit.former_folder,
                new_use,
                changes,
                more: more as u32,
            }
        });
        Ok(edits.collect())
    }

    pub(crate) async fn edits(&self, which: Which<'_>, most: u32, sight: Sight) -> Result<Vec<Edit>> {
        let (page, before, among) = match which {
            Which::Page(page) => (Some(page), None, None),
            Which::Changes(before) => (None, before, None),
            Which::Among(changes) => (None, None, Some(changes)),
        };
        Ok(sqlx::query_as(
            // The reason for a change may say what somebody has deleted.
            "select e.page, p.name, e.version, e.by_person, e.by_name, e.at, p.gone_at is not null as is_gone,
                    case when not exists (
                        select from sources d where d.deleted_at is not null and (
                            exists (select from edit_sources s
                                    where s.source = d.id and s.page = e.page and s.version = e.version)
                            or exists (select from line_sources s join lines l on l.id = s.line
                                       where s.source = d.id and l.page = e.page and e.version in (l.made_in, l.gone_in)))
                    ) then e.why else '' end as why,
                    p.moved_to, nullif(b.name, e.name) as former_name, nullif(b.folder, e.folder) as former_folder,
                    e.name as new_name, e.folder as new_folder, b.applies_to as former_use, e.applies_to as new_use,
                    e.change, e.person, e.is_assistant, e.is_move,
                    e.undone_by, e.undone_at, b.page is null as is_first,
                    not exists (select from lines l where l.page = e.page and l.made_in <= e.version
                                    and (l.gone_in is null or l.gone_in > e.version)) as is_last
             from edits e join pages p on p.id = e.page
                  left join edits b on b.page = e.page and b.version = e.version - 1
             where ($1::uuid is null or e.page = $1) and ($3 or not e.private)
                   and ($4::timestamptz is null or e.at < $4) and ($5::uuid[] is null or e.change = any($5))
                   and (not $6 or e.change is not null)
             order by e.at desc, e.version desc limit $2",
        )
        .bind(page)
        .bind(i64::from(most))
        .bind(sight == Sight::All)
        .bind(before.map(ToSqlx::to_sqlx))
        .bind(among)
        .bind(matches!(which, Which::Changes(_)))
        .fetch_all(&self.pool)
        .await?)
    }

    /// The lines that are different since each of these, in the order of the page. Whoever may not see a source does not see
    /// here either what rested on it.
    pub(crate) async fn what_changed(
        &self,
        edits: &[Edit],
        sight: Sight,
    ) -> Result<HashMap<(Uuid, i32), Vec<WikiChange>>> {
        let (pages, versions): (Vec<Uuid>, Vec<i32>) = edits.iter().map(|edit| (edit.page, edit.version)).unzip();
        // Those that others took the place of are needed for what they said before.
        let query = format!(
            "select {LINE}, gone_in, instead_of from lines
             where exists (select from unnest($1::uuid[], $2::int[]) e (page, version)
                           where e.page = lines.page and e.version in (lines.made_in, lines.gone_in))
             order by page, about desc, place, number"
        );
        let kept: Vec<Kept> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(pages).bind(versions).fetch_all(&self.pool).await?;
        let ways: HashMap<Uuid, (Option<i32>, Option<Uuid>)> =
            kept.iter().map(|kept| (kept.line.id, (kept.gone_in, kept.instead_of))).collect();
        // A heading without anything below it is one that only came along with the lines around it.
        let seen = self.seen(kept.into_iter().map(|kept| kept.line).collect(), sight, false).await?.lines;
        let by_id: HashMap<Uuid, &Line> = seen.iter().map(|line| (line.id, line)).collect();
        let way = |line: &Line| ways.get(&line.id).copied().unwrap_or_default();
        let replaced: HashMap<Uuid, i32> = seen.iter().filter_map(|line| Some((way(line).1?, line.made_in))).collect();
        let some = |words: String| Some(short(&words)).filter(|words| !words.is_empty());
        let words = |line: &Line| some(plain(&line.text));

        let mut all: HashMap<(Uuid, i32), Vec<WikiChange>> = HashMap::new();
        for line in seen.iter().filter(|line| heading(&line.text).is_none()) {
            let (gone_in, instead_of) = way(line);
            let before = instead_of.and_then(|before| by_id.get(&before));
            let after = words(line);
            let mut change = WikiChange { before: before.and_then(|before| words(before)), after: after.clone() };
            if let Some(before) = before.filter(|_| change.before == change.after) {
                (change.before, change.after) = (some(with_queries(&before.text)), some(with_queries(&line.text)));
            }
            if change.before != change.after {
                all.entry((line.page, line.made_in)).or_default().push(change);
            }
            // What took its place says so already.
            if let Some(gone_in) = gone_in
                && replaced.get(&line.id) != Some(&gone_in)
                && after.is_some()
            {
                all.entry((line.page, gone_in)).or_default().push(WikiChange { before: after, after: None });
            }
        }
        for changes in all.values_mut() {
            leave_out_moved(changes);
        }
        Ok(all)
    }
}

/// A line that is only somewhere else on the page came and went with the same words.
fn leave_out_moved(changes: &mut Vec<WikiChange>) {
    let gone: Vec<String> =
        changes.iter().filter(|change| change.after.is_none()).filter_map(|change| change.before.clone()).collect();
    for words in gone {
        let came = WikiChange { before: None, after: Some(words.clone()) };
        if let Some(at) = changes.iter().position(|change| *change == came) {
            changes.remove(at);
            let went = WikiChange { before: Some(words), after: None };
            if let Some(at) = changes.iter().position(|change| *change == went) {
                changes.remove(at);
            }
        }
    }
}
