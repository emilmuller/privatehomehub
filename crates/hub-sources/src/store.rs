use hub_protocol::{
    History,
    sources::{ChangeSource, NewSource, Service, Source, SourceState},
};
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde_json::Value;
use sqlx::{FromRow, PgPool, types::Json};
use uuid::Uuid;

use crate::{
    Result, SourcesError, Who,
    service::{News, Thing},
};

/// How often one is tried before somebody has to look at it.
const TRIES: i32 = 5;

pub(crate) struct Store(pub PgPool);

/// A connection to work on.
#[derive(Debug, Clone, FromRow)]
pub(crate) struct Job {
    pub id: Uuid,
    pub user_id: Uuid,
    pub person_id: Uuid,
    pub service: String,
    pub address: String,
    pub cursor: Value,
    pub next_look: SqlTimestamp,
    /// Everything is looked at again now and then.
    pub from_the_start: bool,
}

#[derive(Debug, FromRow)]
pub(crate) struct Waiting {
    pub theirs: String,
    pub says: Json<Thing>,
    pub albums: Vec<String>,
    pub said: Option<Json<History>>,
    pub item: Option<Uuid>,
}

impl Waiting {
    pub fn history(&self) -> History {
        History { albums: self.albums.clone(), ..self.says.history.clone() }
    }
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    service: String,
    address: String,
    account: String,
    stay_connected: bool,
    paused: bool,
    trouble: Option<String>,
    looked_at: Option<SqlTimestamp>,
    here: i64,
    waiting: i64,
    failed: i64,
}

fn service_name(service: Service) -> String {
    serde_json::to_value(service).ok().and_then(|name| name.as_str().map(str::to_owned)).unwrap_or_default()
}

pub(crate) fn service(name: &str) -> Result<Service> {
    // Only one that a newer version of the hub knew.
    serde_json::from_value(name.into()).map_err(|_| SourcesError::Refused(format!("This hub doesn't support {name}")))
}

impl Store {
    pub async fn list(&self, user: Uuid) -> Result<Vec<Source>> {
        let rows: Vec<Row> = sqlx::query_as(
            "select s.id, s.service, s.address, s.account, s.stay_connected, s.paused, s.trouble, s.looked_at,
                    t.here, t.waiting, t.failed
             from sources s cross join lateral (
                 select count(*) filter (where item is not null) as here,
                        count(*) filter (where state = 'waiting' and says is not null) as waiting,
                        count(*) filter (where state = 'failed') as failed
                 from things where source = s.id) t
             where s.user_id = $1 order by s.added_at",
        )
        .bind(user)
        .fetch_all(&self.0)
        .await?;
        rows.into_iter()
            .map(|row| {
                let is_done = row.looked_at.is_some() && row.waiting == 0;
                Ok(Source {
                    id: row.id,
                    service: service(&row.service)?,
                    address: row.address,
                    account: row.account,
                    stay_connected: row.stay_connected,
                    paused: row.paused,
                    state: match row.trouble {
                        Some(why) => SourceState::Trouble { why },
                        None if is_done => SourceState::Done,
                        None => SourceState::Working,
                    },
                    here: row.here as u64,
                    waiting: row.waiting as u64,
                    failed: row.failed as u64,
                    looked_at: row.looked_at.map(|at| at.to_jiff()),
                })
            })
            .collect()
    }

    pub async fn add(&self, id: Uuid, who: Who, new: &NewSource, address: &str, account: &str) -> Result<()> {
        sqlx::query(
            "insert into sources (id, user_id, person_id, service, address, account, stay_connected)
             values ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(who.user)
        .bind(who.person)
        .bind(service_name(new.service))
        .bind(address)
        .bind(account)
        .bind(new.stay_connected)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    pub async fn change(&self, id: Uuid, change: &ChangeSource) -> Result<()> {
        sqlx::query(
            "update sources set stay_connected = coalesce($2, stay_connected), paused = coalesce($3, paused),
                 trouble = null, next_look = now() where id = $1",
        )
        .bind(id)
        .bind(change.stay_connected)
        .bind(change.paused)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    pub async fn look_now(&self, id: Uuid) -> Result<()> {
        sqlx::query(
            "update things set state = 'waiting', tries = 0, trouble = null where source = $1 and state = 'failed'",
        )
        .bind(id)
        .execute(&self.0)
        .await?;
        // One that came over once has to be told that there may be more.
        sqlx::query(
            "update sources set next_look = now(), looked_at = null, trouble = null, paused = false where id = $1",
        )
        .bind(id)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    pub async fn remove(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from sources where id = $1").bind(id).execute(&self.0).await?;
        Ok(())
    }

    /// Connections with something to do. One that does not stay connected is looked at until that worked once.
    pub async fn due(&self) -> Result<Vec<Job>> {
        Ok(sqlx::query_as(
            "select id, user_id, person_id, service, address, cursor, next_look,
                    all_at is null or all_at < now() - interval '7 days' as from_the_start
             from sources s
             where not paused and next_look <= now()
               and (stay_connected or looked_at is null
                    or exists (select from things where source = s.id and state = 'waiting' and says is not null))",
        )
        .fetch_all(&self.0)
        .await?)
    }

    /// Whether to go on with it. Somebody may have paused or removed it.
    pub async fn is_wanted(&self, id: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar("select exists (select from sources where id = $1 and not paused)")
            .bind(id)
            .fetch_one(&self.0)
            .await?)
    }

    pub async fn take_down(&self, source: Uuid, news: News) -> Result<()> {
        match news {
            News::Things(things) => {
                let theirs: Vec<&str> = things.iter().map(|thing| thing.theirs.as_str()).collect();
                let says: Vec<Json<&Thing>> = things.iter().map(Json).collect();
                sqlx::query(
                    "insert into things (source, theirs, says) select $1, * from unnest($2::text[], $3::jsonb[])
                     on conflict (source, theirs) do update set says = excluded.says, tries = 0, trouble = null,
                         state = case when things.state = 'deleted' then 'deleted' else 'waiting' end
                     where things.says is distinct from excluded.says",
                )
                .bind(source)
                .bind(theirs)
                .bind(says)
                .execute(&self.0)
                .await?;
            }
            News::Album(name, theirs) => {
                sqlx::query(
                    "insert into things (source, theirs, albums) select $1, theirs, array[$3] from unnest($2::text[]) theirs
                     on conflict (source, theirs) do update set albums = things.albums || $3,
                         state = case when things.state = 'deleted' then 'deleted' else 'waiting' end
                     where not $3 = any(things.albums)",
                )
                .bind(source)
                .bind(theirs)
                .bind(name)
                .execute(&self.0)
                .await?;
            }
        }
        Ok(())
    }

    /// Everything new was heard.
    pub async fn looked(&self, source: Uuid, cursor: Value, from_the_start: bool) -> Result<()> {
        sqlx::query(
            "update sources set cursor = $2, looked_at = now(), trouble = null,
                 all_at = case when $3 then now() else all_at end where id = $1",
        )
        .bind(source)
        .bind(cursor)
        .bind(from_the_start)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    /// When to go on, and what is wrong until then.
    pub async fn rest(&self, job: &Job, minutes: i32, trouble: Option<&str>) -> Result<()> {
        // If somebody changed it in the meantime, it is due again right away.
        sqlx::query(
            "update sources set next_look = now() + make_interval(mins => $2), trouble = $3
             where id = $1 and next_look = $4",
        )
        .bind(job.id)
        .bind(minutes)
        .bind(trouble)
        .bind(job.next_look)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    /// The newest photos first, because those are what people look for.
    pub async fn waiting(&self, source: Uuid, most: i64) -> Result<Vec<Waiting>> {
        Ok(sqlx::query_as(
            "select theirs, says, albums, said, item from things
             where source = $1 and state = 'waiting' and says is not null
             order by tries, says->'history'->>'taken_at' desc, theirs limit $2",
        )
        .bind(source)
        .bind(most)
        .fetch_all(&self.0)
        .await?)
    }

    /// What came of one. `None` if somebody deleted it here. If more was heard of it in the meantime, it goes on waiting.
    pub async fn arrived(&self, source: Uuid, one: &Waiting, item: Option<Uuid>) -> Result<()> {
        sqlx::query(
            "update things set item = $3, said = $4, tries = 0, trouble = null,
                 state = case when $3 is null then 'deleted' when says = $5 and albums = $6 then 'here' else 'waiting' end
             where source = $1 and theirs = $2",
        )
        .bind(source)
        .bind(&one.theirs)
        .bind(item)
        .bind(Json(one.history()))
        .bind(&one.says)
        .bind(&one.albums)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    pub async fn failed(&self, source: Uuid, theirs: &str, why: &str) -> Result<()> {
        sqlx::query(
            "update things set tries = tries + 1, trouble = $3,
                 state = case when tries + 1 >= $4 then 'failed' else 'waiting' end
             where source = $1 and theirs = $2",
        )
        .bind(source)
        .bind(theirs)
        .bind(why)
        .bind(TRIES)
        .execute(&self.0)
        .await?;
        Ok(())
    }
}
