//! Pages the way somebody may see them.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
};

use hub_index::{Audience, Key, Thing};
use hub_protocol::{
    self as protocol,
    wiki::{AppliesTo, SaidIn, WikiCard, WikiCite, WikiLine, WikiLink, WikiMention, WikiOrigin, WikiPage, WikiSource},
    wiki_data::live_values,
};
use hub_words::shortened;
use jiff::{Timestamp, tz::TimeZone};
use jiff_sqlx::{Date as SqlDate, Timestamp as SqlTimestamp};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, PgExecutor, types::Json};
use uuid::Uuid;

use crate::{
    Result, Wiki, WikiError,
    check::says,
    files::Belongs,
    mentions::{Mention, Names},
    text::{self, Written, heading, links},
};

/// What was private when it was written is only there for somebody who may know private things.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
    Open,
    All,
}

#[derive(Debug, Clone, FromRow)]
pub(crate) struct PageRow {
    pub id: Uuid,
    #[sqlx(flatten)]
    pub cover: Cover,
    pub known_as: String,
    pub former: Vec<String>,
    pub version: i32,
    /// The highest number that a line of it ever had.
    pub numbered: i32,
    /// The account of whoever added it. Nobody for what a keeper has added.
    pub added_by: Option<Uuid>,
}

/// Everything about a page that is not on it.
#[derive(Debug, Clone, Default, PartialEq, FromRow)]
pub(crate) struct Cover {
    pub folder: String,
    pub name: String,
    /// The AI has it in mind in every conversation.
    pub always: bool,
    /// When the AI goes by it, as [`AppliesTo`] writes it. Nothing if it says what is known.
    applies_to: Option<String>,
    /// Where it was brought in from.
    pub origin: Option<Json<WikiOrigin>>,
}

pub(crate) const COVER: &str = "folder, name, always, applies_to, origin";

/// What people know a page as that applies to this, in the search and in Activity.
pub(crate) fn kind_of(applies_to: Option<&AppliesTo>) -> &'static str {
    match applies_to {
        Some(applies_to) if applies_to.is_skill() => "skill",
        Some(applies_to) if applies_to.tells_the_assistant() => "instructions",
        _ => "wiki",
    }
}

impl Cover {
    pub fn new(folder: &str, name: &str) -> Self {
        Self { folder: folder.into(), name: name.into(), ..Self::default() }
    }

    pub fn applies_to(&self) -> Option<AppliesTo> {
        self.applies_to.as_deref().and_then(|word| word.parse().ok())
    }

    /// Whether it says what the AI should do. Then it is not one of the pages that are always in mind besides.
    pub fn is_instructions(&self) -> bool {
        self.applies_to.is_some()
    }

    /// What people know it as.
    pub fn kind(&self) -> &'static str {
        kind_of(self.applies_to().as_ref())
    }

    /// Where people find it. Skills have a page of their own, whatever folder they are in.
    pub fn place(&self) -> &str {
        if self.applies_to().is_some_and(|applies_to| applies_to.is_skill()) { "Skills" } else { &self.folder }
    }

    pub fn with(self, always: bool, applies_to: Option<&AppliesTo>) -> Self {
        Self { always: always && applies_to.is_none(), applies_to: applies_to.map(AppliesTo::to_string), ..self }
    }

    /// With what `to` says, wherever this still says the same as `from`.
    pub fn back(self, from: &Self, to: &Self) -> Self {
        fn earlier<T: PartialEq + Clone>(now: T, from: &T, to: &T) -> T {
            if now == *from { to.clone() } else { now }
        }
        Self {
            folder: earlier(self.folder, &from.folder, &to.folder),
            name: earlier(self.name, &from.name, &to.name),
            always: earlier(self.always, &from.always, &to.always),
            applies_to: earlier(self.applies_to, &from.applies_to, &to.applies_to),
            origin: earlier(self.origin, &from.origin, &to.origin),
        }
    }

    /// With what is different between these two.
    pub fn changed(self, before: &Self, after: Self) -> Self {
        fn newer<T: PartialEq>(now: T, before: &T, after: T) -> T {
            if after == *before { now } else { after }
        }
        Self {
            folder: newer(self.folder, &before.folder, after.folder),
            name: newer(self.name, &before.name, after.name),
            always: newer(self.always, &before.always, after.always),
            applies_to: newer(self.applies_to, &before.applies_to, after.applies_to),
            origin: newer(self.origin, &before.origin, after.origin),
        }
    }
}

pub(crate) fn known_as(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

impl PageRow {
    /// Whether a link to this name leads here.
    pub fn is_called(&self, name: &str) -> bool {
        let name = known_as(name);
        self.known_as == name || self.former.contains(&name) || self.is_at(&name)
    }

    /// Whether this is its name behind that of its folder, as in `House/Kitchen/Oven`. Lists of pages show them so.
    fn is_at(&self, path: &str) -> bool {
        let folder = path.strip_suffix(&self.known_as).and_then(|before| before.trim_end().strip_suffix('/'));
        folder.is_some_and(|folder| is_the_end_of(&self.cover.folder, folder))
    }
}

/// Whether these are the last steps on the way to a folder, or all of them.
pub(crate) fn is_the_end_of(folder: &str, steps: &str) -> bool {
    let known = |folder: &str| folder.split('/').map(known_as).filter(|step| !step.is_empty()).collect::<Vec<_>>();
    let steps = known(steps);
    !steps.is_empty() && known(folder).ends_with(&steps)
}

/// The page that somebody means. What is called so now comes before what was called so once.
pub(crate) fn named<'a>(rows: &'a [PageRow], name: &str) -> Option<&'a PageRow> {
    let known_as = known_as(name);
    rows.iter().find(|row| row.known_as == known_as).or_else(|| rows.iter().find(|row| row.is_called(name)))
}

#[derive(Debug, Clone, FromRow)]
pub(crate) struct Line {
    pub id: Uuid,
    pub page: Uuid,
    pub number: i32,
    pub place: String,
    pub about: bool,
    pub text: String,
    pub gap: bool,
    pub by_person: Option<Uuid>,
    pub by_name: String,
    pub private: bool,
    pub made_in: i32,
    pub made_at: SqlTimestamp,
    pub against: Option<Uuid>,
    pub check_on: Option<SqlDate>,
    /// Read together with the line. If they were read a moment later and somebody took a source back in between, the line
    /// would look like one that rests on nothing.
    pub cites: Json<Vec<Cited>>,
}

/// What a line rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Cited {
    pub source: Uuid,
    /// The words that say so.
    pub quote: String,
    /// What the source was like then.
    pub version: Option<i64>,
}

#[derive(Debug, Clone, FromRow)]
pub(crate) struct Source {
    pub id: Uuid,
    pub kind: String,
    pub part: Option<String>,
    pub thing: Option<Uuid>,
    pub address: Option<String>,
    pub title: String,
    pub text: String,
    pub quote: String,
    pub said_by: Option<Uuid>,
    pub said_by_name: String,
    pub said_at: Option<SqlTimestamp>,
    pub talk: Option<Uuid>,
    pub message: Option<Uuid>,
    #[sqlx(try_from = "String")]
    pub said_in: SaidIn,
    pub private: bool,
    pub outside: bool,
    pub added_at: SqlTimestamp,
    /// Somebody deleted it, and can still restore it. Until then, nobody sees what rests on it.
    pub is_deleted: bool,
    /// The version of the page with which somebody wrote it there.
    pub came_with: Option<i32>,
}

pub(crate) const PAGE: &str =
    "id, folder, name, always, applies_to, origin, known_as, former, version, numbered, added_by";
pub(crate) const LINE: &str = "id, page, number, place, about, text, gap, by_person, by_name, private, made_in, \
                               made_at, against, check_on,
                               (select coalesce(jsonb_agg(jsonb_build_object(
                                           'source', source, 'quote', quote, 'version', version) order by nth), '[]')
                                from line_sources where line = lines.id) as cites";
pub(crate) const SOURCE: &str = "id, kind, part, thing, address, title, text, quote, said_by, said_by_name, \
                                 said_at, talk, message, said_in, private, outside, added_at, \
                                 deleted_at is not null as is_deleted, \
                                 (select min(version) from edit_sources
                                  where source = sources.id and sources.kind = 'hand') as came_with";

impl Source {
    /// What the search calls it, for what another part of the hub keeps.
    pub fn key(&self) -> Option<Key> {
        Some(Key::new(self.part.clone()?, self.thing?))
    }

    /// Everything that it says, for what the wiki keeps itself.
    pub fn says(&self) -> String {
        [self.title.as_str(), &self.text, &self.quote].join("\n")
    }

    /// In a few words, for a footnote and for the AI.
    pub fn in_words(&self, zone: &TimeZone) -> String {
        let mut words = Vec::new();
        match self.kind.as_str() {
            "memo" => words.push(format!("“{}”", short(if self.quote.is_empty() { &self.text } else { &self.quote }))),
            "hand" => words.push("written here".into()),
            "shared" => words.push("shared by".into()),
            kind => words.push(format!("{} ({kind})", short(&self.title))),
        }
        if !self.said_by_name.is_empty() {
            words.push(self.said_by_name.clone());
        }
        if let Some(at) = self.said_at {
            words.push(zone.to_datetime(at.to_jiff()).strftime("%-d %B %Y").to_string());
        }
        words.extend(self.address.clone());
        words.join(", ")
    }

    pub fn shown(&self) -> WikiSource {
        WikiSource {
            id: self.id,
            kind: self.kind.clone(),
            title: self.title.clone(),
            part: self.part.clone(),
            thing: self.thing,
            address: self.address.clone(),
            text: if self.quote.is_empty() { self.text.clone() } else { self.quote.clone() },
            by: (!self.said_by_name.is_empty()).then(|| self.said_by_name.clone()),
            at: self.said_at.map(SqlTimestamp::to_jiff),
            talk: self.talk,
            message: self.message,
            said_in: self.said_in,
            outside: self.outside,
            version: self.came_with.map(|version| version as u32),
        }
    }
}

pub(crate) fn short(text: &str) -> String {
    const LONGEST: usize = 120;
    shortened(text, LONGEST)
}

/// Lines with their sources, after leaving out what this reader may not see.
pub(crate) struct Seen {
    pub lines: Vec<Line>,
    pub sources: HashMap<Uuid, Source>,
    /// Lines with a source that does not say that any more.
    pub changed: HashSet<(Uuid, Uuid)>,
}

pub(crate) async fn sources_by_id(ids: &[Uuid], on: impl PgExecutor<'_>) -> sqlx::Result<HashMap<Uuid, Source>> {
    let query = format!("select {SOURCE} from sources where id = any($1)");
    let rows: Vec<Source> = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(ids).fetch_all(on).await?;
    Ok(rows.into_iter().map(|source| (source.id, source)).collect())
}

/// A source can change without taking back what it was named for.
fn is_different(cite: &Cited, now: &Thing) -> bool {
    cite.version.is_some_and(|known| known != now.version.cast_signed())
        && (cite.quote.is_empty() || !says(&text_of(now), &cite.quote))
}

/// Everything that can be read of a thing.
pub(crate) fn text_of(thing: &Thing) -> String {
    let parts = thing.parts.iter().map(|part| part.text.as_str());
    [thing.title.as_str(), &thing.within].into_iter().chain(parts).collect::<Vec<_>>().join("\n")
}

/// A heading without a line below it is not shown.
pub(crate) fn without_empty_headings(lines: Vec<Line>) -> Vec<Line> {
    let levels: Vec<Option<usize>> = lines.iter().map(|line| heading(&line.text)).collect();
    let holds = |at: usize, level: usize| {
        let below = levels[at + 1..].iter().take_while(|other| other.is_none_or(|other| other > level));
        below.into_iter().any(Option::is_none)
    };
    let keep: Vec<bool> =
        levels.iter().enumerate().map(|(at, level)| level.is_none_or(|level| holds(at, level))).collect();
    lines.into_iter().zip(keep).filter_map(|(line, keep)| keep.then_some(line)).collect()
}

impl Wiki {
    /// Leaves out what may not be seen. `lines` are of one page or of many, in the order of the pages.
    pub(crate) async fn seen(&self, lines: Vec<Line>, sight: Sight, look_closely: bool) -> Result<Seen> {
        self.seen_by(&mut *self.pool.acquire().await?, lines, sight, look_closely).await
    }

    /// The same for whoever is changing a page. If they waited for another connection as well, and others with a connection
    /// for the page, nobody would get on.
    pub(crate) async fn seen_by(
        &self,
        on: &mut PgConnection,
        mut lines: Vec<Line>,
        sight: Sight,
        look_closely: bool,
    ) -> Result<Seen> {
        lines.retain(|line| sight == Sight::All || !line.private);
        let named: HashSet<Uuid> = lines.iter().flat_map(|line| line.cites.iter()).map(|cite| cite.source).collect();
        let sources = sources_by_id(&named.into_iter().collect::<Vec<_>>(), &mut *on).await?;

        let keys: Vec<Key> = sources.values().filter_map(Source::key).collect();
        let mut changed = HashSet::new();
        let there: HashSet<Key> = if look_closely {
            let things = self.index().things(&self.reader, &keys).await.map_err(WikiError::Source)?;
            let now: HashMap<Key, Thing> = things.into_iter().map(|(_, thing)| (thing.key.clone(), thing)).collect();
            for (line, cite) in lines.iter().flat_map(|line| line.cites.iter().map(|cite| (line.id, cite))) {
                let thing = sources.get(&cite.source).and_then(Source::key).and_then(|key| now.get(&key));
                if thing.is_some_and(|thing| is_different(cite, thing)) {
                    changed.insert((line, cite.source));
                }
            }
            now.into_keys().collect()
        } else {
            self.index().are_there(&self.reader, &keys).await
        };
        let is_there = |source: &Uuid| {
            sources.get(source).is_some_and(|source| {
                !source.is_deleted
                    && source.key().is_none_or(|key| there.contains(&key))
                    && (sight == Sight::All || !source.private)
            })
        };
        lines.retain(|line| line.cites.iter().all(|cite| is_there(&cite.source)));
        let mut pages: Vec<Vec<Line>> = Vec::new();
        for line in lines {
            match pages.last_mut().filter(|page| page[0].page == line.page) {
                Some(page) => page.push(line),
                None => pages.push(vec![line]),
            }
        }
        let lines = pages.into_iter().flat_map(without_empty_headings).collect();
        Ok(Seen { lines, sources, changed })
    }

    /// The line of a page with this number, whether or not it is still there.
    pub(crate) async fn line_ever(&self, page: Uuid, number: u32, sight: Sight) -> Result<Option<Line>> {
        self.page_row(page).await?;
        let query = format!("select {LINE} from lines where page = $1 and number = $2 and not about");
        let line = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(page).bind(number as i32);
        let line: Vec<Line> = line.fetch_all(&self.pool).await?;
        Ok(self.seen(line, sight, false).await?.lines.into_iter().next())
    }

    /// The lines of a page now, or as they were in an earlier version.
    pub(crate) async fn lines_of(&self, page: Uuid, version: Option<i32>) -> Result<Vec<Line>> {
        let query = format!(
            "select {LINE} from lines where page = $1
                 and case when $2::int is null then gone_in is null
                          else made_in <= $2 and (gone_in is null or gone_in > $2) end
             order by about desc, place, number"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(page).bind(version).fetch_all(&self.pool).await?)
    }

    pub(crate) async fn page_row(&self, page: Uuid) -> Result<PageRow> {
        let query = format!("select {PAGE} from pages where id = $1 and gone_at is null");
        let row = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(page).fetch_optional(&self.pool).await?;
        row.ok_or(WikiError::NotFound)
    }

    /// The page with this name, whatever letters are large and whether or not its folder stands before it.
    pub async fn page_called(&self, name: &str, sight: Sight) -> Result<WikiPage> {
        let id = named(&self.rows().await?, name).map(|row| row.id);
        self.page(id.ok_or(WikiError::NotFound)?, None, sight).await
    }

    /// A page as it is, or as it was in an earlier version. Whoever may not see any of it does not learn that it is there.
    pub async fn page(&self, id: Uuid, version: Option<u32>, sight: Sight) -> Result<WikiPage> {
        let row = self.page_row(id).await?;
        let lines = self.lines_of(id, version.map(|version| version as i32)).await?;
        let seen = self.seen(lines, sight, true).await?;
        if seen.lines.is_empty() {
            return Err(WikiError::NotFound);
        }
        let cards = self.cards(sight).await?;
        let mut card = cards.iter().find(|card| card.id == id).cloned().unwrap_or_else(|| self.empty_card(&row));
        let (about, lines): (Vec<&Line>, Vec<&Line>) = seen.lines.iter().partition(|line| line.about);
        card.about = about.first().map(|line| line.text.clone()).unwrap_or_default();

        let mut order: Vec<Uuid> = Vec::new();
        for cite in lines.iter().flat_map(|line| line.cites.iter()) {
            if !order.contains(&cite.source) {
                order.push(cite.source);
            }
        }
        let place = |source: Uuid| order.iter().position(|known| *known == source).map_or(0, |at| at as u32 + 1);
        let numbers: BTreeMap<Uuid, u32> = lines.iter().map(|line| (line.id, line.number as u32)).collect();
        let mut shown: Vec<WikiLine> = lines
            .iter()
            .map(|line| WikiLine {
                number: line.number as u32,
                text: line.text.clone(),
                mentions: Vec::new(),
                gap: line.gap,
                by: line.by_person.map(|_| line.by_name.clone()),
                at: line.made_at.to_jiff(),
                sources: line
                    .cites
                    .iter()
                    .map(|cite| WikiCite {
                        source: place(cite.source),
                        quote: cite.quote.clone(),
                        changed: seen.changed.contains(&(line.id, cite.source)),
                    })
                    .collect(),
                private: line.private,
                against: line.against.and_then(|against| numbers.get(&against).copied()),
                check_on: line.check_on.map(SqlDate::to_jiff),
            })
            .collect();
        let zone = TimeZone::UTC;
        let named: Vec<&Source> = order.iter().filter_map(|id| seen.sources.get(id)).collect();
        let written: Vec<Written> = shown.iter().map(written).collect();
        let linked_from = self.linking_to(&row, &cards, sight).await?;
        let links = self.leading_to(&row, &mut shown, &cards, sight).await?;
        let belongs = Belongs::to(&row.cover, shown.iter().map(|line| &*line.text));
        let mut files = self.files_of(id, version.map(|version| version as i32)).await?;
        files.retain(|file| belongs.has(&file.path));
        let origin = match version {
            Some(version) => self.cover_then(id, version as i32).await?.origin,
            None => row.cover.origin.clone(),
        };
        Ok(WikiPage {
            version: version.unwrap_or(row.version as u32),
            text: text::write(&written, &named.iter().map(|source| source.in_words(&zone)).collect::<Vec<_>>()),
            sources: named.iter().map(|source| source.shown()).collect(),
            lines: shown,
            links,
            linked_from,
            card,
            values: Vec::new(),
            files,
            origin: origin.map(|origin| origin.0),
        })
    }

    pub(crate) fn empty_card(&self, row: &PageRow) -> WikiCard {
        WikiCard {
            of: self.of(),
            id: row.id,
            folder: row.cover.folder.clone(),
            name: row.cover.name.clone(),
            about: String::new(),
            changed_at: Timestamp::now(),
            changed_by: None,
            always: row.cover.always,
            applies_to: row.cover.applies_to(),
            lines: 0,
            open: 0,
        }
    }

    /// Where the links in the lines of this page lead. The first time that another page is named without a link, that leads
    /// there as well.
    async fn leading_to(
        &self,
        page: &PageRow,
        lines: &mut [WikiLine],
        cards: &[WikiCard],
        sight: Sight,
    ) -> Result<Vec<WikiLink>> {
        let within_reach = self.within_reach(cards, sight).await?;
        let written: BTreeSet<String> = lines.iter().flat_map(|line| links(&line.text)).collect();
        let find = |name: &String| {
            let mut found = within_reach.iter().filter_map(|(of, rows)| Some((*of, named(rows, name)?.id)));
            found.next().map(|(of, page)| WikiLink { name: name.clone(), of, page })
        };
        let links: Vec<WikiLink> = written.iter().filter_map(find).collect();

        let mut linked: HashSet<_> = links.iter().map(|link| (link.of, link.page)).collect();
        linked.insert((self.of(), page.id));
        let all = within_reach.iter().flat_map(|(of, rows)| rows.iter().map(|row| (row, (*of, row.id))));
        let mentions = Names::new(all).in_lines(lines.iter().map(|line| &line.text[..]));
        for (line, mut mentions) in lines.iter_mut().zip(mentions) {
            let values = live_values(&line.text);
            let is_in_value = |at: &Range<usize>| values.iter().any(|(value, _)| value.contains(&at.start));
            mentions.retain(|mention| !is_in_value(&mention.at) && linked.insert(mention.to));
            let shown = mentions.into_iter().map(|Mention { at, to: (of, page) }| WikiMention { at, of, page });
            line.mentions = shown.collect();
        }
        Ok(links)
    }

    /// The pages that a link can lead to: those beside this one come first, then those of the family and of groups.
    async fn within_reach(&self, cards: &[WikiCard], sight: Sight) -> Result<Vec<(protocol::Audience, Vec<PageRow>)>> {
        let mut others = Vec::new();
        if self.sees_home && self.audience != Audience::Home {
            others.push(self.all.home());
        }
        // A page of their own can be with a group by now.
        if let Some(person) = self.person.filter(|_| sight == Sight::All) {
            others.extend(self.all.of_circles(person).await?);
        }
        let mut all = vec![(self.of(), self.rows_of(cards).await?)];
        for other in others {
            let cards = other.cards(sight).await?;
            all.push((other.of(), other.rows_of(&cards).await?));
        }
        Ok(all)
    }

    async fn rows_of(&self, cards: &[WikiCard]) -> Result<Vec<PageRow>> {
        let ids: HashSet<Uuid> = cards.iter().map(|card| card.id).collect();
        let mut rows = self.rows().await?;
        rows.retain(|row| ids.contains(&row.id));
        Ok(rows)
    }

    /// Pages in which somebody reads of this one, with a link or without.
    async fn linking_to(&self, page: &PageRow, cards: &[WikiCard], sight: Sight) -> Result<Vec<WikiCard>> {
        let seen = self.seen(self.all_lines().await?, sight, false).await?;
        let rows = self.rows_of(cards).await?;
        let names = Names::new(rows.iter().map(|row| (row, row.id)));
        let leads_here = |lines: &&[Line]| {
            let mut mentions = names.in_lines(lines.iter().map(|line| &line.text[..])).into_iter().flatten();
            mentions.any(|mention| mention.to == page.id)
                || lines.iter().any(|line| links(&line.text).iter().any(|link| page.is_called(link)))
        };
        let pages = seen.lines.chunk_by(|one, next| one.page == next.page);
        let from: HashSet<Uuid> = pages.filter(leads_here).map(|lines| lines[0].page).collect();
        Ok(cards.iter().filter(|card| card.id != page.id && from.contains(&card.id)).cloned().collect())
    }

    /// Every page of which this reader may see something, by folder and name.
    pub async fn cards(&self, sight: Sight) -> Result<Vec<WikiCard>> {
        let mut pages = self.rows().await?;
        pages.sort_by_cached_key(|page| (page.cover.folder.to_lowercase(), page.known_as.clone()));
        let seen = self.seen(self.all_lines().await?, sight, false).await?;
        let mut lines: HashMap<Uuid, Vec<&Line>> = HashMap::new();
        for line in &seen.lines {
            lines.entry(line.page).or_default().push(line);
        }
        let there: HashSet<Uuid> = seen.lines.iter().map(|line| line.id).collect();
        Ok(pages
            .iter()
            .filter_map(|row| {
                let lines = lines.get(&row.id)?;
                let last = lines.iter().max_by_key(|line| (line.made_in, line.number))?;
                let is_open = |line: &&&Line| line.against.is_some_and(|against| there.contains(&against));
                Some(WikiCard {
                    about: lines.iter().find(|line| line.about).map(|line| line.text.clone()).unwrap_or_default(),
                    changed_at: last.made_at.to_jiff(),
                    changed_by: last.by_person.map(|_| last.by_name.clone()),
                    lines: lines.iter().filter(|line| !line.about).count() as u32,
                    open: lines.iter().filter(is_open).count() as u32,
                    ..self.empty_card(row)
                })
            })
            .collect())
    }

    pub(crate) async fn rows(&self) -> Result<Vec<PageRow>> {
        let query = format!("select {PAGE} from pages where gone_at is null");
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).fetch_all(&self.pool).await?)
    }

    /// The lines of all pages as they are now.
    pub(crate) async fn all_lines(&self) -> Result<Vec<Line>> {
        let query = format!("select {LINE} from lines where gone_in is null order by page, about desc, place, number");
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).fetch_all(&self.pool).await?)
    }

    pub(crate) async fn lines_on(&self, pages: &[Uuid]) -> Result<Vec<Line>> {
        let query = format!(
            "select {LINE} from lines where gone_in is null and page = any($1)
             order by page, about desc, place, number"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(pages).fetch_all(&self.pool).await?)
    }
}

pub(crate) fn written(line: &WikiLine) -> Written {
    Written { text: line.text.clone(), gap: line.gap, notes: line.sources.iter().map(|cite| cite.source).collect() }
}
