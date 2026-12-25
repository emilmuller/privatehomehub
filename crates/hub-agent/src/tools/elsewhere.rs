//! Which other homes see what is in the databases here.
//!
//! A calendar that is shared with another home, or a page that reads a table, shows whatever gets into it. So before the
//! AI changes rows, the hub does it once to see which ones these are, and takes it back.

use std::collections::{BTreeSet, HashMap};

use hub_home::{Home, reads::tables_in, sql::Trouble, undo::Recorded};
use hub_protocol::Audience;
use hub_protocol::{calendar::CalendarContent, homes::CALENDARS};
use hub_screens::SeenPage;
use serde_json::Value;
use sqlx::{AssertSqlSafe, PgConnection, types::Json};
use uuid::Uuid;

use super::{Failure, Work};
use crate::account::WorksFor;

/// What other homes see in one of the databases.
#[derive(Default)]
pub struct Elsewhere {
    /// The calendars that homes see, with the names of these homes.
    calendars: HashMap<Uuid, BTreeSet<String>>,
    /// The calendars that belong to another home, with its name.
    theirs: HashMap<Uuid, String>,
    pages: Vec<SeenPage>,
}

/// The homes that something reaches, by their names.
#[derive(Debug, Default, PartialEq)]
pub struct Reached {
    /// Those it belongs to.
    pub owners: BTreeSet<String>,
    /// Those that see what belongs to this home.
    pub seen_by: BTreeSet<String>,
}

impl Elsewhere {
    pub async fn of(work: &Work, place: Audience, home: &Home) -> Result<Self, Failure> {
        let hub = &work.account.hub;
        let homes = hub.homes.connected();
        if homes.is_empty() {
            return Ok(Self::default());
        }
        let mut all = Self::default();
        let query = "select id, content from calendars";
        let contents: Vec<(Uuid, Json<Value>)> =
            sqlx::query_as(query).fetch_all(&mut *home.connection().await?).await?;
        let contents: HashMap<Uuid, CalendarContent> = contents
            .into_iter()
            .filter_map(|(id, Json(content))| Some((id, serde_json::from_value(content).ok()?)))
            .collect();
        for (id, content) in &contents {
            if let CalendarContent::Shared { home, .. } = content
                && let Some(home) = homes.iter().find(|one| one.id == *home)
            {
                all.theirs.insert(*id, home.name.clone());
            }
        }
        for shared in hub.homes.all_shared(CALENDARS).await? {
            let mut open: Vec<Uuid> = shared.item.parse().into_iter().collect();
            while let Some(id) = open.pop() {
                if !all.calendars.entry(id).or_default().insert(shared.home.name.clone()) {
                    continue;
                }
                match contents.get(&id) {
                    Some(CalendarContent::Combined { calendars }) => open.extend(calendars),
                    Some(CalendarContent::Live { view }) => all.pages.push(SeenPage {
                        home: shared.home.name.clone(),
                        by: shared.given.by.account,
                        audience: place,
                        shows: tables_in(home, view).await?.into_iter().collect(),
                        code: view.clone(),
                    }),
                    _ => {}
                }
            }
        }
        let user = match work.account.works_for {
            WorksFor::Person { user, .. } => Some(user),
            WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => None,
        };
        // A page of one person or of a group shows what is in the home as well, but no other page shows what is theirs.
        let is_here = |page: &SeenPage| match place {
            Audience::Home => true,
            Audience::Private => page.audience == Audience::Private && Some(page.by) == user,
            Audience::Circle(_) => page.audience == place,
        };
        all.pages.extend(hub.screens.seen_elsewhere().await?.into_iter().filter(is_here));
        Ok(all)
    }

    pub fn is_empty(&self) -> bool {
        self.calendars.is_empty() && self.theirs.is_empty() && self.pages.is_empty()
    }

    /// Whether nothing here belongs to another home. Then it only matters who sees it.
    pub fn is_ours(&self) -> bool {
        self.theirs.is_empty()
    }

    /// All homes that something here can reach.
    pub fn everyone(&self) -> Reached {
        let of_pages = self.pages.iter().map(|page| &page.home);
        Reached {
            owners: self.theirs.values().cloned().collect(),
            seen_by: self.calendars.values().flatten().chain(of_pages).cloned().collect(),
        }
    }

    /// Whom it reaches when all of this has changed. Call it before the changes are taken back.
    pub async fn reached(
        &self,
        connection: &mut PgConnection,
        recorded: &Recorded,
        reshaped: &BTreeSet<String>,
    ) -> Result<Reached, Trouble> {
        let mut reached = Reached::default();
        let mut tables = reshaped.clone();
        let (mut things, mut kinds, mut in_calendars) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for change in &recorded.rows {
            tables.insert(change.table.clone());
            for row in [&change.was, &change.became].into_iter().flatten() {
                let row: Value = serde_json::from_str(row).unwrap_or_default();
                let id = |column: &str| row[column].as_str().and_then(|id| id.parse::<Uuid>().ok());
                match change.table.as_str() {
                    "calendars" => in_calendars.extend(id("id")),
                    "events" => in_calendars.extend(id("calendar_id")),
                    // Nearly everything has its name there, so what matters is what it is the name of.
                    "entities" => {
                        things.extend(id("id"));
                        kinds.extend(row["kind"].as_str().map(str::to_owned));
                    }
                    _ => {}
                }
            }
        }
        let things: Vec<Uuid> = things.into_iter().collect();
        let of_events =
            "select calendar_id from events where id = any($1) union select id from calendars where id = any($1)";
        in_calendars.extend(sqlx::query_scalar::<_, Uuid>(of_events).bind(&things).fetch_all(&mut *connection).await?);
        for calendar in &in_calendars {
            reached.seen_by.extend(self.calendars.get(calendar).into_iter().flatten().cloned());
            reached.owners.extend(self.theirs.get(calendar).cloned());
        }
        for page in &self.pages {
            if reached.seen_by.contains(&page.home) {
                continue;
            }
            let mut is_seen = false;
            for table in &page.shows {
                is_seen |= match table.as_str() {
                    "entities" => {
                        reshaped.contains(table) || kinds.iter().any(|kind| page.code.contains(kind.as_str()))
                    }
                    _ => tables.contains(table) || !things.is_empty() && holds(connection, table, &things).await?,
                };
            }
            if is_seen {
                reached.seen_by.insert(page.home.clone());
            }
        }
        Ok(reached)
    }
}

/// Whether one of these things has a row in this table too, such as a recipe that has its name among the entities.
async fn holds(connection: &mut PgConnection, table: &str, things: &[Uuid]) -> Result<bool, Trouble> {
    let find = "select quote_ident(c.relname) from pg_attribute a join pg_class c on c.oid = a.attrelid
        where c.relnamespace = 'public'::regnamespace and c.relname = $1 and a.attname = 'id'
          and a.atttypid = 'uuid'::regtype and not a.attisdropped";
    let Some(name) = sqlx::query_scalar::<_, String>(find).bind(table).fetch_optional(&mut *connection).await? else {
        return Ok(false);
    };
    let query = format!("select exists (select from public.{name} where id = any($1))");
    Ok(sqlx::query_scalar(AssertSqlSafe(query)).bind(things).fetch_one(connection).await?)
}
