use hub_bridge::Place;
use hub_protocol::{Audience, HubKey, homes::PersonElsewhere};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{AssertSqlSafe, FromRow, PgPool, types::Json};
use uuid::Uuid;

use crate::{
    About, Result,
    sharing::{Gift, Got, Granted},
};

pub(crate) struct Store(pub PgPool);

#[derive(Debug, Clone, FromRow)]
pub(crate) struct HomeRow {
    pub id: Uuid,
    #[sqlx(try_from = "Vec<u8>")]
    pub key: Key,
    pub name: String,
    pub place: Json<Place>,
    pub hub: Json<About>,
    pub since: SqlTimestamp,
    pub seen_at: Option<SqlTimestamp>,
    pub ended_at: Option<SqlTimestamp>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Key(pub HubKey);

impl TryFrom<Vec<u8>> for Key {
    type Error = &'static str;

    fn try_from(bytes: Vec<u8>) -> Result<Self, &'static str> {
        bytes.try_into().map(|bytes| Self(HubKey(bytes))).map_err(|_| "the key of a hub has 32 bytes")
    }
}

#[derive(Debug, Clone, FromRow)]
pub(crate) struct ShareRow {
    pub id: Uuid,
    pub home: Uuid,
    pub area: String,
    pub item: String,
    pub label: String,
    pub by: Uuid,
    #[sqlx(try_from = "String")]
    pub audience: Audience,
    pub since: SqlTimestamp,
    #[sqlx(try_from = "String")]
    pub access: Granted,
    pub shows: Vec<String>,
}

const SHARE: &str = "select id, home, area, item, label, by, audience, since, access, shows from shares";

#[derive(Debug, Clone, FromRow)]
pub(crate) struct PersonRow {
    pub home: Uuid,
    pub id: Uuid,
    /// What their own home knows them by.
    pub theirs: Uuid,
    pub account: Option<Uuid>,
    pub name: String,
    pub version: Option<String>,
}

impl PersonRow {
    pub fn person(self) -> PersonElsewhere {
        PersonElsewhere { id: self.id, account: self.account, name: self.name, picture: self.version }
    }
}

#[derive(Debug, FromRow)]
pub(crate) struct WaitingRow {
    pub number: i64,
    pub id: Uuid,
    pub path: String,
    pub body: Vec<u8>,
}

#[derive(Debug, FromRow)]
pub(crate) struct InvitationRow {
    pub id: Uuid,
    pub made_at: SqlTimestamp,
    pub expires_at: SqlTimestamp,
}

/// What an invitation is good for.
#[derive(Debug, FromRow)]
pub(crate) struct Accepted {
    pub by: Uuid,
    pub find: Vec<Uuid>,
}

/// How often something is brought to a hub that answers and does not take it. With the breaks in between that takes hours, and
/// then what comes after it has waited long enough.
const MOST_TRIES: i32 = 300;

/// The link that connected a home must not bring it back once it is over.
const FORGET_INVITATION: &str = "delete from invitations where used_by = (select key from homes where id = $1)";

impl Store {
    pub async fn homes(&self) -> Result<Vec<HomeRow>> {
        Ok(sqlx::query_as("select id, key, name, place, hub, since, seen_at, ended_at from homes order by since")
            .fetch_all(&self.0)
            .await?)
    }

    /// Notes that a home is connected. One that was before keeps its id, but nothing that was shared.
    pub async fn connect(&self, key: HubKey, name: &str, place: &Place, hub: &About, by: Uuid) -> Result<Uuid> {
        let mut tx = self.0.begin().await?;
        sqlx::query("delete from shares where home in (select id from homes where key = $1 and ended_at is not null)")
            .bind(&key.0[..])
            .execute(&mut *tx)
            .await?;
        let id = sqlx::query_scalar(
            "insert into homes (id, key, name, place, hub, by, seen_at) values ($1, $2, $3, $4, $5, $6, now())
             on conflict (key) do update set name = $3, place = $4, hub = $5, seen_at = now(), ended_at = null,
                 since = case when homes.ended_at is null then homes.since else now() end
             returning id",
        )
        .bind(Uuid::now_v7())
        .bind(&key.0[..])
        .bind(name)
        .bind(Json(place))
        .bind(Json(hub))
        .bind(by)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Whether anything about it is new.
    pub async fn moved(&self, home: Uuid, name: &str, place: &Place, hub: &About) -> Result<bool> {
        let changed = sqlx::query(
            "update homes set name = $2, place = $3, hub = $4
             where id = $1 and (name, place, hub) is distinct from ($2, $3, $4)",
        )
        .bind(home)
        .bind(name)
        .bind(Json(place))
        .bind(Json(hub))
        .execute(&self.0)
        .await?;
        Ok(changed.rows_affected() > 0)
    }

    pub async fn seen(&self, home: Uuid) -> Result<()> {
        sqlx::query("update homes set seen_at = now() where id = $1").bind(home).execute(&self.0).await?;
        Ok(())
    }

    pub async fn silent_for(&self, days: i32) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar("select id from homes where seen_at < now() - make_interval(days => $1)")
            .bind(days)
            .fetch_all(&self.0)
            .await?)
    }

    /// They ended it. What was shared with them is over, and what waits for them will not go anywhere.
    pub async fn ended(&self, home: Uuid) -> Result<()> {
        let mut tx = self.0.begin().await?;
        for change in [
            "update homes set ended_at = now() where id = $1 and ended_at is null",
            "delete from shares where home = $1",
            "delete from waiting where home = $1",
            "delete from people where home = $1",
            "delete from received where home = $1",
            FORGET_INVITATION,
        ] {
            sqlx::query(change).bind(home).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn remove(&self, home: Uuid) -> Result<()> {
        let mut tx = self.0.begin().await?;
        for change in [FORGET_INVITATION, "delete from homes where id = $1"] {
            sqlx::query(change).bind(home).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    // Invitations

    pub async fn invite(&self, id: Uuid, secret: &[u8], by: Uuid, find: &[Uuid], until: Timestamp) -> Result<()> {
        sqlx::query("insert into invitations (id, secret, by, find, expires_at) values ($1, $2, $3, $4, $5)")
            .bind(id)
            .bind(secret)
            .bind(by)
            .bind(find)
            .bind(until.to_sqlx())
            .execute(&self.0)
            .await?;
        Ok(())
    }

    pub async fn open_invitations(&self) -> Result<Vec<InvitationRow>> {
        Ok(sqlx::query_as(
            "select id, made_at, expires_at from invitations where used_by is null and expires_at > now()
             order by made_at",
        )
        .fetch_all(&self.0)
        .await?)
    }

    pub async fn take_back(&self, invitation: Uuid) -> Result<()> {
        sqlx::query("delete from invitations where id = $1 and used_by is null")
            .bind(invitation)
            .execute(&self.0)
            .await?;
        Ok(())
    }

    /// Only the first hub can use an invitation. It may do so again for an hour, because the answer can get lost.
    pub async fn accept(&self, secret: &[u8], key: HubKey) -> Result<Option<Accepted>> {
        Ok(sqlx::query_as(
            "update invitations set used_by = $2 where secret = $1 and expires_at > now()
                 and (used_by is null or used_by = $2 and made_at > now() - interval '1 hour')
             returning by, find",
        )
        .bind(secret)
        .bind(&key.0[..])
        .fetch_optional(&self.0)
        .await?)
    }

    pub async fn forget_old_invitations(&self) -> Result<()> {
        sqlx::query("delete from invitations where expires_at < now()").execute(&self.0).await?;
        Ok(())
    }

    // What others may see

    pub async fn shares(&self) -> Result<Vec<ShareRow>> {
        let all = sqlx::query_as(AssertSqlSafe(format!("{SHARE} order by since, id")));
        Ok(all.fetch_all(&self.0).await?)
    }

    pub async fn shares_of(&self, area: &str, item: &str) -> Result<Vec<ShareRow>> {
        let some = sqlx::query_as(AssertSqlSafe(format!("{SHARE} where area = $1 and item = $2 order by since, id")));
        Ok(some.bind(area).bind(item).fetch_all(&self.0).await?)
    }

    /// What lets a home see something, if anything does.
    pub async fn given(&self, home: Uuid, area: &str, item: &str) -> Result<Option<ShareRow>> {
        let share = sqlx::query_as(AssertSqlSafe(format!("{SHARE} where home = $1 and area = $2 and item = $3")));
        Ok(share.bind(home).bind(area).bind(item).fetch_optional(&self.0).await?)
    }

    /// Follows what became of the thing itself. Answers whether the other home sees a difference. If somebody has changed
    /// the share since it was `read`, that stays, because it could allow less than before. Then everything is looked at
    /// again anyway.
    pub async fn update_share(
        &self,
        read: &ShareRow,
        label: &str,
        audience: Audience,
        access: Granted,
    ) -> Result<bool> {
        let changed = sqlx::query(
            "update shares set label = $2, audience = $3, access = $4
             where id = $1 and (label, audience, access) is distinct from ($2, $3, $4)
                 and (label, audience, access) = ($5, $6, $7)",
        )
        .bind(read.id)
        .bind(label)
        .bind(audience.to_string())
        .bind(access.word())
        .bind(&read.label)
        .bind(read.audience.to_string())
        .bind(read.access.word())
        .execute(&self.0)
        .await?;
        Ok(changed.rows_affected() > 0)
    }

    /// Only these people at home read in a list from now on that something is shared, with other homes or with a link.
    pub async fn show_shared_to(&self, area: &str, item: &str, audience: Audience) -> Result<()> {
        let shown = sqlx::query(
            "with link as (update links set audience = $3 where area = $1 and item = $2)
             update shares set audience = $3 where area = $1 and item = $2",
        );
        shown.bind(area).bind(item).bind(audience.to_string()).execute(&self.0).await?;
        Ok(())
    }

    /// Whether this is new.
    pub async fn share(&self, home: Uuid, share: &crate::Share<'_>) -> Result<bool> {
        let shared = sqlx::query(
            "insert into shares (id, home, area, item, label, by, audience, access, shows)
             select $1, id, $3, $4, $5, $6, $7, $8, $9 from homes where id = $2 and ended_at is null
             on conflict (home, area, item) do update set label = $5, access = $8, shows = $9
             where (shares.label, shares.access, shares.shows) is distinct from ($5, $8, $9)",
        )
        .bind(Uuid::now_v7())
        .bind(home)
        .bind(share.area)
        .bind(share.item)
        .bind(share.label)
        .bind(share.by)
        .bind(share.audience.to_string())
        .bind(Granted(share.access).word())
        .bind(share.shows)
        .execute(&self.0)
        .await?;
        Ok(shared.rows_affected() > 0)
    }

    /// Whether this is new.
    pub async fn rename_share(&self, area: &str, item: &str, label: &str) -> Result<bool> {
        let renamed = sqlx::query("update shares set label = $3 where area = $1 and item = $2 and label <> $3")
            .bind(area)
            .bind(item)
            .bind(label)
            .execute(&self.0)
            .await?;
        Ok(renamed.rows_affected() > 0)
    }

    /// What was shared until now, with one home or all of them. With `is_gone`, it is kept for whoever restores the thing.
    pub async fn stop_sharing(
        &self,
        home: Option<Uuid>,
        area: &str,
        item: &str,
        is_gone: bool,
    ) -> Result<Vec<ShareRow>> {
        let stopped = sqlx::query_as(
            "with stopped as (
                 delete from shares where area = $1 and item = $2 and ($3::uuid is null or home = $3) returning *
             ), kept as (
                 insert into ended_shares (id, home, area, item, label, by, audience, since, access, shows)
                 select id, home, area, item, label, by, audience, since, access, shows from stopped where $4
                 on conflict (home, area, item) do update set id = excluded.id, label = excluded.label,
                     by = excluded.by, audience = excluded.audience, since = excluded.since,
                     access = excluded.access, shows = excluded.shows, ended_at = excluded.ended_at
             )
             select id, home, area, item, label, by, audience, since, access, shows from stopped",
        );
        Ok(stopped.bind(area).bind(item).bind(home).bind(is_gone).fetch_all(&self.0).await?)
    }

    /// The shares of these things that ended when they went, since that moment. They are only there once.
    pub async fn take_ended(&self, things: &[Uuid], since: Timestamp) -> Result<Vec<ShareRow>> {
        let ended = sqlx::query_as(
            "delete from ended_shares where item = any($1::uuid[]::text[]) and ended_at >= $2
             returning id, home, area, item, label, by, audience, since, access, shows",
        );
        Ok(ended.bind(things).bind(since.to_sqlx()).fetch_all(&self.0).await?)
    }

    /// Nobody can restore those any more.
    pub async fn forget_ended(&self) -> Result<()> {
        sqlx::query("delete from ended_shares where ended_at < now() - make_interval(days => $1)")
            .bind(hub_home::changes::KEPT as i32)
            .execute(&self.0)
            .await?;
        Ok(())
    }

    pub async fn shared(&self, home: Uuid, area: &str) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar("select item from shares where home = $1 and area = $2")
            .bind(home)
            .bind(area)
            .fetch_all(&self.0)
            .await?)
    }

    pub async fn who_sees(&self, area: &str) -> Result<Vec<(String, Uuid)>> {
        Ok(sqlx::query_as("select item, home from shares where area = $1 order by since, id")
            .bind(area)
            .fetch_all(&self.0)
            .await?)
    }

    pub async fn may(&self, home: Uuid, area: &str, item: &str) -> Result<bool> {
        Ok(sqlx::query_scalar("select exists (select from shares where home = $1 and area = $2 and item = $3)")
            .bind(home)
            .bind(area)
            .bind(item)
            .fetch_one(&self.0)
            .await?)
    }

    // What others share with this home

    pub async fn received(&self) -> Result<Vec<Got>> {
        let all = "select id, home, area, item, name, icon, access, by, since, hidden from received
             order by lower(name), id";
        Ok(sqlx::query_as(all).fetch_all(&self.0).await?)
    }

    /// Takes over what a home shares now. Answers whether anything is different.
    pub async fn learn_received(&self, home: Uuid, gifts: &[Gift]) -> Result<bool> {
        let mut tx = self.0.begin().await?;
        let areas: Vec<&str> = gifts.iter().map(|gift| gift.area.as_str()).collect();
        let items: Vec<&str> = gifts.iter().map(|gift| gift.item.as_str()).collect();
        let gone = sqlx::query(
            "delete from received r where home = $1 and not exists (
                 select from unnest($2::text[], $3::text[]) now (area, item) where (now.area, now.item) = (r.area, r.item))",
        )
        .bind(home)
        .bind(areas)
        .bind(items)
        .execute(&mut *tx)
        .await?;
        let mut is_different = gone.rows_affected() > 0;
        for gift in gifts {
            let changed = sqlx::query(
                "insert into received (id, home, area, item, name, icon, access, by, since)
                 values ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                 on conflict (home, area, item) do update set name = $5, icon = $6, access = $7, by = $8, since = $9
                 where (received.name, received.icon, received.access, received.by, received.since)
                     is distinct from ($5, $6, $7, $8, $9)",
            )
            .bind(Uuid::now_v7())
            .bind(home)
            .bind(&gift.area)
            .bind(&gift.item)
            .bind(&gift.name)
            .bind(&gift.icon)
            .bind(Granted(gift.access).word())
            .bind(gift.by)
            .bind(gift.since.to_sqlx())
            .execute(&mut *tx)
            .await?;
            is_different |= changed.rows_affected() > 0;
        }
        tx.commit().await?;
        Ok(is_different)
    }

    /// The home it belongs to, if this is new.
    pub async fn hide(&self, id: Uuid, hidden: bool) -> Result<Option<Uuid>> {
        let hide = "update received set hidden = $2 where id = $1 and hidden <> $2 returning home";
        Ok(sqlx::query_scalar(hide).bind(id).bind(hidden).fetch_optional(&self.0).await?)
    }

    // People who live there

    pub async fn people(&self) -> Result<Vec<PersonRow>> {
        Ok(sqlx::query_as("select home, id, theirs, account, name, version from people order by lower(name), id")
            .fetch_all(&self.0)
            .await?)
    }

    /// Takes over who can be found there now. Answers whether anything is different, and whose pictures are missing.
    pub async fn learn_people(&self, home: Uuid, people: &[crate::door::Resident]) -> Result<(bool, Vec<Uuid>)> {
        let mut tx = self.0.begin().await?;
        let theirs: Vec<Uuid> = people.iter().map(|person| person.id).collect();
        let gone = sqlx::query("delete from people where home = $1 and theirs <> all($2)")
            .bind(home)
            .bind(&theirs)
            .execute(&mut *tx)
            .await?;
        let mut is_different = gone.rows_affected() > 0;
        for person in people {
            let changed = sqlx::query(
                "insert into people (id, home, theirs, account, name) values ($1, $2, $3, $4, $5)
                 on conflict (home, theirs) do update set account = $4, name = $5
                 where (people.account, people.name) is distinct from ($4, $5)",
            )
            .bind(Uuid::now_v7())
            .bind(home)
            .bind(person.id)
            .bind(person.account)
            .bind(&person.name)
            .execute(&mut *tx)
            .await?;
            let without = sqlx::query(
                "update people set version = null, picture = null
                 where home = $1 and theirs = $2 and version is not null and $3::text is null",
            )
            .bind(home)
            .bind(person.id)
            .bind(&person.picture)
            .execute(&mut *tx)
            .await?;
            is_different |= changed.rows_affected() + without.rows_affected() > 0;
        }
        let have: Vec<(Uuid, Option<String>)> =
            sqlx::query_as("select theirs, version from people where home = $1").bind(home).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        let is_missing = |person: &&crate::door::Resident| {
            person.picture.is_some() && !have.contains(&(person.id, person.picture.clone()))
        };
        Ok((is_different, people.iter().filter(is_missing).map(|person| person.id).collect()))
    }

    pub async fn set_picture(&self, home: Uuid, theirs: Uuid, version: &str, picture: &[u8]) -> Result<()> {
        sqlx::query("update people set version = $3, picture = $4 where home = $1 and theirs = $2")
            .bind(home)
            .bind(theirs)
            .bind(version)
            .bind(picture)
            .execute(&self.0)
            .await?;
        Ok(())
    }

    pub async fn picture(&self, person: Uuid) -> Result<Option<Vec<u8>>> {
        let picture = sqlx::query_scalar("select picture from people where id = $1 and picture is not null");
        Ok(picture.bind(person).fetch_optional(&self.0).await?)
    }

    // What waits to be sent

    pub async fn wait(&self, home: Uuid, path: &str, body: &[u8]) -> Result<()> {
        sqlx::query(
            "insert into waiting (id, home, path, body)
             select $1, id, $3, $4 from homes where id = $2 and ended_at is null",
        )
        .bind(Uuid::now_v7())
        .bind(home)
        .bind(path)
        .bind(body)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    pub async fn first_waiting(&self, home: Uuid) -> Result<Option<WaitingRow>> {
        let first = "select number, id, path, body from waiting where home = $1 order by number limit 1";
        Ok(sqlx::query_as(first).bind(home).fetch_optional(&self.0).await?)
    }

    /// Notes that their hub answered and did not take this. Answers whether to give up.
    pub async fn fails(&self, number: i64) -> Result<bool> {
        let is_hopeless = "update waiting set tries = tries + 1 where number = $1 returning tries >= $2";
        Ok(sqlx::query_scalar(is_hopeless).bind(number).bind(MOST_TRIES).fetch_one(&self.0).await?)
    }

    pub async fn arrived(&self, number: i64) -> Result<()> {
        sqlx::query("delete from waiting where number = $1").bind(number).execute(&self.0).await?;
        Ok(())
    }
}
