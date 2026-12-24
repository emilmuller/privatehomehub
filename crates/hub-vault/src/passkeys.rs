//! Passkeys, which get somebody in on any device.

use hub_protocol::passkeys::Passkey;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::types::JsonValue;
use uuid::Uuid;

use crate::{Result, SignedInDevice, Vault, VaultError, event};

pub struct NewPasskey<'a> {
    pub credential_id: &'a [u8],
    /// Everything it takes to check a signature.
    pub credential: &'a JsonValue,
    pub name: &'a str,
    /// Locked with the secret of the passkey.
    pub wrapped_account_key: &'a [u8],
}

/// The passkey that somebody holds up, and whose it is.
pub struct FoundPasskey {
    pub id: Uuid,
    pub user_id: Uuid,
    pub credential: JsonValue,
    pub wrapped_account_key: Vec<u8>,
}

type Row = (Uuid, String, SqlTimestamp, Option<SqlTimestamp>, Vec<u8>);

impl Vault {
    pub async fn passkeys(&self, user_id: Uuid) -> Result<Vec<Passkey>> {
        let rows: Vec<Row> = sqlx::query_as(
            "select id, name, created_at, used_at, credential_id from passkeys where user_id = $1 order by created_at",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(passkey).collect())
    }

    pub async fn add_passkey(&self, device: &SignedInDevice, new: NewPasskey<'_>) -> Result<Passkey> {
        let mut tx = self.pool.begin().await?;
        let row: Row = sqlx::query_as(
            "insert into passkeys (user_id, credential_id, credential, name, wrapped_account_key)
             values ($1, $2, $3, $4, $5) returning id, name, created_at, used_at, credential_id",
        )
        .bind(device.user_id)
        .bind(new.credential_id)
        .bind(new.credential)
        .bind(new.name)
        .bind(new.wrapped_account_key)
        .fetch_one(&mut *tx)
        .await?;
        event(&mut tx, device.user_id, "passkey", new.name).await?;
        tx.commit().await?;
        Ok(passkey(row))
    }

    /// Nothing if nobody has it, or not the person that the passkey says.
    pub async fn passkey(&self, person_id: Uuid, credential_id: &[u8]) -> Result<Option<FoundPasskey>> {
        let row: Option<(Uuid, Uuid, JsonValue, Vec<u8>)> = sqlx::query_as(
            "select p.id, p.user_id, p.credential, p.wrapped_account_key from passkeys p join users u on u.id = p.user_id
             where p.credential_id = $1 and u.person_id = $2",
        )
        .bind(credential_id)
        .bind(person_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(id, user_id, credential, wrapped_account_key)| FoundPasskey {
            id,
            user_id,
            credential,
            wrapped_account_key,
        }))
    }

    /// Somebody came in with it. It may count how often that happens, which gives away copies.
    pub async fn passkey_used(&self, id: Uuid, credential: &JsonValue) -> Result<()> {
        sqlx::query("update passkeys set used_at = now(), credential = $2 where id = $1")
            .bind(id)
            .bind(credential)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn rename_passkey(&self, user_id: Uuid, id: Uuid, name: &str) -> Result<()> {
        let done = sqlx::query("update passkeys set name = $3 where id = $1 and user_id = $2")
            .bind(id)
            .bind(user_id)
            .bind(name)
            .execute(&self.pool)
            .await?;
        if done.rows_affected() == 1 { Ok(()) } else { Err(VaultError::NotFound) }
    }

    pub async fn remove_passkey(&self, user_id: Uuid, id: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let name: Option<String> =
            sqlx::query_scalar("delete from passkeys where id = $1 and user_id = $2 returning name")
                .bind(id)
                .bind(user_id)
                .fetch_optional(&mut *tx)
                .await?;
        event(&mut tx, user_id, "passkey-removed", &name.ok_or(VaultError::NotFound)?).await?;
        tx.commit().await?;
        Ok(())
    }
}

fn passkey((id, name, created_at, used_at, credential_id): Row) -> Passkey {
    Passkey {
        id,
        name,
        created_at: created_at.to_jiff(),
        used_at: used_at.map(SqlTimestamp::to_jiff),
        credential_id: credential_id.into(),
    }
}
