//! What pages of the wiki show from the databases: the rows of a query, a single value between words, or a program like in
//! an answer of the AI.
//!
//! A page shows no more than everybody who reads it may see anyway, because what it shows comes from the database of the
//! same people. Whatever is private or belongs to a group also reads what everyone at home sees.

use hub_home::{
    Home,
    sql::{self, Table, Trouble},
};
use hub_protocol::{
    Audience,
    screens::{ChartKind, Item, Label, Look, Part, Series, Size, TableColumn, TableRow, Touch},
    wiki_data::{LiveBlock, Shows, query_of_value},
};
use hub_tables::cells;
use jiff::tz::TimeZone;
use serde_json::Map;
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

use crate::{
    Asking, OnThePage, Reach, ScreenError, Screens, Task, Viewer, bring_libraries, outline, programs,
    run::{self, open, run, still_works},
};

/// More would not be read on a page.
const MOST_ROWS: usize = 200;

/// The same between words.
const MOST_VALUES: usize = 20;

/// Who a page is for, and who looks at it now.
#[derive(Debug, Clone)]
pub struct PageFor {
    pub audience: Audience,
    /// The account or the circle whose database it is. Nobody for the home.
    pub owner: Option<Uuid>,
    /// Nobody if the hub itself looks.
    pub person: Option<Uuid>,
    pub time_zone: Option<String>,
}

/// The page that somebody is on, and what they do there.
pub struct OnWiki<'a> {
    pub asking: Asking,
    pub page: Uuid,
    pub name: &'a str,
}

/// Where the rows for a page come from.
struct Opened {
    audience: Audience,
    home: Home,
    viewer: Viewer,
}

impl Screens {
    async fn open_for(&self, page: &PageFor) -> Result<Opened, ScreenError> {
        let home = match page.owner {
            Some(owner) => self.private.open(owner).await?.home,
            None => self.family.clone(),
        };
        let zone = match &page.time_zone {
            Some(zone) => Some(zone.clone()),
            None => self.family.time_zone().await?,
        };
        let zone = zone.and_then(|zone| TimeZone::get(&zone).ok()).unwrap_or(TimeZone::UTC);
        let person = match page.person {
            Some(id) => self.family.person(id).await?.map(|person| (person.id, person.name)),
            None => None,
        };
        let (id, name) = person.unwrap_or_default();
        Ok(Opened { audience: page.audience, home, viewer: Viewer { id, name, zone } })
    }

    /// The database that a page shows something from, and the time zone of whoever looks.
    pub async fn database_of(&self, page: &PageFor) -> Result<(Home, String), ScreenError> {
        let Opened { home, viewer, .. } = self.open_for(page).await?;
        Ok((home, viewer.zone.iana_name().unwrap_or("UTC").into()))
    }

    /// What a block shows now, after doing something if there is something to do. What its programs keep is for whoever asks
    /// and this page.
    pub async fn look_on_page(
        &self,
        page: &PageFor,
        OnWiki { asking, page: id, name }: OnWiki<'_>,
        block: LiveBlock<'_>,
        mut touch: Touch,
    ) -> Result<Look, ScreenError> {
        if let Some(keep) = touch.keep.take() {
            return self.keep(asking, id, keep).await.map(|()| Look::default());
        }
        let Opened { audience, home, viewer } = self.open_for(page).await?;
        let reach = self.reach_of(audience, &home);
        if block.is_query() {
            let table = rows(reach, block.code, &viewer.zone, MOST_ROWS).await?;
            return Ok(Look { parts: drawn(&table, block.shows)?, ..Look::default() });
        }
        let uses = self.personal.get().map(|personal| {
            let (version, name) = (format!("{id} {}", block.code), name.to_owned());
            personal.uses(Some(asking), OnThePage { version, name, audience, agreed: touch.agreed, is_preview: false })
        });
        let reach = Reach { uses: uses.as_deref(), ..reach };
        let task = touch.act.map_or(Task::Look, Task::Act);
        let mut ran = run(reach, block.code, &viewer, touch.state, task).await?;
        let mut look = ran.looks.pop().ok_or(ScreenError::NotFound)?;
        self.hand_back(asking, id, &mut look).await;
        bring_libraries(&self.libraries, &mut look).await;
        Ok(look)
    }

    /// The same in words, for whoever cannot see it. A block that is `new` is tried as well, without anything coming of it,
    /// and whatever would not look right is wrong.
    pub async fn tell_on_page(&self, page: &PageFor, block: LiveBlock<'_>, new: bool) -> Result<String, ScreenError> {
        let Opened { audience, home, viewer } = self.open_for(page).await?;
        let reach = self.reach_of(audience, &home);
        if block.is_query() {
            let table = rows(reach, block.code, &viewer.zone, MOST_ROWS).await?;
            // Whatever cannot be drawn is not what somebody wanted.
            drawn(&table, block.shows)?;
            return Ok(cells::as_markdown(&table));
        }
        // Nobody can press anything here, but the hub has to know what there would be to press.
        let page = OnThePage { version: String::new(), name: String::new(), audience, agreed: None, is_preview: true };
        let uses = self.personal.get().map(|personal| personal.uses(None, page));
        let reach = Reach { uses: uses.as_deref(), ..reach };
        let task = if new { Task::Try(vec![]) } else { Task::Look };
        let ran = match run(reach, block.code, &viewer, Map::new(), task).await {
            // It looks up something for whoever opens the page, and that is not the hub.
            Err(ScreenError::Refused(_)) if new => return Ok(String::new()),
            ran => ran?,
        };
        if new && !ran.doubts.is_empty() {
            return Err(ScreenError::Broken(ran.doubts.join("\n")));
        }
        if new {
            // While somebody reads the page, nothing is downloaded any more.
            for program in ran.looks.first().map(programs).unwrap_or_default() {
                self.libraries.get(&program.page).await?;
            }
        }
        Ok(ran.looks.first().map(outline).unwrap_or_default())
    }

    /// The values that a page shows between its words, each as somebody reads it or with what is wrong with it.
    pub async fn values_on_page(&self, page: &PageFor, asks: &[&str]) -> Vec<Result<String, ScreenError>> {
        let opened = match self.open_for(page).await {
            Ok(opened) => opened,
            Err(error) => {
                let problem = error.to_string();
                return asks.iter().map(|_| Err(ScreenError::Slow(problem.clone()))).collect();
            }
        };
        let reach = self.reach_of(opened.audience, &opened.home);
        let zone = &opened.viewer.zone;
        let value = async |asks: &&str| {
            let table = rows(reach, &query_of_value(asks), zone, MOST_VALUES).await?;
            Ok(cells::in_words(&table))
        };
        futures::future::join_all(asks.iter().map(value)).await
    }
}

/// The rows of a query. It reads the database of the page, and if there is no such table, that of the home.
async fn rows(reach: Reach<'_>, statement: &str, zone: &TimeZone, most: usize) -> Result<Table, ScreenError> {
    let statement = checked(statement)?;
    let zone = zone.iana_name().unwrap_or("UTC");
    let read = async |home: &Home| -> Result<Table, Trouble> {
        let mut connection = open(home, zone).await?;
        let mut tx = connection.begin_with("begin read only").await?;
        sql::table(&mut tx, statement, most).await
    };
    let table = match (read(reach.own).await, reach.family) {
        (Err(trouble), Some(family)) if is_missing_table(&trouble) => match read(family).await {
            // It says more about the page than what is missing in the database of the home.
            Err(other) if is_missing_table(&other) => Err(trouble),
            read => read,
        },
        (read, _) => read,
    };
    table.map_err(blamed)
}

/// Whether what a page shows still works for whoever uses this connection, see [`crate::Watch`].
pub(crate) async fn still_shows(
    connection: &mut PgConnection,
    reach: Reach<'_>,
    block: &Asked,
    viewer: &Viewer,
) -> Result<(), ScreenError> {
    let statement = match block {
        Asked::Program(code) => return still_works(connection, reach, code, viewer).await,
        Asked::Query(statement) => checked(statement)?,
    };
    let mut attempt = connection.begin().await?;
    let read = sql::table(&mut attempt, statement, 1).await;
    attempt.rollback().await?;
    match read {
        // It never was here.
        Err(trouble) if is_missing_table(&trouble) && reach.family.is_some() => {
            rows(reach, statement, &viewer.zone, 1).await.map(drop)
        }
        read => read.map(drop).map_err(blamed),
    }
}

/// What a page asks the databases for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Query(String),
    Program(String),
}

impl From<LiveBlock<'_>> for Asked {
    fn from(block: LiveBlock<'_>) -> Self {
        let code = block.code.to_owned();
        if block.is_query() { Self::Query(code) } else { Self::Program(code) }
    }
}

impl Asked {
    /// For a value between words.
    pub fn value(asks: &str) -> Self {
        Self::Query(query_of_value(asks))
    }
}

fn checked(statement: &str) -> Result<&str, ScreenError> {
    let statement = statement.trim().trim_end_matches(';').trim_end();
    if !sql::starts_with(statement, &["select", "with", "values", "table"]) {
        return Err(ScreenError::Broken("A page only shows what is there. Begin the query with select or with".into()));
    }
    Ok(statement)
}

fn is_missing_table(trouble: &Trouble) -> bool {
    const UNDEFINED_TABLE: &str = "42P01";
    matches!(trouble, Trouble::Database(sqlx::Error::Database(error)) if error.code().as_deref() == Some(UNDEFINED_TABLE))
}

/// Whether the query is to blame, or the database was only busy.
fn blamed(trouble: Trouble) -> ScreenError {
    match trouble {
        Trouble::Home(error) => ScreenError::Home(error),
        trouble if trouble.can_go_again() => ScreenError::Slow(trouble.to_string()),
        Trouble::Database(error @ sqlx::Error::Database(_)) => run::trouble(sql::readable(&error)),
        Trouble::Database(error) => ScreenError::Database(error),
        trouble @ (Trouble::Other(_) | Trouble::Overtaken) => run::trouble(trouble.to_string()),
    }
}

/// The rows the way the page wants them.
fn drawn(table: &Table, shows: Shows) -> Result<Vec<Part>, ScreenError> {
    let columns = cells::shown(table);
    if table.rows.is_empty() {
        return Ok(vec![Part::Empty { title: "No entries yet".into(), icon: None, text: None, button: None }]);
    }
    let mut parts = vec![match shows {
        Shows::Table => Part::Table {
            columns: columns
                .iter()
                .map(|column| TableColumn { title: column.title(), number: column.is_number() })
                .collect(),
            rows: table
                .rows
                .iter()
                .map(|row| TableRow {
                    cells: columns.iter().map(|column| Label(column.cell(row))).collect(),
                    press: None,
                })
                .collect(),
        },
        Shows::List => Part::List {
            title: None,
            items: table.rows.iter().map(|row| item(columns.iter().map(|column| column.cell(row)).collect())).collect(),
        },
        Shows::Line => chart(table, ChartKind::Line)?,
        Shows::Bar => chart(table, ChartKind::Bar)?,
        Shows::Donut => chart(table, ChartKind::Donut)?,
    }];
    if table.more > 0 {
        let text = format!("{} more not shown", cells::grouped(&table.more.to_string()));
        parts.push(Part::Text { text, size: Size::Small, color: None });
    }
    Ok(parts)
}

/// The first column is what it is about, the last one stands at the end, and the others are below.
fn item(mut cells: Vec<String>) -> Item {
    let end = if cells.len() > 1 { cells.pop() } else { None };
    let mut cells = cells.into_iter();
    let title = cells.next().unwrap_or_default();
    let text = cells.filter(|cell| !cell.is_empty()).collect::<Vec<_>>().join(", ");
    Item { title, text: Some(text).filter(|text| !text.is_empty()), end, ..Item::default() }
}

fn chart(table: &Table, kind: ChartKind) -> Result<Part, ScreenError> {
    let columns = cells::shown(table);
    let label = columns.first().ok_or_else(|| ScreenError::Broken("There is no column".into()))?;
    let numbers: Vec<_> = columns.iter().skip(1).filter(|column| column.is_number()).collect();
    if numbers.is_empty() {
        let words = "A chart needs a first column with what is compared, and at least one other column with numbers";
        return Err(ScreenError::Broken(words.into()));
    }
    let series = numbers.iter().map(|column| Series {
        name: column.title(),
        values: table.rows.iter().map(|row| column.number(row)).collect(),
        color: None,
    });
    Ok(Part::Chart {
        kind,
        labels: table.rows.iter().map(|row| Label(label.cell(row))).collect(),
        series: series.collect(),
        unit: None,
    })
}
