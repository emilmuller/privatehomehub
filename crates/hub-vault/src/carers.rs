//! Who decides for whom.
//!
//! Everybody decides for themselves. Those who have no account, such as small children, are looked after by others until
//! they have one: administrators always can, and so can everybody who was named for it.

use std::collections::{HashMap, HashSet};

use hub_live::To;
use uuid::Uuid;

use crate::{Result, Vault, VaultError};

/// The topic for whoever shows people.
const TOPIC: &str = "accounts";

impl Vault {
    /// For whom of these people a user decides.
    pub async fn decides_for(&self, user: Uuid, people: &[Uuid]) -> Result<HashSet<Uuid>> {
        let people = sqlx::query_scalar(
            "select person from unnest($2::uuid[]) person left join accounts on accounts.person_id = person
             where accounts.id = $1 or accounts.id is null and (
                 exists (select from accounts where id = $1 and role in ('owner', 'administrator'))
                 or exists (select from carers where carers.person_id = person and carers.user_id = $1))",
        )
        .bind(user)
        .bind(people)
        .fetch_all(&self.pool)
        .await?;
        Ok(people.into_iter().collect())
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

    /// Names who looks after somebody from now on, instead of whoever did so far. All of them need an account.
    pub async fn look_after(&self, person: Uuid, carers: &[Uuid]) -> Result<()> {
        let carers: HashSet<Uuid> = carers.iter().copied().collect();
        let mut tx = self.pool.begin().await?;
        sqlx::query("delete from carers where person_id = $1").bind(person).execute(&mut *tx).await?;
        let named = sqlx::query(
            "insert into carers (person_id, user_id) select $1, id from accounts
             where person_id = any($2) and not exists (select from accounts where person_id = $1)",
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
