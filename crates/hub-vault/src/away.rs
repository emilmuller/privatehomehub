//! Who gets to the door of the hub from outside, and whether there is one.

use hub_live::To;
use hub_protocol::{AWAY, FromAnywhere, web_address::AddressFrom};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{BROWSER_HOURS, BROWSER_IDLE_MINUTES, DEVICE_IDLE_DAYS, Result, SignedInDevice, Vault};

/// More than anybody has. The ones that came last count.
const MOST: i32 = 50;

/// What the hub knows about its address on the internet.
#[derive(Debug, Clone, Default)]
pub struct KnownAddress {
    pub from: Option<AddressFrom>,
    /// The last one there was.
    pub now: Option<String>,
    /// The one before that, and when it changed.
    pub before: Option<(String, Timestamp)>,
}

impl Vault {
    /// Who the owner wants to reach the hub when they are not at home.
    pub async fn from_anywhere(&self) -> Result<FromAnywhere> {
        let (on, browsers) = sqlx::query_as("select away, browsers from hub").fetch_one(&self.pool).await?;
        Ok(FromAnywhere { on, browsers })
    }

    pub async fn set_from_anywhere(&self, FromAnywhere { on, browsers }: FromAnywhere) -> Result<()> {
        sqlx::query("update hub set away = $1, browsers = $2").bind(on).bind(browsers).execute(&self.pool).await?;
        self.live.tell(To::Everyone, AWAY);
        Ok(())
    }

    /// The relay that the owner runs, if they do.
    pub async fn relay(&self) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("select relay from hub").fetch_one(&self.pool).await?)
    }

    pub async fn set_relay(&self, address: Option<&str>) -> Result<()> {
        sqlx::query("update hub set relay = $1").bind(address).execute(&self.pool).await?;
        self.live.tell(To::Everyone, AWAY);
        Ok(())
    }

    pub async fn web_address(&self) -> Result<KnownAddress> {
        let (from, now, before, changed_at): (Option<Json<AddressFrom>>, _, Option<String>, Option<SqlTimestamp>) =
            sqlx::query_as("select web_from, web_known, web_before, web_changed_at from hub")
                .fetch_one(&self.pool)
                .await?;
        let before = before.zip(changed_at.map(SqlTimestamp::to_jiff));
        Ok(KnownAddress { from: from.map(|Json(from)| from), now, before })
    }

    /// The hub gets its address from somewhere else now.
    pub async fn set_web_address(&self, from: Option<&AddressFrom>) -> Result<()> {
        sqlx::query("update hub set web_from = $1").bind(from.map(Json)).execute(&self.pool).await?;
        self.live.tell(To::Everyone, AWAY);
        Ok(())
    }

    /// This address leads to the hub. Remembers the one from before if it is another one.
    pub async fn found_web_address(&self, address: &str) -> Result<()> {
        let changed = sqlx::query(
            "update hub set web_before = web_known, web_changed_at = now(), web_known = $1
             where web_known is distinct from $1",
        );
        changed.bind(address).execute(&self.pool).await?;
        self.live.tell(To::Everyone, AWAY);
        Ok(())
    }

    /// Whether somebody who is called this on the network may come to the door.
    pub async fn knows(&self, endpoint: &[u8; 32]) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists (select from known_devices
                            where endpoint = $1 and came_at > now() - make_interval(days => $2))
                 or exists (select from links where endpoint = $1 and expires_at > now())
                 or exists (select from recovery_codes where endpoint = $1)",
        )
        .bind(endpoint.as_slice())
        .bind(DEVICE_IDLE_DAYS)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Whether a browser that is called this is signed in.
    pub async fn knows_browser(&self, endpoint: &[u8; 32]) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists (select from known_devices k join devices d using (user_id, key_thumbprint)
                            where k.endpoint = $1 and d.kind = 'browser')",
        )
        .bind(endpoint.as_slice())
        .fetch_one(&self.pool)
        .await?)
    }

    /// Signs out the browsers that nobody uses any more, or `all` of them. They do not get to the door any more either.
    /// Returns whose they were.
    pub async fn end_browsers(&self, all: bool) -> Result<Vec<Uuid>> {
        let mut gone: Vec<Uuid> = sqlx::query_scalar(
            "with gone as (
                 delete from devices
                 where kind = 'browser' and ($1 or last_seen_at < now() - make_interval(mins => $2)
                                                or signed_in_at < now() - make_interval(hours => $3))
                 returning user_id, key_thumbprint),
             unknown as (
                 delete from known_devices k using gone
                 where k.user_id = gone.user_id and k.key_thumbprint = gone.key_thumbprint)
             select user_id from gone",
        )
        .bind(all)
        .bind(BROWSER_IDLE_MINUTES)
        .bind(BROWSER_HOURS)
        .fetch_all(&self.pool)
        .await?;
        gone.sort();
        gone.dedup();
        Ok(gone)
    }

    /// Notes what the network layer calls this device.
    pub async fn goes_by(&self, device: &SignedInDevice, endpoint: &[u8; 32]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        goes_by(&mut tx, device.user_id, &device.key_thumbprint, endpoint).await?;
        tx.commit().await?;
        Ok(())
    }
}

pub(crate) async fn goes_by(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    key_thumbprint: &[u8; 32],
    endpoint: &[u8; 32],
) -> Result<()> {
    sqlx::query(
        "insert into known_devices (user_id, endpoint, key_thumbprint) values ($1, $2, $3)
         on conflict (user_id, endpoint) do update set key_thumbprint = $3, came_at = now()",
    )
    .bind(user)
    .bind(endpoint.as_slice())
    .bind(key_thumbprint.as_slice())
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "delete from known_devices where user_id = $1 and endpoint not in (
             select endpoint from known_devices where user_id = $1 order by came_at desc limit $2)",
    )
    .bind(user)
    .bind(MOST)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
