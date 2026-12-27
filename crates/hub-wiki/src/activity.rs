//! What was done to the pages, as a part of Activity, where somebody can undo each of it.
//!
//! An edit knows the change there that it belongs to. Undoing it is an edit like any other, so the page keeps all of its
//! versions, and lines that somebody has changed since stay as they are.

use std::collections::{BTreeMap, HashMap, HashSet};

use futures::future::BoxFuture;
use hub_changes::{Asked, Elsewhere, Turned, Viewer};
use hub_home::{Doer, Home};
use hub_protocol::{
    Person as Known,
    changes::{Change, ChangedThing, Field, How, Said, UndoneBy},
    wiki::{AppliesTo, WikiChange},
};
use hub_vault::Vault;
use uuid::Uuid;

use crate::{
    Person, Result, Wiki, WikiError, Wikis,
    edit::{Draft, Kind, NewLine, Why},
    history::{Edit, Which},
    page::{COVER, Cover, LINE, Line, Sight, kind_of},
    person::again,
    sources,
};

/// As many lines of a page as somebody takes in at a glance.
const FEW_LINES: usize = 3;
/// Edits of one deed. Nobody does more at once.
const MOST_EDITS: u32 = 500;

/// The edits of all pages, for Activity.
pub struct Edited {
    pub wikis: Wikis,
    /// Knows what people are called.
    pub family: Home,
    /// Knows whose account it is.
    pub vault: Vault,
}

/// An edit that somebody wants to undo or to do again.
#[derive(Clone, Copy)]
struct Turn {
    page: Uuid,
    version: i32,
    again: bool,
}

/// The assistant gets to see no more than what it may talk about in front of others.
fn sight() -> Sight {
    if Doer::now().is_some_and(|doer| doer.is_assistant) { Sight::Open } else { Sight::All }
}

/// When the assistant uses a skill, as people choose it.
fn when(skill: &AppliesTo) -> &'static str {
    match skill {
        AppliesTo::WhenItFits => "Automatically",
        AppliesTo::WhenAsked => "Only when asked",
        AppliesTo::Never => "Off",
        AppliesTo::Everything | AppliesTo::Topic(_) => "",
    }
}

fn thing(edit: &Edit, mut changes: Vec<WikiChange>, is_whole: bool) -> ChangedThing {
    if edit.is_last {
        // It is gone as a whole.
        changes.clear();
    }
    let how = match () {
        () if edit.is_last => How::Deleted,
        () if edit.is_first => How::Added,
        () => How::Changed,
    };
    let said = |text: &str| Some(Said::from(text)).filter(|_| !text.is_empty());
    let mut thing = ChangedThing::new(how, kind_of(edit.applies_to().as_ref()), edit.page, &*edit.name);
    if let Some((former, new)) = edit.used() {
        thing = thing.with("Used", said(when(&former)), said(when(&new)));
    }
    if let Some(former) = &edit.former_name {
        thing = thing.with("Name", said(former), said(&edit.new_name));
    }
    if let Some(former) = &edit.former_folder {
        thing = thing.with("Folder", said(former), said(&edit.new_folder));
    }
    let most = if is_whole { usize::MAX } else { FEW_LINES };
    let more = changes.len().saturating_sub(most);
    thing.fields.extend(changes.into_iter().take(most).map(|line| Field {
        name: "Text".into(),
        was: line.before.map(Said::from),
        became: line.after.map(Said::from),
    }));
    if more > 0 {
        thing =
            thing.with("More", None, Said::from(format!("{more} more {}", if more == 1 { "line" } else { "lines" })));
    }
    // People know why they did something.
    let why = said(&edit.why).filter(|_| edit.is_assistant);
    thing.with("Reason", None, why)
}

impl Edited {
    async fn all(&self, viewer: Viewer) -> Result<Vec<Wiki>> {
        self.wikis.all_there(viewer.user, viewer.person).await
    }

    async fn found(&self, viewer: Viewer, asked: Asked<'_>) -> anyhow::Result<Vec<Change>> {
        let (which, most) = match asked {
            Asked::Newest { before, most } => (Which::Changes(before), most as u32),
            Asked::Among(ids) => (Which::Among(ids), MOST_EDITS),
            Asked::Whole(ref id) => (Which::Among(std::slice::from_ref(id)), MOST_EDITS),
        };
        let is_whole = matches!(asked, Asked::Whole(_));
        let sight = sight();
        let mut changes = Vec::new();
        let mut people: Option<Vec<Known>> = None;
        let mut owners: Option<HashMap<Uuid, Uuid>> = None;
        for wiki in self.all(viewer).await? {
            let edits = wiki.edits(which, most, sight).await?;
            if edits.is_empty() {
                continue;
            }
            let people = match &mut people {
                Some(people) => people,
                None => people.insert(self.family.people().await?),
            };
            // Older edits only know the account.
            if owners.is_none() && edits.iter().any(|edit| edit.person.is_none() && edit.by_person.is_some()) {
                owners = Some(self.vault.owners().await?.into_iter().collect());
            }
            let mut lines = wiki.what_changed(&edits, sight).await?;
            let mut deeds: BTreeMap<Uuid, Vec<Edit>> = BTreeMap::new();
            for edit in edits {
                if let Some(change) = edit.change {
                    deeds.entry(change).or_default().push(edit);
                }
            }
            let who = |id: Option<Uuid>| people.iter().find(|person| Some(person.id) == id).cloned();
            let by = |edit: &Edit| {
                let owner = || owners.as_ref()?.get(&edit.by_person?).copied();
                who(edit.person.or_else(owner)).or_else(|| edit.signed())
            };
            changes.extend(deeds.into_iter().filter_map(|(id, edits)| {
                let last = edits.first()?;
                let undone = edits.iter().filter(|edit| !edit.is_move).map(|edit| edit.undone_at).min().flatten();
                let mut things: Vec<ChangedThing> = edits
                    .iter()
                    .map(|edit| {
                        let lines = lines.remove(&(edit.page, edit.version)).unwrap_or_default();
                        thing(edit, lines, is_whole)
                    })
                    .collect();
                let more = things.len().saturating_sub(asked.things());
                things.truncate(asked.things());
                Some(Change {
                    id,
                    at: last.at.to_jiff(),
                    by: by(last),
                    by_assistant: last.is_assistant,
                    home: None,
                    audience: wiki.of(),
                    things,
                    more,
                    undone: undone.map(|at| UndoneBy { by: who(last.undone_by), at: at.to_jiff() }),
                    can_undo: edits.iter().any(|edit| !edit.is_move),
                })
            }));
        }
        changes.sort_by_key(|change| std::cmp::Reverse((change.at, change.id)));
        if let Asked::Newest { most, .. } = asked {
            changes.truncate(most);
        }
        Ok(changes)
    }

    async fn turned(&self, viewer: Viewer, id: Uuid, again: bool) -> anyhow::Result<Option<Turned>> {
        let mut turned = None;
        for wiki in self.all(viewer).await? {
            let mut edits = wiki.edits(Which::Among(&[id]), MOST_EDITS, sight()).await?;
            edits.retain(|edit| !edit.is_move && edit.undone_at.is_some() == again);
            if edits.is_empty() {
                continue;
            }
            if again {
                edits.reverse();
            }
            let name = self.family.person(viewer.person).await?.map(|person| person.name).unwrap_or_default();
            let who = Person { id: viewer.user, name };
            let turned: &mut Turned = turned.get_or_insert_default();
            for edit in edits {
                let turn = Turn { page: edit.page, version: edit.version, again };
                match wiki.turn(turn, &who, viewer.person).await {
                    Ok(one) => {
                        turned.went_back += one.went_back;
                        turned.stayed += one.stayed;
                    }
                    // Another page has its name by now, or it is with other people.
                    Err(WikiError::Refused(_) | WikiError::NotFound) => turned.stayed += 1,
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok(turned)
    }
}

impl Elsewhere for Edited {
    fn changes<'a>(&'a self, viewer: Viewer, asked: Asked<'a>) -> BoxFuture<'a, anyhow::Result<Vec<Change>>> {
        Box::pin(self.found(viewer, asked))
    }

    fn turn_back(&self, viewer: Viewer, id: Uuid, again: bool) -> BoxFuture<'_, anyhow::Result<Option<Turned>>> {
        Box::pin(self.turned(viewer, id, again))
    }
}

impl Wiki {
    /// Undoes an edit, or does it again, as far as nobody has changed the same since.
    async fn turn(&self, Turn { page, version, again: is_again }: Turn, who: &Person, person: Uuid) -> Result<Turned> {
        // Doing it again undoes the edit that has undone it, and undoing it once more the one that did it again.
        let turned: Option<i32> = sqlx::query_scalar(
            "select case when $3 then undone_in else coalesce(redone_in, version) end from edits
             where page = $1 and version = $2 and (undone_in is not null) = $3",
        )
        .bind(page)
        .bind(version)
        .bind(is_again)
        .fetch_optional(&self.pool)
        .await?;
        let nothing = Turned { stayed: 1, ..Turned::default() };
        let Some(turned) = turned else { return Ok(nothing) };
        let query = "select gone_at is not null and version = $2 from pages where id = $1";
        let was_deleted: Option<bool> =
            sqlx::query_scalar(query).bind(page).bind(turned).fetch_optional(&self.pool).await?;
        let mut draft = match was_deleted {
            Some(true) => Draft::of_former(&self.pool, page).await?,
            _ => Draft::of(&self.pool, page).await?,
        };
        let query = format!(
            "select {LINE} from lines where page = $1 and $2 in (made_in, gone_in) order by about desc, place, number"
        );
        let lines: Vec<Line> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(page).bind(turned).fetch_all(&mut *draft.tx).await?;
        // What this person cannot see is not part of what they decide about.
        let lines = self.seen_by(&mut draft.tx, lines, Sight::All, false).await?.lines;
        let (made, gone): (Vec<Line>, Vec<Line>) = lines.into_iter().partition(|line| line.made_in == turned);

        let replaced: HashMap<Uuid, Uuid> = {
            let ids: Vec<Uuid> = made.iter().map(|line| line.id).collect();
            let query = "select instead_of, id from lines where id = any($1) and instead_of is not null";
            sqlx::query_as(query).bind(ids).fetch_all(&mut *draft.tx).await?.into_iter().collect()
        };
        let named: Vec<Uuid> = gone.iter().flat_map(|line| line.cites.iter()).map(|cite| cite.source).collect();
        let there = sources::hold(&mut draft.tx, &named).await?;
        // Somebody has changed these since.
        let stays: HashSet<Uuid> =
            made.iter().filter(|line| draft.line(line.id).is_none()).map(|line| line.id).collect();
        for line in made.iter().filter(|line| !stays.contains(&line.id)) {
            draft.end(line.id).await?;
        }
        for line in gone {
            let after = replaced.get(&line.id).copied();
            if after.is_some_and(|after| stays.contains(&after))
                || !line.cites.iter().all(|cite| there.contains_key(&cite.source))
            {
                continue;
            }
            // Somebody wants it like that, so the keeper leaves it alone from now on.
            let by = line.by_person.map(|id| Person { id, name: line.by_name.clone() });
            let by = by.or_else(|| (!is_again && sight() == Sight::All).then(|| who.clone()));
            // It takes the place of what goes, so that the next turn finds the two together as well.
            let instead_of = after.or(Some(line.id));
            draft.add(line.place.clone(), NewLine { by, instead_of, against: None, ..again(&line) }).await?;
        }
        let covers =
            format!("select {COVER} from edits where page = $1 and version in ($2, $2 - 1) order by version desc");
        let covers: Vec<Cover> =
            sqlx::query_as(sqlx::AssertSqlSafe(covers)).bind(page).bind(turned).fetch_all(&mut *draft.tx).await?;
        if let [then, before] = &covers[..] {
            draft.cover_with(draft.page.cover.clone().back(then, before)).await?;
        }
        let has_kept_files = draft.files_before(turned).await?;
        if !draft.is_changed() {
            return Ok(nothing);
        }
        if draft.lines.iter().all(|line| line.about) {
            draft.end_all().await?;
        }
        sqlx::query(
            "update edits set undone_in = case when $5 then null else $3 end, undone_by = case when $5 then null else $4 end,
                 undone_at = case when $5 then null else now() end, redone_in = case when $5 then $3 else redone_in end
             where page = $1 and version = $2",
        )
        .bind(page)
        .bind(version)
        .bind(draft.version())
        .bind(person)
        .bind(is_again)
        .execute(&mut *draft.tx)
        .await?;
        let says = format!("{} version {version}", if is_again { "Redid" } else { "Undid" });
        let private = !self.is_shared && draft.lines.iter().any(|line| line.private && draft.is_new(line));
        draft.finish(self, Some(who), Why { says: &says, private, kind: Kind::Undo, ..Why::default() }).await?;
        Ok(Turned { went_back: 1, stayed: usize::from(has_kept_files || !stays.is_empty()) })
    }
}
