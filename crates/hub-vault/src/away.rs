//! Who gets to the door of the hub from outside, and whether there is one.

use hub_live::To;
use hub_protocol::AWAY;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{DEVICE_IDLE_DAYS, Result, SignedInDevice, Vault};

/// More than anybody has. The ones that came last count.
const MOST: i32 = 50;

impl Vault {
    /// Whether the owner wants devices to reach the hub when they are not at home.
    pub async fn away(&self) -> Result<bool> {
        Ok(sqlx::query_scalar("select away from hub").fetch_one(&self.pool).await?)
    }

    pub async fn set_away(&self, on: bool) -> Result<()> {
        sqlx::query("update hub set away = $1").bind(on).execute(&self.pool).await?;
        self.live.tell(To::Everyone, AWAY);
        Ok(())
    }

    /// Whether somebody who is called this on the network may come to the door.
    pub async fn knows(&self, endpoint: &[u8; 32]) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists (select from known_devices
                            where endpoint = $1 and came_at > now() - make_interval(days => $2))
                 or exists (select from links where endpoint = $1 and expires_at > now())",
        )
        .bind(endpoint.as_slice())
        .bind(DEVICE_IDLE_DAYS)
        .fetch_one(&self.pool)
        .await?)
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
