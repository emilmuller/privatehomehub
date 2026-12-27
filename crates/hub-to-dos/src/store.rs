//! The tasks in one database, and where they came from.

use hub_home::{Home, HomeConnection, Tables, keep_all};
use hub_protocol::{
    notices::{Thing, ThingKind},
    to_dos::{ListKind, NewList, NewTask, Task},
};
use jiff::civil::Date;
use jiff_sqlx::{Date as SqlDate, ToSqlx};
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use uuid::Uuid;

use crate::{Found, Result, State, ToDoError};

static TABLES: Tables = Tables::new(
    || sqlx::migrate!(),
    "_to_do_source_migrations",
    &[
        ("to_do_sources", "id", "uuid"),
        ("to_do_sources", "kind", "text"),
        ("to_do_sources", "source", "text"),
        ("to_do_sources", "title", "text"),
        ("to_do_sources", "name", "text"),
        ("to_do_sources", "due", "date"),
        ("to_do_sources", "is_wrong", "boolean"),
        ("to_do_sources", "found_at", "timestamp with time zone"),
    ],
);

/// How many mistakes a model gets to read. People change, so the old ones do not matter.
const MISTAKES: i64 = 12;

/// Where the hub puts what it finds.
const FIRST_LIST: &str = "select l.id from to_do_lists l join entities e using (id) where l.kind = 'tasks'
                          order by e.created_at, l.id limit 1";

/// The tables with the tasks belong to the page To-do, so they may not be there. Whoever asks gets to know that.
#[derive(Clone)]
pub struct Store(Home);

/// Where a task came from, with what the hub had called it.
pub struct Source {
    pub id: Uuid,
    /// `None` if somebody added the task because of it.
    pub name: Option<String>,
    pub due: Option<Date>,
    is_wrong: bool,
}

type SourceRow = (Uuid, Option<String>, Option<SqlDate>, bool);

impl From<SourceRow> for Source {
    fn from((id, name, due, is_wrong): SourceRow) -> Self {
        Self { id, name, due: due.map(SqlDate::to_jiff), is_wrong }
    }
}

impl Source {
    /// How it is once its task is not on any list.
    pub fn gone(&self) -> State {
        if self.is_wrong { State::Wrong } else { State::Removed }
    }
}

/// What is written down about where a task came from.
pub struct Origin<'a> {
    pub thing: &'a Thing,
    pub title: &'a str,
    /// What the hub calls the task, if it found it by itself.
    pub found: Option<&'a str>,
    pub due: Option<Date>,
}

pub struct List {
    pub id: Uuid,
    pub name: String,
    pub kind: ListKind,
    pub is_for_packing: bool,
    /// The page that shows it.
    pub page: Option<Uuid>,
    /// The names of what is or was on it, in lower case and the newest first, because people do and buy the same again.
    pub names: Vec<String>,
    /// Those that are not done yet.
    pub open: Vec<String>,
}

/// A task with its list, and with everyone who has to do it.
pub struct Row {
    pub id: Uuid,
    pub task: Task,
    pub list: String,
    pub who: Vec<Uuid>,
}

/// The word for it in the database, which is the one that apps use too.
fn word(kind: ThingKind) -> String {
    word_of(&kind)
}

fn word_of(value: &impl serde::Serialize) -> String {
    serde_json::to_value(value).ok().and_then(|word| word.as_str().map(str::to_owned)).unwrap_or_default()
}

impl Store {
    /// Gets the database ready. Cheap after the first time, so it is done for every request: going back to an old
    /// restore point can take the tables away while the hub runs.
    pub async fn open(home: Home) -> Result<Self> {
        TABLES.furnish(&home).await?;
        Ok(Self(home))
    }

    async fn connection(&self) -> Result<HomeConnection> {
        Ok(self.0.connection().await?)
    }

    // The tasks

    pub async fn tasks(&self, ids: &[Uuid]) -> Result<Vec<(Uuid, Task)>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let rows: Vec<(Uuid, String, Option<SqlDate>, bool)> =
            sqlx::query_as("select id, name, due, done_at is not null from to_dos where id = any($1)")
                .bind(ids)
                .fetch_all(&mut *self.connection().await?)
                .await?;
        let task = |(id, name, due, is_done): (_, _, Option<SqlDate>, _)| {
            (id, Task { name, due: due.map(SqlDate::to_jiff), is_done })
        };
        Ok(rows.into_iter().map(task).collect())
    }

    /// The same with their lists, those to do soon first. Without ids, everything that is still to do, and what was done
    /// lately.
    pub async fn rows(&self, ids: Option<&[Uuid]>) -> Result<Vec<Row>> {
        if ids.is_some_and(<[Uuid]>::is_empty) {
            return Ok(vec![]);
        }
        type Columns = (Uuid, String, Option<SqlDate>, bool, String, Option<Uuid>, Option<Vec<Uuid>>);
        let rows: Vec<Columns> = sqlx::query_as(
            "select i.id, i.name, i.due, i.done_at is not null, e.name, i.who, i.people
             from to_dos i join entities e on e.id = i.list
             where i.id = any($1) or $1 is null and (i.done_at is null or i.done_at > now() - interval '60 days')
             order by i.done_at nulls first, i.due nulls last, i.created_at, i.id limit 3000",
        )
        .bind(ids)
        .fetch_all(&mut *self.connection().await?)
        .await?;
        let row = |(id, name, due, is_done, list, who, people): Columns| Row {
            id,
            task: Task { name, due: due.map(SqlDate::to_jiff), is_done },
            list,
            who: people.unwrap_or_else(|| who.into_iter().collect()),
        };
        Ok(rows.into_iter().map(row).collect())
    }

    pub async fn has_list(&self, list: Uuid) -> Result<bool> {
        let is_there = "select exists (select from to_do_lists where id = $1)";
        Ok(sqlx::query_scalar(is_there).bind(list).fetch_one(&mut *self.connection().await?).await?)
    }

    /// What somebody can add to. Nobody goes on packing for a trip of long ago.
    pub async fn lists(&self) -> Result<Vec<List>> {
        // The page is the one that works with these lists, whatever somebody calls it.
        let page: Option<Uuid> = sqlx::query_scalar(
            "select screen from (
                 select distinct on (screen) screen, code, removed from screens where screen is not null order by screen, id desc
             ) newest where not removed and code like '%to_do_lists%' order by screen limit 1",
        )
        .fetch_optional(&mut *self.connection().await?)
        .await?;
        let rows: Vec<(Uuid, String, String, Vec<String>, Vec<String>)> = sqlx::query_as(
            "select l.id, e.name, l.kind, array(
                 select lower(i.name) from to_dos i where i.list = l.id group by 1 order by max(i.created_at) desc limit 500
             ), array(
                 select lower(i.name) from to_dos i where i.list = l.id and i.done_at is null
                 group by 1 order by max(i.created_at) desc limit 500
             )
             from to_do_lists l join entities e using (id)
             where l.kind in ('tasks', 'shopping') or l.kind = 'packing' and e.created_at > now() - interval '1 year'
             order by l.kind = 'packing', l.kind = 'shopping', e.created_at, l.id",
        )
        .fetch_all(&mut *self.connection().await?)
        .await?;
        let list = |(id, name, kind, names, open): (_, _, String, _, _)| List {
            id,
            name,
            kind: if kind == "shopping" { ListKind::Shopping } else { ListKind::Tasks },
            is_for_packing: kind == "packing",
            page,
            names,
            open,
        };
        Ok(rows.into_iter().map(list).collect())
    }

    /// The day they leave and the day they come back.
    pub async fn trip(&self, event: Uuid) -> Result<Option<(Date, Date)>> {
        let days: Option<(SqlDate, SqlDate)> =
            sqlx::query_as("select starts::date, ends::date from events where id = $1")
                .bind(event)
                .fetch_optional(&mut *self.connection().await?)
                .await?;
        Ok(days.map(|(starts, ends)| (starts.to_jiff(), ends.to_jiff())))
    }

    /// Makes a list with everything on it, or nothing at all.
    pub async fn make(&self, new: &NewList) -> Result<Uuid> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let has_one = "select exists (select from to_do_lists where event = $1)";
        if sqlx::query_scalar(has_one).bind(new.event).fetch_one(&mut *tx).await? {
            return Err(ToDoError::Invalid("This trip has a packing list already, so add to that one"));
        }
        let id = sqlx::query_scalar(
            "with made as (insert into entities (kind, name) values ('list', $1) returning id)
             insert into to_do_lists (id, kind, event, starts, ends) select id, $2, $3, $4, $5 from made returning id",
        )
        .bind(new.name.trim())
        .bind(word_of(&new.kind))
        .bind(new.event)
        .bind(new.starts.map(|day| day.to_sqlx()))
        .bind(new.ends.map(|day| day.to_sqlx()))
        .fetch_one(&mut *tx)
        .await?;
        for task in &new.tasks {
            put(&mut tx, Uuid::now_v7(), id, task).await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    /// Puts it on this list, or on the first one, and makes one if there is none. What was bought before is needed again.
    /// `origin` is only for what everyone who sees this database may know.
    pub async fn add(&self, id: Uuid, new: &NewTask, origin: Option<&Origin<'_>>) -> Result<Uuid> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let list = match new.list {
            Some(list) => Some(list),
            None => sqlx::query_scalar(AssertSqlSafe(FIRST_LIST)).fetch_optional(&mut *tx).await?,
        };
        let list: Uuid = match list {
            Some(list) => list,
            None => {
                sqlx::query_scalar(
                    "with made as (insert into entities (kind, name) values ('list', 'Tasks') returning id)
                     insert into to_do_lists (id, kind) select id, 'tasks' from made returning id",
                )
                .fetch_one(&mut *tx)
                .await?
            }
        };
        put(&mut tx, id, list, new).await?;
        if let Some(origin) = origin {
            note(&mut tx, id, origin).await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    pub async fn change(&self, id: Uuid, task: &Task) -> Result<()> {
        sqlx::query("update to_dos set name = $2, due = $3 where id = $1")
            .bind(id)
            .bind(&task.name)
            .bind(task.due.map(|due| due.to_sqlx()))
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    /// `by` is who did it, on a list of several people. One that repeats goes on by itself, because the page sees to it.
    pub async fn tick(&self, id: Uuid, is_done: bool, by: Option<Uuid>) -> Result<()> {
        sqlx::query(
            "update to_dos set done_at = case when $2 then now() end,
                 done_by = case when $2 then coalesce(who, (select id from people where id = $3)) end
             where id = $1",
        )
        .bind(id)
        .bind(is_done)
        .bind(by)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    /// Returns whether there was one.
    pub async fn remove(&self, ids: &[Uuid]) -> Result<bool> {
        let delete = sqlx::query("delete from to_dos where id = any($1)").bind(ids);
        Ok(delete.execute(&mut *self.connection().await?).await?.rows_affected() > 0)
    }

    // Where they came from

    pub async fn note(&self, id: Uuid, origin: &Origin<'_>) -> Result<()> {
        note(&mut *self.connection().await?, id, origin).await
    }

    /// Every task that came from this, from what exactly, and whether the hub found it by itself. An event that repeats is
    /// about one of its days, or about all of them.
    pub async fn from(&self, thing: &Thing) -> Result<Vec<(Uuid, Thing, bool)>> {
        let (whole, _) = thing.id_and_part();
        let known = self.from_any(thing.kind, Some(&whole)).await?;
        Ok(known.into_iter().filter(|(_, source, _)| source.is_same(thing)).collect())
    }

    /// The same for everything of this kind, or for all parts of one. Of many, these are the latest.
    pub async fn from_any(&self, kind: ThingKind, whole: Option<&str>) -> Result<Vec<(Uuid, Thing, bool)>> {
        let known: Vec<(Uuid, String, bool)> = sqlx::query_as(
            "select id, source, name is not null from to_do_sources
             where kind = $1 and ($2::text is null or source = $2 or starts_with(source, $2 || '@'))
             order by found_at desc limit 500",
        )
        .bind(word(kind))
        .bind(whole)
        .fetch_all(&mut *self.connection().await?)
        .await?;
        Ok(known.into_iter().map(|(id, source, is_found)| (id, Thing::new(kind, source), is_found)).collect())
    }

    pub async fn source(&self, id: Uuid) -> Result<Option<Source>> {
        let row: Option<SourceRow> = sqlx::query_as("select id, name, due, is_wrong from to_do_sources where id = $1")
            .bind(id)
            .fetch_optional(&mut *self.connection().await?)
            .await?;
        Ok(row.map(Source::from))
    }

    /// What the hub had found, as it was then.
    pub async fn found(&self, id: Uuid) -> Result<Option<Found>> {
        type Columns = (String, String, String, String, Option<SqlDate>);
        let row: Option<Columns> = sqlx::query_as(
            "select kind, source, title, name, due from to_do_sources where id = $1 and name is not null",
        )
        .bind(id)
        .fetch_optional(&mut *self.connection().await?)
        .await?;
        Ok(row.map(|(kind, source, title, name, due)| {
            let kind = serde_json::from_value(kind.into()).unwrap_or(ThingKind::Other);
            Found { id, source: Thing::new(kind, source), title, name, due: due.map(SqlDate::to_jiff) }
        }))
    }

    /// Of everything that the hub found itself.
    pub async fn sources(&self, kind: ThingKind) -> Result<Vec<Source>> {
        let rows: Vec<SourceRow> =
            sqlx::query_as("select id, name, due, is_wrong from to_do_sources where kind = $1 and name is not null")
                .bind(word(kind))
                .fetch_all(&mut *self.connection().await?)
                .await?;
        Ok(rows.into_iter().map(Source::from).collect())
    }

    pub async fn found_again(&self, id: Uuid, origin: &Origin<'_>) -> Result<()> {
        sqlx::query("update to_do_sources set title = $2, name = $3, due = $4 where id = $1")
            .bind(id)
            .bind(origin.title)
            .bind(origin.found)
            .bind(origin.due.map(|due| due.to_sqlx()))
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    pub async fn judge(&self, id: Uuid, is_wrong: bool) -> Result<()> {
        sqlx::query("update to_do_sources set is_wrong = $2 where id = $1")
            .bind(id)
            .bind(is_wrong)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    pub async fn forget(&self, ids: &[Uuid]) -> Result<()> {
        sqlx::query("delete from to_do_sources where id = any($1)")
            .bind(ids)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    /// Takes away what is still to do, unless somebody has made more of it, such as something that repeats. With `only_same`
    /// it also stays if they have given it another name or day.
    pub async fn withdraw(&self, ids: &[Uuid], only_same: bool) -> Result<()> {
        sqlx::query(
            "with gone as (
                 delete from to_dos i using to_do_sources s
                 where s.id = i.id and i.id = any($1)
                     and i.done_at is null and i.repeat is null and i.who is null and i.people is null
                     and (not $2 or i.name = s.name and i.due is not distinct from s.due)
                 returning i.id
             )
             delete from to_do_sources where id in (select id from gone)",
        )
        .bind(ids)
        .bind(only_same)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    /// Nobody can open this any more. What came from it stays on its list.
    pub async fn lose(&self, thing: &Thing) -> Result<()> {
        let ids: Vec<Uuid> = self.from(thing).await?.into_iter().map(|(id, ..)| id).collect();
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        // Whoever brings it back wants to get there from the tasks again.
        keep_all(&mut tx).await?;
        sqlx::query("delete from to_do_sources where id = any($1)").bind(ids).execute(&mut *tx).await?;
        Ok(tx.commit().await?)
    }

    pub async fn mistakes(&self) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "select s.name from to_do_sources s
             where s.is_wrong and s.name is not null and not exists (select from to_dos where id = s.id)
             order by s.found_at desc limit $1",
        )
        .bind(MISTAKES)
        .fetch_all(&mut *self.connection().await?)
        .await?)
    }
}

/// Puts it on the list. What was bought before is needed again.
async fn put(connection: &mut PgConnection, id: Uuid, list: Uuid, new: &NewTask) -> Result<()> {
    let known: Option<bool> = sqlx::query_scalar(
        "select bool_or(i.done_at is null) from to_dos i join to_do_lists l on l.id = i.list
         where l.id = $1 and l.kind = 'shopping' and lower(i.name) = lower($2)",
    )
    .bind(list)
    .bind(&new.name)
    .fetch_one(&mut *connection)
    .await?;
    match known {
        Some(true) => return Err(ToDoError::Invalid("This is already on the list")),
        Some(false) => {
            let bought = "delete from to_dos where list = $1 and lower(name) = lower($2)";
            sqlx::query(bought).bind(list).bind(&new.name).execute(&mut *connection).await?;
        }
        None => {}
    }
    // Whoever plans something for a day of a trip that is known already means that day, such as cleaning the cabin.
    let knows_trips: bool =
        sqlx::query_scalar("select to_regclass('absences') is not null").fetch_one(&mut *connection).await?;
    let is_on_a_trip = match new.due.filter(|_| knows_trips && new.repeat.is_none()) {
        Some(due) => {
            sqlx::query_scalar(
                "select exists (select from absences where counts and starts_on <= $1 and back_on > $1)",
            )
            .bind(due.to_sqlx())
            .fetch_one(&mut *connection)
            .await?
        }
        None => false,
    };
    // Something that repeats gets its first day from the page, which also knows whose turn it is.
    sqlx::query(
        "insert into to_dos (id, list, name, due, notes, who, time, repeat, people, turns, by_hand)
         select $1, $2, $3, $4, $5,
             case when cardinality(chosen.people) < 2 or $8::jsonb is not null and $10::text <> 'together'
                 then coalesce((select id from people where id = $6 and at_home), chosen.people[1]) end,
             $7, $8, case when cardinality(chosen.people) > 1 then chosen.people end, $10, $11
         from (select array(
             select id from people join unnest($9::uuid[]) with ordinality as wanted (id, place) using (id)
             where at_home order by place
         ) as people) chosen
         on conflict (id) do nothing",
    )
    .bind(id)
    .bind(list)
    .bind(&new.name)
    .bind(new.due.map(|due| due.to_sqlx()))
    .bind(&new.notes)
    .bind(new.who)
    .bind(new.time.map(|time| time.to_sqlx()))
    .bind(new.repeat.as_ref().map(sqlx::types::Json))
    .bind(&new.people)
    .bind(word_of(&new.turns.unwrap_or_default()))
    .bind(is_on_a_trip)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

async fn note(connection: &mut PgConnection, id: Uuid, origin: &Origin<'_>) -> Result<()> {
    sqlx::query(
        "insert into to_do_sources (id, kind, source, title, name, due) values ($1, $2, $3, $4, $5, $6)
         on conflict (id) do nothing",
    )
    .bind(id)
    .bind(word(origin.thing.kind))
    .bind(&origin.thing.id)
    .bind(origin.title)
    .bind(origin.found)
    .bind(origin.due.map(|due| due.to_sqlx()))
    .execute(connection)
    .await?;
    Ok(())
}
