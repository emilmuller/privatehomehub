//! What pages show from the databases. The wiki only knows what is written there, see [`hub_protocol::wiki_data`], and
//! somebody else runs it.
//!
//! It is always the database of the same people that the page is for, so nobody sees more on a page than they may.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use futures::future::{BoxFuture, join_all};
use hub_home::{Home, Origin};
use hub_index::Audience;
use hub_protocol::{
    self as protocol, Person,
    screens::{Look, Touch},
    tables::{RowOrigin, TableCard, TableChange, TableChanged, TableRows, TableView},
    wiki::{AppliesTo, WikiCard, WikiPage, WikiValue, WikiValueNow},
    wiki_data::{LiveBlock, live_values},
};
use hub_web::ApiError;
use uuid::Uuid;

use crate::{Result, Sight, Wiki, WikiError, Wikis, page::sources_by_id, refused, text::is_code};

/// For whom something is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewing {
    /// The people whose database it comes from.
    pub of: protocol::Audience,
    /// The account or the circle that this database belongs to. Nobody for the home.
    pub owner: Option<Uuid>,
    /// Who looks. Nobody if it is for the AI or for the hub itself.
    pub person: Option<Uuid>,
    /// That of the home if nobody says so.
    pub time_zone: Option<String>,
}

/// Somebody in front of a page. What a program in it wants to find again is kept for them and this page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Visit {
    pub page: Uuid,
    pub user: Uuid,
    pub person: Uuid,
}

/// Runs what pages ask the databases for.
pub trait Data: Send + Sync {
    /// What a block shows now, after doing something if somebody has pressed something in it. `name` is that of the page.
    fn look<'a>(
        &'a self,
        viewing: &'a Viewing,
        visit: Visit,
        name: &'a str,
        block: LiveBlock<'a>,
        touch: Touch,
    ) -> BoxFuture<'a, Result<Look, ApiError>>;

    /// The same in words. One that is `new` has to look right as well.
    fn tell<'a>(
        &'a self,
        viewing: &'a Viewing,
        block: LiveBlock<'a>,
        new: bool,
    ) -> BoxFuture<'a, Result<String, Wrong>>;

    /// What stands between words, in the same order.
    fn values<'a>(&'a self, viewing: &'a Viewing, asks: Vec<&'a str>) -> BoxFuture<'a, Vec<Result<String, Wrong>>>;

    /// All tables of the database, those that people and the AI made first.
    fn tables<'a>(&'a self, viewing: &'a Viewing) -> BoxFuture<'a, Result<Vec<TableCard>, ApiError>>;

    /// A part of one of them.
    fn table<'a>(
        &'a self,
        viewing: &'a Viewing,
        name: &'a str,
        view: &'a TableView,
    ) -> BoxFuture<'a, Result<TableRows, ApiError>>;

    /// Changes one of them in the name of whoever is behind the request.
    fn change_table<'a>(
        &'a self,
        viewing: &'a Viewing,
        name: &'a str,
        change: &'a TableChange,
    ) -> BoxFuture<'a, Result<TableChanged, ApiError>>;

    /// Where the values of one row are from, the latest first, and whether each of them is all that the row says.
    fn origins<'a>(
        &'a self,
        viewing: &'a Viewing,
        name: &'a str,
        key: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<(Origin, bool)>, ApiError>>;

    /// The database itself.
    fn database<'a>(&'a self, viewing: &'a Viewing) -> BoxFuture<'a, Result<Home, ApiError>>;
}

/// Why something cannot be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wrong {
    /// It will never work like this.
    Broken(String),
    /// The database may only be busy.
    Unclear(String),
}

impl Wrong {
    fn words(&self) -> &str {
        match self {
            Self::Broken(words) | Self::Unclear(words) => words,
        }
    }
}

/// Something on a page that comes from the databases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnPage {
    /// The name of the page.
    pub page: String,
    /// The line that it is in.
    pub line: String,
}

impl Wikis {
    /// From now on, pages can show data.
    pub fn show_data(&self, data: Arc<dyn Data>) {
        let _ = self.0.data.set(data);
    }
}

impl Wiki {
    /// Nothing for a chat, which has no database of its own.
    fn viewing(&self, person: Option<Uuid>, time_zone: Option<String>) -> Option<Viewing> {
        let owner = match self.audience {
            Audience::Home => None,
            Audience::Own(whose) => Some(whose),
        };
        let is_chat = owner.is_some_and(|owner| self.is_shared && !self.all.0.circles.is_there(owner));
        (!is_chat).then(|| Viewing { of: self.of(), owner, person, time_zone })
    }

    /// The tables of the database that belongs to the same people, with the page that says how to use each.
    pub async fn tables(&self) -> Result<Vec<TableCard>, ApiError> {
        // A chat has none.
        let Ok((data, viewing)) = self.data(None, None) else { return Ok(Vec::new()) };
        let mut cards = data.tables(&viewing).await?;
        let pages = self.pages_about_tables().await?;
        for card in &mut cards {
            card.page = pages.iter().find(|(name, _)| *name == card.name).map(|(_, page)| *page);
        }
        Ok(cards)
    }

    pub async fn table(&self, name: &str, view: &TableView, zone: Option<String>) -> Result<TableRows, ApiError> {
        let (data, viewing) = self.data(None, zone).map_err(|_| ApiError::not_found())?;
        let mut table = data.table(&viewing, name, view).await?;
        let pages = self.pages_about_tables().await?;
        table.card.page = pages.into_iter().find(|(about, _)| about == name).map(|(_, page)| page);
        Ok(table)
    }

    pub async fn change_table(
        &self,
        name: &str,
        change: &TableChange,
        zone: Option<String>,
    ) -> Result<TableChanged, ApiError> {
        let (data, viewing) = self.data(None, zone).map_err(|_| ApiError::not_found())?;
        let changed = data.change_table(&viewing, name, change).await?;
        // A row tells the apps by itself, and what it means doesn't.
        if matches!(change, TableChange::Explain { .. }) {
            self.all.tell(self.audience);
        }
        Ok(changed)
    }

    /// Where the values of a row are from. `people` are those at home.
    pub async fn origins(&self, name: &str, key: &[String], people: &[Person]) -> Result<Vec<RowOrigin>, ApiError> {
        let (data, viewing) = self.data(None, None).map_err(|_| ApiError::not_found())?;
        let origins = data.origins(&viewing, name, key).await?;
        let ids: Vec<Uuid> = origins.iter().filter_map(|(origin, _)| Some(origin.rests_on.as_ref()?.source)).collect();
        let sources = sources_by_id(&ids, &self.pool).await.map_err(WikiError::from)?;
        let shown = |(origin, is_all): (Origin, bool)| {
            let (source, quote) = origin.rests_on.map(|rests| (rests.source, rests.quote)).unzip();
            RowOrigin {
                columns: if is_all { Vec::new() } else { origin.columns },
                source: source.and_then(|id| Some(sources.get(&id)?.shown())),
                quote: quote.unwrap_or_default(),
                by: people.iter().find(|person| Some(person.id) == origin.person).cloned(),
                by_assistant: origin.by_assistant,
                at: origin.at,
            }
        };
        Ok(origins.into_iter().map(shown).collect())
    }

    /// The database of these people. Nothing for a chat, which has none.
    async fn database(&self) -> Result<Option<Home>> {
        let Ok((data, viewing)) = self.data(None, None) else { return Ok(None) };
        let database = data.database(&viewing).await;
        Ok(Some(database.map_err(|error| WikiError::Source(anyhow::anyhow!("{}", error.problem.title)))?))
    }

    /// The titles of the tables in which something rests on these sources.
    pub(crate) async fn tables_resting_on(&self, sources: &[Uuid]) -> Result<Vec<(Uuid, String)>> {
        match self.database().await? {
            Some(home) if !sources.is_empty() => {
                let tables = home.tables_resting_on(sources).await?;
                Ok(tables.into_iter().map(|(source, name)| (source, TableCard::title_of(&name))).collect())
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Takes what only this source has said out of the tables as well.
    pub(crate) async fn let_go_in_tables(&self, source: Uuid) -> Result<()> {
        match self.database().await? {
            Some(home) => Ok(home.let_go_of(source).await?),
            None => Ok(()),
        }
    }

    async fn pages_about_tables(&self) -> Result<Vec<(String, Uuid)>> {
        let cards = self.cards(Sight::All).await?;
        let about = |card: &WikiCard| match &card.applies_to {
            Some(AppliesTo::Topic(topic)) => Some((topic.as_table()?.to_owned(), card.id)),
            _ => None,
        };
        Ok(cards.iter().filter_map(about).collect())
    }

    /// Who runs it, and for whom.
    fn data(&self, person: Option<Uuid>, time_zone: Option<String>) -> Result<(&Arc<dyn Data>, Viewing), Wrong> {
        let viewing = self.viewing(person, time_zone);
        let viewing = viewing.ok_or_else(|| Wrong::Broken("A page of a chat cannot show data".into()))?;
        let data = self.all.0.data.get().ok_or_else(|| Wrong::Unclear("Nothing can be shown yet".into()))?;
        Ok((data, viewing))
    }

    /// The page with its values between the words, as they are now.
    pub async fn with_values(&self, mut page: WikiPage, person: Option<Uuid>, time_zone: Option<String>) -> WikiPage {
        let asked: BTreeSet<&str> =
            page.lines.iter().flat_map(|line| live_values(&line.text)).map(|(_, asks)| asks).collect();
        if asked.is_empty() {
            return page;
        }
        let asked: Vec<&str> = asked.into_iter().collect();
        let now = match self.data(person, time_zone) {
            Ok((data, viewing)) => data.values(&viewing, asked.clone()).await,
            Err(wrong) => asked.iter().map(|_| Err(wrong.clone())).collect(),
        };
        let value = |(asks, now): (&str, Result<String, Wrong>)| WikiValue {
            asks: asks.to_owned(),
            is: match now {
                Ok(text) => WikiValueNow::Text(text),
                Err(wrong) => WikiValueNow::Problem(wrong.words().to_owned()),
            },
        };
        let values = asked.into_iter().zip(now).map(value).collect();
        page.values = values;
        page
    }

    /// The page for whoever only reads text. What its blocks show now is in their place.
    pub(crate) async fn with_blocks_as_text(&self, mut page: WikiPage) -> WikiPage {
        let now = self.lines_with_data(&page).await;
        for line in &mut page.lines {
            let Some(block) = LiveBlock::read(&line.text) else { continue };
            let Some(says) = now.get(&line.number) else { continue };
            // What a program shows is no Markdown.
            let says = if block.is_query() { says.clone() } else { format!("```text\n{}\n```", says.trim_end()) };
            // Two of these signs would end the comment.
            let asks = Some(block.code).filter(|code| !code.contains("--"));
            line.text = says + &asks.map(|code| format!("\n\n<!-- live\n{code}\n-->")).unwrap_or_default();
        }
        page
    }

    /// What the block in this line shows, also if the line is only on an earlier version of the page.
    pub async fn look(&self, visit: Visit, line: u32, touch: Touch) -> Result<Look, ApiError> {
        let (data, viewing) = self.data(Some(visit.person), touch.time_zone.clone()).map_err(wrong_for_apps)?;
        let line = self.line_ever(visit.page, line, Sight::All).await?.ok_or_else(ApiError::not_found)?;
        let block = LiveBlock::read(&line.text).ok_or_else(ApiError::not_found)?;
        let name = self.page_row(visit.page).await?.cover.name;
        data.look(&viewing, visit, &name, block, touch).await
    }

    /// The lines of a page that show data, by their numbers, with what they say now for whoever reads the page as a text.
    /// What does not work says why.
    pub async fn lines_with_data(&self, page: &WikiPage) -> BTreeMap<u32, String> {
        let page = self.with_values(page.clone(), None, None).await;
        let line = async |line: &protocol::wiki::WikiLine| {
            let says = match LiveBlock::read(&line.text) {
                Some(block) => match self.data(None, None) {
                    Ok((data, viewing)) => data.tell(&viewing, block, false).await,
                    Err(wrong) => Err(wrong),
                },
                None if live_values(&line.text).is_empty() => return None,
                None => Ok(page.in_words(&line.text)),
            };
            Some((line.number, says.unwrap_or_else(|wrong| format!("(cannot be shown: {})", wrong.words()))))
        };
        join_all(page.lines.iter().map(line)).await.into_iter().flatten().collect()
    }

    /// Whether these new lines of a page can show what they are to show. The error is for whoever wrote them. A run without
    /// anybody who watches it writes no programs, because what it reads could put something into them.
    pub(crate) async fn can_show(&self, lines: &[&str], programs: bool) -> Result<()> {
        for line in lines {
            let wrong = |wrong| match wrong {
                Wrong::Broken(why) => Err(refused(why)),
                // It may work in a moment, and then it shows.
                Wrong::Unclear(why) => {
                    tracing::debug!("It is not clear whether a page can show its data: {why}");
                    Ok(())
                }
            };
            if let Some(block) = LiveBlock::read(line) {
                if !programs && !block.is_query() {
                    return Err(refused("Here, a live block is a single query that begins with select or with"));
                }
                match self.data(None, None) {
                    Ok((data, viewing)) => data.tell(&viewing, block, true).await.map(drop).or_else(wrong)?,
                    Err(why) => wrong(why)?,
                }
                continue;
            }
            let asks: Vec<&str> = live_values(line).into_iter().map(|(_, asks)| asks).collect();
            if asks.is_empty() {
                continue;
            }
            match self.data(None, None) {
                Ok((data, viewing)) => {
                    for (asks, value) in asks.iter().zip(data.values(&viewing, asks.clone()).await) {
                        value.map(drop).or_else(|why| {
                            wrong(match why {
                                Wrong::Broken(why) => Wrong::Broken(format!("`= {asks}`: {why}")),
                                unclear => unclear,
                            })
                        })?;
                    }
                }
                Err(why) => wrong(why)?,
            }
        }
        Ok(())
    }

    /// Everything on the pages here that comes from the databases, for whoever wants to change these.
    pub async fn on_pages(&self) -> Result<Vec<OnPage>> {
        self.shown_on(None).await
    }

    /// Whether the readers of `to` would see the same data on this page. They have a database of their own.
    pub(crate) async fn shows_as_well(&self, to: &Self, page: Uuid) -> Result<bool> {
        let lines = self.shown_on(Some(page)).await?;
        let lines: Vec<&str> = lines.iter().map(|shown| shown.line.as_str()).collect();
        match to.can_show(&lines, true).await {
            Ok(()) => Ok(true),
            Err(WikiError::Refused(why)) => {
                tracing::debug!("A page shows something that others would not see: {why}");
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    async fn shown_on(&self, page: Option<Uuid>) -> Result<Vec<OnPage>> {
        let lines: Vec<(String, String)> = sqlx::query_as(
            "select p.name, l.text from lines l join pages p on p.id = l.page
             where l.gone_in is null and p.gone_at is null and ($1::uuid is null or p.id = $1)
                 and (l.text ~ '^ *(`{3,}|~{3,})' or l.text ~ '` *=')
             order by p.name, l.place",
        )
        .bind(page)
        .fetch_all(&self.pool)
        .await?;
        let lines = lines.into_iter().filter(|(_, line)| has_data(line));
        Ok(lines.map(|(page, line)| OnPage { page, line }).collect())
    }
}

fn wrong_for_apps(wrong: Wrong) -> ApiError {
    match wrong {
        Wrong::Broken(words) => ApiError::bad_request(words),
        Wrong::Unclear(words) => ApiError::internal(words),
    }
}

/// Whether a line shows something from the databases.
pub(crate) fn has_data(line: &str) -> bool {
    if is_code(line) { LiveBlock::read(line).is_some() } else { !live_values(line).is_empty() }
}

impl From<Wrong> for WikiError {
    fn from(wrong: Wrong) -> Self {
        refused(wrong.words())
    }
}
