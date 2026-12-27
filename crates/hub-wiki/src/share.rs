//! Showing a page or a memory to other people.
//!
//! Each wiki has a database of its own, so a page moves to the one of those who may see it. It takes its lines along as
//! they are now, without the earlier versions. Not everything that a line rests on can go with it: what somebody said to
//! their own AI, or a private file, stays where it is. Whoever shares the page stands for such a line instead.
//!
//! Whoever sees a page can show it to more people. Only the person who added it, or who shared what a keeper wrote, can
//! hide it again, and then nothing of it
//! stays with the others, not in earlier versions either. In a wiki where the page was before, its lines get back what they
//! rested on.
//!
//! What somebody said is theirs alone to show or to hide.

use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap, HashSet},
};

use futures::future::BoxFuture;
use hub_home::Home;
use hub_homes::{HomesError, Shareable, Sharer, Thing};
use hub_index::{Audience, Key};
use hub_protocol::{
    self as protocol,
    homes::WIKI,
    wiki::{WikiMemo, private_lines},
};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use uuid::Uuid;

use crate::{
    MEMOS, PAGES, Person, Result, Wiki, WikiError, Wikis,
    edit::{Draft, Kind, NewLine, Why, without_trace},
    page::{Cited, Line, PageRow, Seen, Sight, Source},
    person::again,
    refused, sources,
};

/// The pages and memories of all wikis, as things that people can share.
pub struct SharedPages {
    pub wikis: Wikis,
    /// For the names of people.
    pub home: Home,
}

impl Shareable for SharedPages {
    fn area(&self) -> &'static str {
        WIKI
    }

    fn thing<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<Thing>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let pages = self.wikis.with_page(id, sharer.account, sharer.person).await?;
            let (name, audience, can_move) = match pages.first() {
                Some(wiki) => (wiki.page_row(id).await?.cover.name, wiki.of(), true),
                None => match self.wikis.seen_memo(id, sharer.account, sharer.person).await? {
                    Some((memo, audience)) => {
                        let is_theirs = theirs_alone(&memo, sharer.account).is_none();
                        (memo.text, audience, is_theirs)
                    }
                    None => return Ok(None),
                },
            };
            Ok(Some(Thing {
                name,
                icon: None,
                ways: Vec::new(),
                audience,
                can_move,
                state: String::new(),
                shows: Vec::new(),
            }))
        })
    }

    fn why_stays<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let pages = self.wikis.with_page(id, sharer.account, sharer.person).await?;
            for wiki in &pages {
                let seen = wiki.seen(wiki.lines_on(&[id]).await?, Sight::All, false).await?;
                if let Some(why) = why_stays(&wiki.page_row(id).await?, &seen, sharer.account) {
                    return Ok(Some(why));
                }
            }
            if !pages.is_empty() {
                return Ok(None);
            }
            let memo = self.wikis.seen_memo(id, sharer.account, sharer.person).await?;
            Ok(memo.and_then(|(memo, _)| theirs_alone(&memo, sharer.account)).map(str::to_owned))
        })
    }

    fn show_to<'a>(
        &'a self,
        sharer: Sharer,
        item: &'a str,
        audience: protocol::Audience,
    ) -> BoxFuture<'a, hub_homes::Result<()>> {
        Box::pin(async move {
            let id = item.parse().map_err(|_| HomesError::NotFound)?;
            let name = self.home.person(sharer.person).await?.map(|person| person.name).unwrap_or_default();
            let who = Person { id: sharer.account, name };
            self.wikis.show_to(&who, sharer.person, id, audience).await.map_err(|error| match error {
                WikiError::NotFound => HomesError::NotFound,
                WikiError::Refused(words) => HomesError::Refused(words),
                other => HomesError::Thing(other.into()),
            })
        })
    }

    fn concerns(&self, topic: &str) -> bool {
        topic == crate::WIKI
    }
}

impl Wikis {
    /// Where this person sees the page. That is one of them, unless it was just being moved when the hub stopped.
    async fn with_page(&self, page: Uuid, user: Uuid, person: Uuid) -> Result<Vec<Wiki>> {
        let mut all = Vec::new();
        for wiki in self.all_of(user, person).await? {
            if !wiki.seen(wiki.lines_on(&[page]).await?, Sight::All, false).await?.lines.is_empty() {
                all.push(wiki);
            }
        }
        Ok(all)
    }

    /// Lets these people see a page or a memory from now on, and nobody else.
    ///
    /// `who` is their account, and `person` is who they are at home.
    pub async fn show_to(&self, who: &Person, person: Uuid, page: Uuid, audience: protocol::Audience) -> Result<()> {
        let from = self.with_page(page, who.id, person).await?;
        if from.is_empty() {
            return self.show_memo_to(who, person, page, audience).await;
        }
        let to = self.of(audience, who.id, person).await?;
        for wiki in from.iter().filter(|wiki| wiki.audience != to.audience) {
            if !wiki.shows_as_well(&to, page).await? {
                return Err(refused(
                    "This page shows data that these people can't see. Remove that from the page before you share it.",
                ));
            }
        }
        let mut hides = false;
        for wiki in from.iter().filter(|wiki| wiki.audience != to.audience) {
            hides |= wiki.hand_over(&to, who, page).await?;
        }
        if hides {
            // It can have been with others before, who still find there how it was then.
            let all = self.all_of(who.id, person).await?.into_iter();
            for wiki in all.filter(|wiki| wiki.audience != to.audience && !to.is_read_by_all_of(wiki)) {
                let mut tx = wiki.pool.begin().await?;
                without_trace(&mut tx, page).await?;
                tx.commit().await?;
            }
        }
        Ok(())
    }
}

impl Wikis {
    /// The wikis that this person reads and that have this memory, the one that most people read first.
    async fn with_memo(&self, id: Uuid, user: Uuid, person: Uuid) -> Result<Vec<(Wiki, Source)>> {
        let mut all = Vec::new();
        for wiki in self.all_of(user, person).await? {
            if let Some(memo) = wiki.memo_rows(Some(&[id])).await?.pop() {
                all.push((wiki, memo));
            }
        }
        all.sort_by_key(|(wiki, _)| from_most(wiki.of()));
        Ok(all)
    }

    /// The last things that were kept in any wiki that this person reads, or only what they said themselves and others see.
    /// What is in several of them is there once, for the most people who see it.
    pub async fn memos(
        &self,
        (user, person): (Uuid, Uuid),
        only_shared: bool,
        most: u32,
        before: Option<Uuid>,
    ) -> Result<Vec<WikiMemo>> {
        let mut all = Vec::new();
        for wiki in self.all_of(user, person).await? {
            if !only_shared || wiki.is_shared {
                all.extend(wiki.memos_by(only_shared.then_some(user), most, before).await?);
            }
        }
        all.sort_by_key(|memo| (Reverse(memo.id), from_most(memo.of)));
        all.dedup_by_key(|memo| memo.id);
        all.truncate(most as usize);
        Ok(all)
    }

    async fn seen_memo(&self, id: Uuid, user: Uuid, person: Uuid) -> Result<Option<(Source, protocol::Audience)>> {
        let mut all = self.with_memo(id, user, person).await?;
        all.truncate(1);
        Ok(all.pop().map(|(wiki, memo)| (memo, wiki.of())))
    }

    /// Takes back what this person has said, wherever it is kept. What others have said only goes from this one wiki.
    pub async fn forget_here(&self, who: Uuid, wiki: &Wiki, id: Uuid) -> Result<()> {
        match wiki.memo_rows(Some(&[id])).await?.first() {
            Some(memo) if memo.said_by == Some(who) => self.forget_memo(id).await,
            _ => wiki.forget(id).await,
        }
    }

    async fn show_memo_to(&self, who: &Person, person: Uuid, id: Uuid, audience: protocol::Audience) -> Result<()> {
        let from = self.with_memo(id, who.id, person).await?;
        let Some((first, memo)) = from.first() else { return Err(WikiError::NotFound) };
        if let Some(why) = theirs_alone(memo, who.id) {
            return Err(refused(why));
        }
        let to = self.of(audience, who.id, person).await?;
        if !from.iter().any(|(wiki, _)| wiki.audience == to.audience) {
            let private = !to.is_shared && first.audience != Audience::Home;
            to.keep_as_well(&Source { private, ..memo.clone() }, first).await?;
        }
        for (wiki, _) in from.iter().filter(|(wiki, _)| wiki.audience != to.audience) {
            // Pages that only this person sees may still rest on it.
            if !to.is_read_by_all_of(wiki) || !wiki.is_needed(id).await? {
                wiki.forget(id).await?;
            }
        }
        self.tell_talks([memo.talk]);
        Ok(())
    }
}

/// Why this person can't hide a page from anyone who reads it.
fn why_stays(page: &PageRow, seen: &Seen, who: Uuid) -> Option<String> {
    let name = &page.cover.name;
    if page.added_by != Some(who) {
        Some(format!("Only the person who added or shared “{name}” can hide it from others"))
    } else if seen.lines.iter().any(|line| line.by_person.is_some_and(|by| by != who)) {
        Some(format!("Someone else added lines to “{name}”. Remove them before you hide the page from others"))
    } else {
        None
    }
}

/// Why this person can't choose at all who sees what somebody said.
fn theirs_alone(memo: &Source, who: Uuid) -> Option<&'static str> {
    (memo.said_by != Some(who)).then_some("Only the person who said this can change who sees it")
}

/// For an order in which those that more people read come first.
fn from_most(audience: protocol::Audience) -> u8 {
    match audience {
        protocol::Audience::Home => 0,
        protocol::Audience::Circle(_) => 1,
        protocol::Audience::Private => 2,
    }
}

impl Wiki {
    /// Keeps something that another wiki has from a talk. It has the same id everywhere, so that it is found when it has to
    /// go. First where to find it, so that it can never be there without anybody being able to take it back.
    async fn keep_as_well(&self, memo: &Source, from: &Self) -> Result<()> {
        let whose = |wiki: &Self| if let Audience::Own(whose) = wiki.audience { Some(whose) } else { None };
        sqlx::query(
            "insert into kept (memo, talk, message, whose)
             select memo, talk, message, $3 from kept where memo = $1 and whose is not distinct from $2
             on conflict do nothing",
        )
        .bind(memo.id)
        .bind(whose(from))
        .bind(whose(self))
        .execute(&self.all.0.home)
        .await?;
        // The keeper there has not seen it yet.
        sqlx::query(
            "insert into sources (id, kind, text, quote, said_by, said_by_name, said_at, talk, message, said_in, private,
                                  outside)
             values ($1, 'memo', $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) on conflict (id) do nothing",
        )
        .bind(memo.id)
        .bind(&memo.text)
        .bind(&memo.quote)
        .bind(memo.said_by)
        .bind(&memo.said_by_name)
        .bind(memo.said_at)
        .bind(memo.talk)
        .bind(memo.message)
        .bind(memo.said_in.as_str())
        .bind(memo.private)
        .bind(memo.outside)
        .execute(&self.pool)
        .await?;
        self.all.changed(self.audience, MEMOS, [memo.id]);
        Ok(())
    }

    /// Whether a page rests on it as it is now.
    async fn is_needed(&self, memo: Uuid) -> Result<bool> {
        let query = "select exists (select from line_sources s join lines l on l.id = s.line
                                    where s.source = $1 and l.gone_in is null)";
        Ok(sqlx::query_scalar(query).bind(memo).fetch_one(&self.pool).await?)
    }

    /// Whether everybody who reads the other one reads this one as well.
    fn is_read_by_all_of(&self, other: &Self) -> bool {
        let people = |wiki: &Self| -> Option<BTreeSet<Uuid>> {
            match wiki.of() {
                protocol::Audience::Home => None,
                protocol::Audience::Private => Some(wiki.person.into_iter().collect()),
                protocol::Audience::Circle(id) => Some(
                    self.all.0.circles.get(id).map(|circle| circle.people).unwrap_or_default().into_iter().collect(),
                ),
            }
        };
        match (people(self), people(other)) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(here), Some(there)) => here.is_superset(&there),
        }
    }

    /// Whether some of those who saw the page do not see it any more.
    async fn hand_over(&self, to: &Self, who: &Person, page: Uuid) -> Result<bool> {
        // Whoever changes the page meanwhile waits, and finds that it is not here any more.
        let mut here = Draft::of(&self.pool, page).await?;
        let seen = self.seen_by(&mut here.tx, here.lines.clone(), Sight::All, false).await?;
        if seen.lines.is_empty() {
            return Err(WikiError::NotFound);
        }
        let hides = !to.is_read_by_all_of(self);
        if hides && let Some(why) = why_stays(&here.page, &seen, who.id) {
            return Err(refused(why));
        }
        // Nobody added what a keeper wrote. Then whoever shares it can take it back.
        let arrives = PageRow { added_by: here.page.added_by.or(Some(who.id)), ..here.page.clone() };
        let mut there = Draft::arriving(&to.pool, &arrives).await?;
        let mut moving = Moving::new(self, to, who, &seen, &mut there).await?;
        let memos = moving.all(&seen, &mut there).await?;
        there.cover_with(here.page.cover.clone()).await?;
        there.has_files(&here.files(None).await?).await?;
        // First there and then gone here, so that an interruption can only leave it twice.
        let says = if hides { "Hidden from others" } else { "Shared" };
        there.finish(to, Some(who), Why { says, private: !to.is_shared, kind: Kind::Move, ..Why::default() }).await?;
        match hides {
            true => here.leave_nothing().await?,
            false => here.leave_for(to.of()).await?,
        }
        self.all.changed(self.audience, PAGES, [page, private_lines(page)]);
        if hides {
            // What somebody said goes with the only page that rests on it.
            for memo in memos {
                if !self.is_needed(memo).await? {
                    self.forget(memo).await?;
                }
            }
        }
        Ok(hides)
    }
}

/// The lines of a page on their way to another wiki.
struct Moving<'a> {
    from: &'a Wiki,
    to: &'a Wiki,
    who: &'a Person,
    /// Whoever reads the page from now on could read everything here before.
    is_inward: bool,
    /// What the others see as well.
    there: HashSet<Key>,
    /// What each source is called there. Nothing for one that stays.
    sources: HashMap<Uuid, Option<Uuid>>,
    /// The person who shares it, as a source.
    vouches: Option<Uuid>,
    /// Lines that the page had there before, the last ones first.
    former: Vec<Line>,
}

impl<'a> Moving<'a> {
    async fn new(from: &'a Wiki, to: &'a Wiki, who: &'a Person, seen: &Seen, there: &mut Draft) -> Result<Self> {
        let keys: Vec<Key> = seen.sources.values().filter_map(Source::key).collect();
        let former = there.former_lines().await?;
        let there = from.index().are_there(&to.reader, &keys).await;
        let is_inward = from.is_read_by_all_of(to);
        Ok(Self { from, to, who, is_inward, there, sources: HashMap::new(), vouches: None, former })
    }

    /// Brings all lines there. Gives back what went along of what this person said themselves.
    async fn all(&mut self, seen: &Seen, there: &mut Draft) -> Result<Vec<Uuid>> {
        // Only after an interruption there are any.
        let known = there.lines.clone();
        let mut place: Option<String> = None;
        let mut ids: HashMap<Uuid, Uuid> = HashMap::new();
        let mut against = Vec::new();
        for line in &seen.lines {
            let is_it = |other: &&Line| other.about == line.about && other.text == line.text;
            if let Some(same) = known.iter().find(is_it) {
                ids.insert(line.id, same.id);
                place = (!line.about).then(|| same.place.clone()).or(place);
                continue;
            }
            let new = match self.as_before(line, there).await? {
                Some(new) => new,
                None => {
                    let cites = self.cites(line, seen, there).await?;
                    // In front of others, the AI of this person says nothing about what only some of them know.
                    let private = !self.to.is_shared && self.from.audience != Audience::Home;
                    NewLine { cites, private, instead_of: None, against: None, ..again(line) }
                }
            };
            let at = if line.about { line.place.clone() } else { there.place_after(place.as_deref()) };
            let number = there.add(at.clone(), new).await?;
            place = (!line.about).then_some(at).or(place);
            let id = there.lines.iter().find(|line| line.number == number).map(|line| line.id).unwrap_or_default();
            ids.insert(line.id, id);
            against.extend(line.against.map(|other| (id, other)));
        }
        for (line, other) in against {
            if let Some(other) = ids.get(&other) {
                there.set_against(line, *other).await?;
            }
        }
        let is_said = |id: &&Uuid| {
            seen.sources.get(*id).is_some_and(|source| source.kind == "memo" && source.said_by == Some(self.who.id))
        };
        let went = self.sources.iter().filter(|(_, carried)| carried.is_some()).map(|(id, _)| id);
        Ok(went.filter(is_said).copied().collect())
    }

    /// The same line as when the page was there the last time, if everything that it rested on is still there.
    async fn as_before(&mut self, line: &Line, there: &mut Draft) -> Result<Option<NewLine>> {
        let is_it = |other: &Line| other.about == line.about && other.text == line.text;
        let Some(at) = self.former.iter().position(is_it) else { return Ok(None) };
        let former = self.former.remove(at);
        let named: Vec<Uuid> = former.cites.iter().map(|cite| cite.source).collect();
        let held = sources::hold(&mut there.tx, &named).await?;
        let is_there = named.iter().all(|source| held.contains_key(source));
        Ok(is_there.then(|| NewLine { gap: line.gap, against: None, ..again(&former) }))
    }

    async fn cites(&mut self, line: &Line, seen: &Seen, there: &mut Draft) -> Result<Vec<Cited>> {
        let (mut cites, mut stays) = (Vec::new(), false);
        for cite in line.cites.iter() {
            let carried = match seen.sources.get(&cite.source) {
                Some(source) => self.carry(source, seen, there).await?,
                None => None,
            };
            match carried {
                Some(source) => cites.push(Cited { source, ..cite.clone() }),
                None => stays = true,
            }
        }
        if stays {
            cites.push(Cited { source: self.voucher(there).await?, quote: String::new(), version: None });
        }
        Ok(cites)
    }

    /// The source there that says the same. Nothing if those who read it there must not see it.
    async fn carry(&mut self, source: &Source, seen: &Seen, there: &mut Draft) -> Result<Option<Uuid>> {
        if let Some(known) = self.sources.get(&source.id) {
            return Ok(*known);
        }
        let private = !self.to.is_shared && (source.private || self.from.audience != Audience::Home);
        let copy = |id: Uuid| Source { id, private, ..source.clone() };
        let carried = match source.key() {
            Some(key) if self.there.contains(&key) => Some(sources::add(&mut there.tx, &copy(Uuid::now_v7())).await?),
            Some(_) => None,
            None if source.kind == "memo" => {
                if self.is_inward {
                    // Not together with the page. It does no harm if it is there without one.
                    self.to.keep_as_well(&copy(source.id), self.from).await?;
                }
                self.is_inward.then_some(source.id)
            }
            // The AI may have been signed in there, so only what the lines quote goes along.
            None if source.kind == "web" && !self.is_inward => {
                let cites = seen.lines.iter().flat_map(|line| line.cites.iter());
                let mut quotes: Vec<&str> =
                    cites.filter(|cite| cite.source == source.id).map(|cite| cite.quote.as_str()).collect();
                quotes.dedup();
                let source = Source { text: quotes.join("\n"), ..copy(Uuid::now_v7()) };
                Some(sources::add(&mut there.tx, &source).await?)
            }
            // It says no more than the line itself.
            None => Some(sources::add(&mut there.tx, &copy(Uuid::now_v7())).await?),
        };
        self.sources.insert(source.id, carried);
        Ok(carried)
    }

    async fn voucher(&mut self, there: &mut Draft) -> Result<Uuid> {
        if let Some(known) = self.vouches {
            return Ok(known);
        }
        let source = Source {
            said_by: Some(self.who.id),
            said_by_name: self.who.name.clone(),
            said_at: Some(Timestamp::now().to_sqlx()),
            private: !self.to.is_shared,
            ..Source::new("shared")
        };
        let id = sources::add(&mut there.tx, &source).await?;
        self.vouches = Some(id);
        Ok(id)
    }
}
