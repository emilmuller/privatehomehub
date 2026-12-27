//! Who decides for whom.
//!
//! Everybody decides for themselves. Those who have no account, such as small children, are looked after by others:
//! administrators always can, and so can everybody who was named for it. That ends when they get an account of their own.
//! With the account of a child it goes on, and only those who were named decide, until one of them hands it over.

use std::collections::{HashMap, HashSet};

use hub_live::To;
use hub_protocol::Role;
use uuid::Uuid;

use crate::{Result, SignedInDevice, Vault, VaultError, event, role_text};

/// The topic for whoever shows people.
const TOPIC: &str = "accounts";

impl Vault {
    /// For whom of these people a user decides.
    pub async fn decides_for(&self, user: Uuid, people: &[Uuid]) -> Result<HashSet<Uuid>> {
        let people = sqlx::query_scalar(
            // Somebody has to be there for a child, also when the accounts of all its carers were removed.
            "select person from unnest($2::uuid[]) person left join accounts on accounts.person_id = person
             where accounts.id = $1 and accounts.role <> 'child'
                 or (accounts.id is null or accounts.role = 'child') and (
                     exists (select from carers where carers.person_id = person and carers.user_id = $1)
                     or exists (select from accounts where id = $1 and role in ('owner', 'administrator'))
                         and (accounts.id is null or not exists (
                             select from carers join accounts carer on carer.id = carers.user_id
                             where carers.person_id = person)))",
        )
        .bind(user)
        .bind(people)
        .fetch_all(&self.pool)
        .await?;
        Ok(people.into_iter().collect())
    }

    /// Whether a user decides for this account, or uses it.
    pub async fn decides_for_account(&self, user: Uuid, account: Uuid) -> Result<bool> {
        let person: Option<Uuid> = sqlx::query_scalar("select person_id from accounts where id = $1")
            .bind(account)
            .fetch_optional(&self.pool)
            .await?;
        match person {
            Some(person) => Ok(!self.decides_for(user, &[person]).await?.is_empty()),
            None => Ok(false),
        }
    }

    /// The people who look after somebody, by whom they look after.
    pub async fn carers(&self) -> Result<HashMap<Uuid, Vec<Uuid>>> {
        let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "select carers.person_id, accounts.person_id from carers join accounts on accounts.id = carers.user_id
             order by accounts.created_at, accounts.id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut carers: HashMap<_, Vec<_>> = HashMap::new();
        for (person, carer) in rows {
            carers.entry(person).or_default().push(carer);
        }
        Ok(carers)
    }

    /// The accounts that see where this one is signed in: its own, and for a child those who look after it.
    pub async fn who_sees_devices_of(&self, user: Uuid) -> Result<Vec<Uuid>> {
        let users = sqlx::query_scalar(
            "select $1 union select carers.user_id from accounts join carers on carers.person_id = accounts.person_id
             where accounts.id = $1 and accounts.role = 'child'",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await?;
        Ok(users)
    }

    /// Names who looks after somebody from now on, instead of whoever did so far. All of them need an account that is not
    /// a child's, and a child with an account always has somebody.
    pub async fn look_after(&self, person: Uuid, carers: &[Uuid]) -> Result<()> {
        let carers: HashSet<Uuid> = carers.iter().copied().collect();
        let is_child = self.account_of(person).await?.is_some_and(|account| account.role == Role::Child);
        if is_child && carers.is_empty() {
            return Err(VaultError::NeedsCarer);
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("delete from carers where person_id = $1").bind(person).execute(&mut *tx).await?;
        let named = sqlx::query(
            "insert into carers (person_id, user_id) select $1, id from accounts
             where person_id = any($2) and role <> 'child'
                 and not exists (select from accounts where person_id = $1 and role <> 'child')",
        )
        .bind(person)
        .bind(carers.iter().copied().collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        if named.rows_affected() != carers.len() as u64 {
            return Err(VaultError::NotFound);
        }
        tx.commit().await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok(())
    }

    /// Those who look after a child hand its account over: from now on it is like any other, and nobody else decides. A link
    /// for a new password that one of them still has would open it.
    pub async fn hand_over(&self, by: &SignedInDevice, person: Uuid) -> Result<Uuid> {
        let decided = self.deciders(self.child(person).await?).await?;
        let mut tx = self.pool.begin().await?;
        let user: Uuid = sqlx::query_scalar(
            "update users set role = $2 where person_id = $1 and role = $3 and removed_at is null returning id",
        )
        .bind(person)
        .bind(role_text(Role::Member))
        .bind(role_text(Role::Child))
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VaultError::NotFound)?;
        for forget in ["delete from carers where person_id = $1", "delete from links where person_id = $1"] {
            sqlx::query(forget).bind(person).execute(&mut *tx).await?;
        }
        for forget in [
            "delete from child_rules where user_id = $1",
            "delete from child_requests where user_id = $1",
            "delete from child_alerts where user_id = $1",
        ] {
            sqlx::query(forget).bind(user).execute(&mut *tx).await?;
        }
        event(&mut tx, user, "handed-over", &format!("by {}", by.username)).await?;
        tx.commit().await?;
        self.live.tell(To::Everyone, TOPIC);
        // Nothing waits for them any more.
        self.tell_about_permissions(decided.into_iter().chain([user]));
        Ok(user)
    }

    /// Forgets everything about somebody without an account. Links that would have given them one stop working.
    pub async fn forget_person(&self, person: Uuid) -> Result<()> {
        self.has_no_removed_account(person).await?;
        let mut tx = self.pool.begin().await?;
        for forget in [
            "delete from links where person_id = $1 and purpose = 'join'",
            "delete from carers where person_id = $1",
            "delete from pictures where person_id = $1",
        ] {
            sqlx::query(forget).bind(person).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        self.live.tell(To::Everyone, TOPIC);
        Ok(())
    }
}
