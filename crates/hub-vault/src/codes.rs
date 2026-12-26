//! Short codes in place of the password, on a device that somebody shares with others.

use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{DEVICE_IDLE_DAYS, Result, SignedInDevice, Vault, VaultError, event};

/// Wrong codes in a row, before only the password gets in. Four digits hold out against that: one in two thousand gets
/// lucky.
const TRIES: i32 = 5;

/// What it takes to check a code.
pub struct Code {
    pub user_id: Uuid,
    pub record: Vec<u8>,
    /// How many tries are left if this one is wrong.
    pub left: u8,
}

impl Vault {
    /// From now on this code gets in on this device. It takes the place of the one before.
    pub async fn choose_code(&self, device: &SignedInDevice, record: &[u8]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "insert into codes (user_id, key_thumbprint, record) values ($1, $2, $3)
             on conflict (user_id, key_thumbprint) do update set record = $3, tries = 0, chosen_at = now()",
        )
        .bind(device.user_id)
        .bind(device.key_thumbprint.as_slice())
        .bind(record)
        .execute(&mut *tx)
        .await?;
        event(&mut tx, device.user_id, "code", "").await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn has_code(&self, device: &SignedInDevice) -> Result<bool> {
        Ok(sqlx::query_scalar("select exists (select from codes where user_id = $1 and key_thumbprint = $2)")
            .bind(device.user_id)
            .bind(device.key_thumbprint.as_slice())
            .fetch_one(&self.pool)
            .await?)
    }

    pub async fn forget_code(&self, device: &SignedInDevice) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        forget(&mut tx, device.user_id, &device.key_thumbprint).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Begins a try. It counts from now on, because only the device finds out that a code was wrong. Nothing if there is
    /// no code here, or if there were too many wrong ones.
    pub async fn try_code(&self, username: &str, key_thumbprint: &[u8; 32]) -> Result<Option<Code>> {
        let row: Option<(Uuid, Vec<u8>, i32)> = sqlx::query_as(
            "update codes c set tries = c.tries + 1 from accounts u, devices d
             where u.username = $1 and c.user_id = u.id and c.key_thumbprint = $2 and c.tries < $3
               and d.user_id = u.id and d.key_thumbprint = c.key_thumbprint
               and d.last_seen_at > now() - make_interval(days => $4)
             returning c.user_id, c.record, c.tries",
        )
        .bind(username)
        .bind(key_thumbprint.as_slice())
        .bind(TRIES)
        .bind(DEVICE_IDLE_DAYS)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(user_id, record, tries)| Code { user_id, record, left: (TRIES - tries).try_into().unwrap_or(0) }))
    }

    /// Ends the session, but not for good: the device stays among those of the user, and their code or passkey gets in
    /// again. Without either this is an error, because only the password would lead back.
    pub async fn lock(&self, device: &SignedInDevice) -> Result<()> {
        // No token has this hash.
        let nobody: [u8; 32] = hub_crypto::secret::random_bytes();
        let locked = sqlx::query(
            "update devices d set token_hash = $2 where d.id = $1
               and (exists (select from codes c where c.user_id = d.user_id and c.key_thumbprint = d.key_thumbprint)
                 or exists (select from passkeys p where p.user_id = d.user_id))",
        )
        .bind(device.device_id)
        .bind(nobody.as_slice())
        .execute(&self.pool)
        .await?;
        if locked.rows_affected() == 1 { Ok(()) } else { Err(VaultError::NotFound) }
    }
}

/// Somebody came in, so whoever tried before was most likely them.
pub(crate) async fn came_in(tx: &mut Transaction<'_, Postgres>, user: Uuid, key_thumbprint: &[u8; 32]) -> Result<()> {
    sqlx::query("update codes set tries = 0 where user_id = $1 and key_thumbprint = $2")
        .bind(user)
        .bind(key_thumbprint.as_slice())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub(crate) async fn forget(tx: &mut Transaction<'_, Postgres>, user: Uuid, key_thumbprint: &[u8]) -> Result<()> {
    sqlx::query("delete from codes where user_id = $1 and key_thumbprint = $2")
        .bind(user)
        .bind(key_thumbprint)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
