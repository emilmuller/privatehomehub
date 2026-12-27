//! Accounts that were removed. They wait until somebody restores them, or deletes them for good after a while.

use hub_live::To;
use hub_protocol::{AccountRemoved, Role};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{Result, SignedInDevice, Vault, VaultError, event, role_from};

/// The topic for whoever shows people.
const TOPIC: &str = "accounts";

impl Vault {
    /// Nobody can sign in to this account any more, and whoever is signed in with it no longer is, apps included. What
    /// belongs to it stays. Returns the account.
    ///
    /// Nobody can remove the owner, and only the owner an administrator.
    pub async fn remove_account(&self, by: &SignedInDevice, person_id: Uuid) -> Result<Uuid> {
        let mut tx = self.pool.begin().await?;
        let user = remove(&mut tx, by, person_id).await?.ok_or(VaultError::NotFound)?;
        tx.commit().await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok(user)
    }

    /// Whoever it belongs to can sign in again, with the password, a passkey or a recovery code they had. If they got
    /// another account in the meantime, that one is removed. Returns the account, and the one that it replaces.
    pub async fn restore_account(&self, by: &SignedInDevice, person_id: Uuid) -> Result<(Uuid, Option<Uuid>)> {
        let mut tx = self.pool.begin().await?;
        let user: Uuid =
            sqlx::query_scalar("select id from removed_accounts where person_id = $1 and deleting_at is null")
                .bind(person_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(VaultError::NotFound)?;
        let replaced = remove(&mut tx, by, person_id).await?;
        let restored =
            sqlx::query("update users set removed_at = null where id = $1 and deleting_at is null").bind(user);
        if restored.execute(&mut *tx).await?.rows_affected() == 0 {
            return Err(VaultError::NotFound);
        }
        event(&mut tx, user, "restored", &format!("by {}", by.username)).await?;
        tx.commit().await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok((user, replaced))
    }

    /// A person who has one cannot be deleted as long as it is there.
    pub async fn has_no_removed_account(&self, person_id: Uuid) -> Result<()> {
        let removed: bool =
            sqlx::query_scalar("select exists (select from users where person_id = $1 and removed_at is not null)")
                .bind(person_id)
                .fetch_one(&self.pool)
                .await?;
        if removed { Err(VaultError::Removed) } else { Ok(()) }
    }

    /// Those that can be restored, with the person each of them belongs to. One at most for each of them.
    pub async fn removed_accounts(&self) -> Result<Vec<(Uuid, AccountRemoved)>> {
        let rows: Vec<(Uuid, String, SqlTimestamp)> =
            sqlx::query_as("select person_id, username, removed_at from removed_accounts where deleting_at is null")
                .fetch_all(&self.pool)
                .await?;
        Ok(rows
            .into_iter()
            .map(|(person, username, at)| (person, AccountRemoved { username, at: at.to_jiff() }))
            .collect())
    }

    /// Nobody can restore this account from now on, because everything in it is about to be deleted. Returns the account.
    ///
    /// Only the owner deletes an administrator, as when it was removed, and nobody deletes an account that was removed a
    /// moment ago.
    pub async fn begin_deleting(&self, by: &SignedInDevice, person_id: Uuid) -> Result<Uuid> {
        let mut tx = self.pool.begin().await?;
        let (user, role, at): (Uuid, String, SqlTimestamp) = sqlx::query_as(
            "select id, role, removed_at from users
             where id = (select id from removed_accounts where person_id = $1) and removed_at is not null for update",
        )
        .bind(person_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VaultError::NotFound)?;
        if role_from(&role) == Role::Administrator && by.role != Role::Owner {
            return Err(VaultError::OnlyOwner);
        }
        let removed = AccountRemoved { username: String::new(), at: at.to_jiff() };
        if removed.can_be_deleted_from() > Timestamp::now() {
            return Err(VaultError::RemovedJustNow);
        }
        sqlx::query("update users set deleting_at = coalesce(deleting_at, now()) where id = $1")
            .bind(user)
            .execute(&mut *tx)
            .await?;
        event(&mut tx, user, "deleting", &format!("by {}", by.username)).await?;
        tx.commit().await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok(user)
    }

    /// The accounts that [`Vault::begin_deleting`] was called for, and that are still there.
    pub async fn being_deleted(&self) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar("select id from users where deleting_at is not null").fetch_all(&self.pool).await?)
    }

    /// The account is gone after this. Call it when nothing that belongs to it is left. Its person can get another one,
    /// and somebody else the username.
    pub async fn finish_deleting(&self, user: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("delete from links where user_id = $1").bind(user).execute(&mut *tx).await?;
        let deleted = sqlx::query("delete from users where id = $1 and deleting_at is not null").bind(user);
        if deleted.execute(&mut *tx).await?.rows_affected() == 0 {
            return Err(VaultError::NotFound);
        }
        event(&mut tx, user, "deleted", "").await?;
        tx.commit().await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok(())
    }

    /// Whether there is such an account, also if it was removed.
    pub async fn has_account(&self, user: Uuid) -> Result<bool> {
        let there = sqlx::query_scalar("select exists (select from users where id = $1)");
        Ok(there.bind(user).fetch_one(&self.pool).await?)
    }

    /// The same as [`Vault::owners`], of accounts that were removed, the last one first.
    pub async fn owners_of_removed(&self) -> Result<Vec<(Uuid, Uuid)>> {
        Ok(sqlx::query_as("select id, person_id from users where removed_at is not null order by removed_at desc")
            .fetch_all(&self.pool)
            .await?)
    }
}

/// Removes the account that this person has now, if they have one. See [`Vault::remove_account`].
async fn remove(tx: &mut Transaction<'_, Postgres>, by: &SignedInDevice, person_id: Uuid) -> Result<Option<Uuid>> {
    let found: Option<(Uuid, String)> =
        sqlx::query_as("select id, role from users where person_id = $1 and removed_at is null for update")
            .bind(person_id)
            .fetch_optional(&mut **tx)
            .await?;
    let Some((user, role)) = found else { return Ok(None) };
    match role_from(&role) {
        Role::Owner => return Err(VaultError::StaysOwner),
        Role::Administrator if by.role != Role::Owner => return Err(VaultError::OnlyOwner),
        _ => {}
    }
    for end in [
        "update users set removed_at = now() where id = $1",
        "delete from devices where user_id = $1",
        "delete from known_devices where user_id = $1",
        "delete from codes where user_id = $1",
        "delete from apps where user_id = $1",
        "update emergency_contacts set waited_hours = null where user_id = $1 or contact = $1",
        // Such as one for a new password.
        "delete from links where user_id = $1",
        // The code that somebody keeps stays, like the password, for when the account is restored.
        "delete from recovery_codes where contact = $1 or user_id = $1 and wait_hours > 0",
    ] {
        sqlx::query(end).bind(user).execute(&mut **tx).await?;
    }
    event(tx, user, "removed", &format!("by {}", by.username)).await?;
    Ok(Some(user))
}
