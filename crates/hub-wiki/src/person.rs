//! What people do with the pages themselves. Their word counts more than anything the keeper found.

use std::collections::HashSet;

use hub_protocol::{
    wiki::{SaveWikiPage, SavedWikiPage, WikiPage},
    wiki_data::only_code,
};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    Result, Wiki, WikiError,
    edit::{Draft, MOST_LINES, NewLine, Why},
    files::{Besides, PageFile},
    instructions::folder_for,
    page::{COVER, Cited, Cover, LINE, Line, Sight},
    refused, sources,
    text::{self, Change, Written, difference, heading},
};

/// Somebody who lives here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: Uuid,
    pub name: String,
}

const LONGEST: usize = 400_000;

/// The page that somebody had in front of them when they began to change it.
#[derive(Default)]
struct Base {
    lines: Vec<Line>,
    about: Option<Line>,
    cover: Option<Cover>,
}

/// What a person made of it.
struct Work<'a> {
    draft: Draft,
    who: &'a Person,
    /// Whether what is new on it is private.
    private: bool,
    /// The sources behind the footnotes, as far as they are still there.
    notes: Vec<Option<Uuid>>,
    /// Whatever rests on one of these is private as well.
    private_sources: HashSet<Uuid>,
    /// The sources that stand for what this person has written before.
    earlier: HashSet<Uuid>,
    /// The person as a source, once that is needed.
    hand: Uuid,
    needs_hand: bool,
    /// Numbers of lines that others changed as well.
    both: Vec<i32>,
}

impl Wiki {
    /// Works a change into the page as it is by now.
    pub async fn save(&self, who: &Person, change: &SaveWikiPage) -> Result<SavedWikiPage> {
        self.save_with(who, change, None, &[]).await
    }

    pub(crate) async fn save_with(
        &self,
        who: &Person,
        change: &SaveWikiPage,
        besides: Option<Besides<'_>>,
        pictures: &[PageFile],
    ) -> Result<SavedWikiPage> {
        if change.text.len() > LONGEST {
            return Err(refused("The page is too long. Split it into several pages that link to each other"));
        }
        let mut after = text::read(&change.text);
        if besides.is_some() {
            after.iter_mut().for_each(|line| line.text = only_code(&line.text));
        }
        if after.len() > MOST_LINES {
            return Err(refused("The page is too long. Split it into several pages that link to each other"));
        }
        let about = change.about.split_whitespace().collect::<Vec<_>>().join(" ");
        let about = if besides.is_some() { only_code(&about) } else { about };
        let shown: HashSet<String> = match change.id {
            Some(page) => self.lines_of(page, Some(change.version as i32)).await?,
            None => Vec::new(),
        }
        .into_iter()
        .map(|line| line.text)
        .collect();
        // What was there before stays, also if it has stopped working since.
        let new: Vec<&str> =
            after.iter().map(|line| line.text.as_str()).filter(|line| !shown.contains(*line)).collect();
        self.can_show(&new, true).await?;
        let folder = match &change.applies_to {
            Some(applies_to) if change.id.is_none() && change.folder.trim().is_empty() => folder_for(applies_to),
            _ => &change.folder,
        };
        let mut cover = Cover::new(folder, &change.name).with(change.always, change.applies_to.as_ref());
        cover.origin = besides.as_ref().and_then(|besides| besides.origin.clone()).map(Json);
        let (base, draft) = match change.id {
            Some(page) => {
                let base = self.base(page, change).await?;
                (base, Draft::of(&self.pool, page).await?)
            }
            None => (Base::default(), Draft::new(&self.pool, &cover, Some(who.id)).await?),
        };
        let private = change.private && !self.is_shared;
        let mut work = Work {
            draft,
            who,
            private,
            notes: Vec::new(),
            private_sources: HashSet::new(),
            earlier: HashSet::new(),
            hand: Uuid::nil(),
            needs_hand: false,
            both: Vec::new(),
        };

        let there = sources::hold(&mut work.draft.tx, &change.sources).await?;
        work.notes = change.sources.iter().map(|source| there.contains_key(source).then_some(*source)).collect();
        work.private_sources = there.into_iter().filter_map(|(source, private)| private.then_some(source)).collect();
        work.earlier = sources::written_by(&mut work.draft.tx, who, &change.sources).await?;
        // It has to be there before the first line names it. If none does, it goes again.
        let hand = sources::by_hand(who, private);
        work.hand = sources::add(&mut work.draft.tx, &hand).await?;

        let mut before: Vec<Written> = base.lines.iter().map(|line| written(line, &change.sources)).collect();
        // Whatever rests on something that is gone by now is gone as well, also from a text that somebody still has.
        let gone =
            |note: &u32| (*note as usize).checked_sub(1).and_then(|at| work.notes.get(at)).is_some_and(Option::is_none);
        let mut after: Vec<Written> = after.into_iter().filter(|line| !line.notes.iter().any(gone)).collect();
        text::begin(&mut before);
        text::begin(&mut after);
        work.apply(&base, difference(&before, &after)).await?;
        work.tell(&base, about).await?;
        if let Some(Besides { files, .. }) = &besides {
            work.draft.has_files(files).await?;
        }
        work.draft.take_pictures(pictures).await?;
        if let Some(before) = &base.cover {
            if besides.is_none() {
                cover.origin.clone_from(&before.origin);
            }
            // Only what this person changed. Somebody else may have moved the page meanwhile.
            work.draft.cover_with(work.draft.page.cover.clone().changed(before, cover)).await?;
        }
        if work.draft.lines.is_empty() {
            return Err(refused(match change.id {
                Some(_) => "The page would be empty. Delete it instead",
                None => "The page is empty",
            }));
        }
        let Work { mut draft, both, needs_hand, hand, .. } = work;
        if !needs_hand {
            sqlx::query("delete from sources where id = $1").bind(hand).execute(&mut *draft.tx).await?;
        }
        let page = draft.page.id;
        let says = besides.map(|besides| besides.why).unwrap_or_default();
        draft.finish(self, Some(who), Why { says: &says, private, ..Why::default() }).await?;
        let page = self.page(page, None, Sight::All).await?;
        Ok(SavedWikiPage { page, both: both.into_iter().map(|number| number as u32).collect() })
    }

    async fn base(&self, page: Uuid, change: &SaveWikiPage) -> Result<Base> {
        let query = format!(
            "select {LINE} from lines where page = $1 and number = any($2) and not about order by place, number"
        );
        let shown: Vec<i32> = change.shown.iter().map(|number| *number as i32).collect();
        let lines: Vec<Line> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(page).bind(shown).fetch_all(&self.pool).await?;
        let version = change.version as i32;
        let told: Vec<Line> = self.lines_of(page, Some(version)).await?.into_iter().filter(|line| line.about).collect();
        let about = self.seen(told, Sight::All, false).await?.lines.into_iter().next();
        // Without it, nobody could tell what somebody changed.
        Ok(Base { lines, about, cover: Some(self.cover_then(page, version).await?) })
    }

    /// What a page was called in this version, and everything else that is not on it.
    pub(crate) async fn cover_then(&self, page: Uuid, version: i32) -> Result<Cover> {
        let query = format!("select {COVER} from edits where page = $1 and version = $2");
        let cover = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(page).bind(version);
        cover.fetch_optional(&self.pool).await?.ok_or(WikiError::NotFound)
    }

    /// Takes a page away. Whoever wants it back finds it among the changes.
    pub async fn remove_page(&self, who: &Person, page: Uuid) -> Result<()> {
        // Nobody can take away what they cannot see.
        self.page(page, None, Sight::All).await?;
        let mut draft = Draft::of(&self.pool, page).await?;
        draft.end_all().await?;
        draft.finish(self, Some(who), Why { says: "Deleted", ..Why::default() }).await?;
        Ok(())
    }

    /// Makes an earlier version the current one again, also of a page that was taken away. That is a change like any other.
    pub async fn go_back(&self, who: &Person, page: Uuid, version: u32) -> Result<WikiPage> {
        let version = version as i32;
        let cover = self.cover_then(page, version).await?;
        let wanted = self.seen(self.lines_of(page, Some(version)).await?, Sight::All, false).await?;
        if wanted.lines.is_empty() {
            return Err(refused("This version is no longer available"));
        }
        let mut draft = Draft::of_former(&self.pool, page).await?;
        let kept: HashSet<Uuid> = wanted.lines.iter().map(|line| line.id).collect();
        // What this person cannot see is not part of what they decide about.
        let visible = self.seen_by(&mut draft.tx, draft.lines.clone(), Sight::All, false).await?;
        for line in visible.lines.iter().filter(|line| !kept.contains(&line.id)) {
            draft.end(line.id).await?;
        }
        let named: Vec<Uuid> = wanted.lines.iter().flat_map(|line| line.cites.iter()).map(|cite| cite.source).collect();
        let there = sources::hold(&mut draft.tx, &named).await?;
        for line in &wanted.lines {
            if draft.line(line.id).is_none() && line.cites.iter().all(|cite| there.contains_key(&cite.source)) {
                // They want it like that, so the keeper leaves it alone from now on.
                let line_again = NewLine { by: Some(who.clone()), against: None, ..again(line) };
                draft.add(line.place.clone(), line_again).await?;
            }
        }
        let files = draft.files(Some(version)).await?;
        draft.has_files(&files).await?;
        draft.cover_with(cover).await?;
        let private = wanted.lines.iter().any(|line| line.private);
        let says = format!("Restored version {version}");
        draft.finish(self, Some(who), Why { says: &says, private, ..Why::default() }).await?;
        self.page(page, None, Sight::All).await
    }

    /// Says which of two lines is right. The other one goes, and from now on a person stands for this one.
    pub async fn settle(&self, who: &Person, page: Uuid, right: u32, wrong: u32) -> Result<WikiPage> {
        let mut draft = Draft::of(&self.pool, page).await?;
        let visible = self.seen_by(&mut draft.tx, draft.lines.clone(), Sight::All, false).await?;
        let line = |number: u32| visible.lines.iter().find(|line| line.number == number as i32 && !line.about).cloned();
        let (Some(right), Some(wrong)) = (line(right), line(wrong)) else { return Err(WikiError::NotFound) };
        let mut hand = sources::by_hand(who, right.private);
        hand.id = sources::add(&mut draft.tx, &hand).await?;
        draft.end(wrong.id).await?;
        draft.end(right.id).await?;
        let mut line = again(&right);
        let named: Vec<Uuid> = line.cites.iter().map(|cite| cite.source).collect();
        let earlier = sources::written_by(&mut draft.tx, who, &named).await?;
        line.cites.retain(|cite| !earlier.contains(&cite.source));
        line.cites.push(Cited { source: hand.id, quote: String::new(), version: None });
        line.by = Some(who.clone());
        line.against = line.against.filter(|against| *against != wrong.id);
        draft.add(right.place.clone(), line).await?;
        let private = right.private || wrong.private;
        draft.finish(self, Some(who), Why { says: "Resolved a conflict", private, ..Why::default() }).await?;
        self.page(page, None, Sight::All).await
    }
}

/// The line as it was in the text that the person changed.
fn written(line: &Line, sources: &[Uuid]) -> Written {
    let place = |cite: &Cited| sources.iter().position(|source| *source == cite.source).map(|at| at as u32 + 1);
    let notes = line.cites.iter().filter_map(place).collect();
    Written { text: line.text.clone(), gap: line.gap, notes }
}

/// The same line at another place, or once more.
pub(crate) fn again(line: &Line) -> NewLine {
    NewLine {
        text: line.text.clone(),
        gap: line.gap,
        about: line.about,
        by: line.by_person.map(|id| Person { id, name: line.by_name.clone() }),
        private: line.private,
        cites: line.cites.to_vec(),
        instead_of: Some(line.id),
        against: line.against,
        check_on: line.check_on.map(jiff_sqlx::Date::to_jiff),
    }
}

impl Work<'_> {
    async fn apply(&mut self, base: &Base, changes: Vec<Change>) -> Result<()> {
        let successors = self.draft.successors().await?;
        // A line that is gone from one place and turns up at another one is still the same.
        let mut moved: Vec<&Line> = changes
            .iter()
            .filter_map(|change| if let Change::Remove(at) = change { Some(&base.lines[*at]) } else { None })
            .filter(|line| self.draft.line(line.id).is_some())
            .collect();
        for change in changes {
            match change {
                Change::Remove(at) => {
                    let line = &base.lines[at];
                    if self.draft.line(line.id).is_some() {
                        self.draft.end(line.id).await?;
                    } else if let Some(other) = successors.get(&line.id).and_then(|id| self.draft.line(*id)) {
                        self.both.push(other.number);
                    }
                }
                Change::Replace(at, new) => {
                    let line = &base.lines[at];
                    let is_same = self.is_same(&new, line);
                    let mut new = match is_same {
                        true => NewLine { gap: new.gap, ..again(line) },
                        false => self.by_hand(new, Some(line)),
                    };
                    if self.draft.line(line.id).is_some() {
                        self.draft.end(line.id).await?;
                        self.draft.add(line.place.clone(), new).await?;
                        continue;
                    }
                    let other = successors.get(&line.id).and_then(|id| self.draft.line(*id));
                    if is_same || other.is_some_and(|other| other.text == new.text) {
                        continue;
                    }
                    // Somebody else has changed it as well. Both stay, and one of them is right.
                    let place = other.map_or(&line.place, |other| &other.place).clone();
                    let theirs = other.map(|other| (other.id, other.number));
                    (new.instead_of, new.against) = (None, theirs.map(|(id, _)| id));
                    let place = self.draft.place_after(Some(&place));
                    let number = self.draft.add(place, new).await?;
                    self.both.extend(theirs.map(|(_, number)| number).into_iter().chain([number]));
                }
                Change::Add(after, new) => {
                    let mut place = after.map(|at| base.lines[at].place.clone());
                    for new in new {
                        let same = moved.iter().position(|line| self.is_same(&new, line));
                        let new = match same.map(|at| moved.remove(at)) {
                            Some(line) => NewLine { gap: new.gap, ..again(line) },
                            None => self.by_hand(new, None),
                        };
                        let next = self.draft.place_after(place.as_deref());
                        self.draft.add(next.clone(), new).await?;
                        place = Some(next);
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether nothing but the place of a line is different.
    fn is_same(&self, new: &Written, line: &Line) -> bool {
        let sources: Vec<Uuid> = self.notes.iter().map(|source| source.unwrap_or_default()).collect();
        let sorted = |mut notes: Vec<u32>| {
            notes.sort_unstable();
            notes
        };
        new.text == line.text && sorted(new.notes.clone()) == sorted(written(line, &sources).notes)
    }

    /// A line in the words of this person. It rests on the footnotes that they left, and on themselves. What they said there
    /// before counts no longer once they say something else.
    fn by_hand(&mut self, new: Written, before: Option<&Line>) -> NewLine {
        let known = |source: Uuid| before.and_then(|line| line.cites.iter().find(|cite| cite.source == source));
        let is_theirs = |cite: &Cited| self.earlier.contains(&cite.source);
        let named = new.notes.iter().filter_map(|note| self.notes.get((*note as usize).checked_sub(1)?).copied()?);
        let mut cites: Vec<Cited> = named
            .map(|source| known(source).cloned().unwrap_or(Cited { source, quote: String::new(), version: None }))
            .collect();
        let rests_on_private = cites.iter().any(|cite| self.private_sources.contains(&cite.source));
        let still_says_it = before.is_some_and(|line| line.text == new.text) && cites.iter().any(is_theirs);
        // A heading says nothing that somebody would have to know from somewhere, and neither does the rule of a table.
        let says_something = heading(&new.text).is_none() && new.text.contains(char::is_alphanumeric);
        if !still_says_it && says_something {
            cites.retain(|cite| !is_theirs(cite));
            cites.push(Cited { source: self.hand, quote: String::new(), version: None });
            self.needs_hand = true;
        }
        NewLine {
            text: new.text,
            gap: new.gap,
            by: Some(self.who.clone()),
            private: self.private || rests_on_private || before.is_some_and(|line| line.private),
            cites,
            instead_of: before.map(|line| line.id),
            against: before.and_then(|line| line.against),
            ..NewLine::default()
        }
    }

    /// What the page is about. If two change that at once, the last one counts, because there is only one such line.
    async fn tell(&mut self, base: &Base, about: String) -> Result<()> {
        if about == base.about.as_ref().map(|line| line.text.as_str()).unwrap_or_default() {
            return Ok(());
        }
        let before = self.draft.about().cloned();
        if let Some(line) = &before {
            self.draft.end(line.id).await?;
        }
        if !about.is_empty() {
            let new = self.by_hand(Written { text: about, ..Written::default() }, None);
            let private = new.private || before.as_ref().is_some_and(|line| line.private);
            let new = NewLine { about: true, private, instead_of: before.map(|line| line.id), ..new };
            self.draft.add("U".into(), new).await?;
        }
        Ok(())
    }
}
