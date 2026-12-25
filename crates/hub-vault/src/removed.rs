//! Accounts that were removed. They wait for a while, so that they can be restored.

use hub_live::To;
use hub_protocol::{AccountRemoved, Role};
use jiff_sqlx::Timestamp as SqlTimestamp;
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
        let (user, role): (Uuid, String) =
            sqlx::query_as("select id, role from users where person_id = $1 and removed_at is null for update")
                .bind(person_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(VaultError::NotFound)?;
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
            // Such as one for a new password.
            "delete from links where user_id = $1",
        ] {
            sqlx::query(end).bind(user).execute(&mut *tx).await?;
        }
        event(&mut tx, user, "removed", &format!("by {}", by.username)).await?;
        tx.commit().await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok(user)
    }

    /// Whoever it belongs to can sign in again, with the password or a passkey they had. Returns the account.
    pub async fn restore_account(&self, by: &SignedInDevice, person_id: Uuid) -> Result<Uuid> {
        let mut tx = self.pool.begin().await?;
        let user: Uuid = sqlx::query_scalar(
            "update users set removed_at = null where person_id = $1 and removed_at is not null returning id",
        )
        .bind(person_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VaultError::NotFound)?;
        event(&mut tx, user, "restored", &format!("by {}", by.username)).await?;
        tx.commit().await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok(user)
    }

    /// Whoever has one gets it back rather than another one, and cannot be deleted as long as it is there.
    pub async fn has_no_removed_account(&self, person_id: Uuid) -> Result<()> {
        let removed: bool =
            sqlx::query_scalar("select exists (select from users where person_id = $1 and removed_at is not null)")
                .bind(person_id)
                .fetch_one(&self.pool)
                .await?;
        if removed { Err(VaultError::Removed) } else { Ok(()) }
    }

    /// Those that can be restored, with the person each of them belongs to.
    pub async fn removed_accounts(&self) -> Result<Vec<(Uuid, AccountRemoved)>> {
        let rows: Vec<(Uuid, String, SqlTimestamp)> =
            sqlx::query_as("select person_id, username, removed_at from users where removed_at is not null")
                .fetch_all(&self.pool)
                .await?;
        Ok(rows
            .into_iter()
            .map(|(person, username, at)| (person, AccountRemoved { username, at: at.to_jiff() }))
            .collect())
    }

    /// The same as [`Vault::owners`], of accounts that were removed.
    pub async fn owners_of_removed(&self) -> Result<Vec<(Uuid, Uuid)>> {
        Ok(sqlx::query_as("select id, person_id from users where removed_at is not null").fetch_all(&self.pool).await?)
    }
}
