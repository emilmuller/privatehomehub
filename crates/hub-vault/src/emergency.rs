//! People whom somebody trusts with a copy of what is private to them, for when they cannot be asked any more.
//!
//! It takes both of them: somebody chooses a contact, and the contact requests access. Then hours have to go by in which
//! nobody denies it. Only the hours count in which the hub was on, so that whoever has the hub at home cannot make it
//! faster, and the person hears of it whenever they use an app.

use hub_live::To;
use hub_protocol::{
    Role,
    emergency::{EMERGENCY, EmergencyAccess, EmergencyContact, EmergencyState, WAITING_DAYS},
    notices::NOTICES,
};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::Timestamp as SqlTimestamp;
use uuid::Uuid;

use crate::{Result, SignedInDevice, Vault, VaultError, event};

const HOURS_A_DAY: i32 = 24;

/// The person, the days, the hours that a request has waited, and when the contact made a copy.
type Row = (Uuid, i16, Option<i32>, Option<SqlTimestamp>);

fn contact((person, days, waited, exported_at): Row) -> EmergencyContact {
    let left = |waited: i32| i64::from(i32::from(days) * HOURS_A_DAY - waited);
    let state = match waited.map(left) {
        None => EmergencyState::Off,
        Some(hours) if hours > 0 => {
            EmergencyState::Requested { opens_at: Timestamp::now() + SignedDuration::from_hours(hours) }
        }
        Some(_) => EmergencyState::Open,
    };
    EmergencyContact { person, days: days.unsigned_abs(), state, exported_at: exported_at.map(SqlTimestamp::to_jiff) }
}

impl Vault {
    pub async fn emergency_access(&self, user: Uuid) -> Result<EmergencyAccess> {
        let contacts: Vec<Row> = sqlx::query_as(
            "select accounts.person_id, days, waited_hours, exported_at from emergency_contacts
             join accounts on accounts.id = contact where user_id = $1 order by accounts.created_at, accounts.id",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await?;
        let chosen_by: Vec<Row> = sqlx::query_as(
            "select accounts.person_id, days, waited_hours, exported_at from emergency_contacts
             join accounts on accounts.id = user_id where contact = $1 order by accounts.created_at, accounts.id",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await?;
        Ok(EmergencyAccess {
            contacts: contacts.into_iter().map(contact).collect(),
            chosen_by: chosen_by.into_iter().map(contact).collect(),
        })
    }

    /// Somebody trusts this person from now on, or lets them wait for another time. Not for children, whose parents look
    /// after them, and who cannot look after others.
    pub async fn choose_emergency_contact(&self, me: &SignedInDevice, person: Uuid, days: u16) -> Result<()> {
        let days = i16::try_from(days).ok().filter(|_| WAITING_DAYS.contains(&days)).ok_or(VaultError::NotFound)?;
        if me.role == Role::Child {
            return Err(VaultError::StaysChild);
        }
        let mut tx = self.pool.begin().await?;
        let contact: Uuid = sqlx::query_scalar(
            "insert into emergency_contacts (user_id, contact, days)
             select $1, id, $3 from accounts where person_id = $2 and id <> $1 and role <> 'child'
             on conflict (user_id, contact) do update set days = excluded.days returning contact",
        )
        .bind(me.user_id)
        .bind(person)
        .bind(days)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VaultError::NotFound)?;
        event(&mut tx, me.user_id, "emergency contact chosen", &format!("{contact}, {days} days")).await?;
        tx.commit().await?;
        self.tell_both(me.user_id, contact);
        Ok(())
    }

    pub async fn remove_emergency_contact(&self, me: Uuid, person: Uuid) -> Result<()> {
        let end = "delete from emergency_contacts where user_id = $1
                   and contact in (select id from users where person_id = $2) returning contact";
        self.settle(end, me, person, "emergency contact removed").await
    }

    /// The contact asks for access to what is private to this person. The time begins now.
    pub async fn request_emergency_access(&self, me: Uuid, person: Uuid) -> Result<()> {
        let begin = "update emergency_contacts set waited_hours = coalesce(waited_hours, 0) where contact = $1
                     and user_id = (select id from accounts where person_id = $2) returning user_id";
        self.settle(begin, me, person, "emergency access requested").await
    }

    /// The contact does not need it any more.
    pub async fn cancel_emergency_access(&self, me: Uuid, person: Uuid) -> Result<()> {
        let end = "update emergency_contacts set waited_hours = null where contact = $1
                   and user_id = (select id from accounts where person_id = $2) returning user_id";
        self.settle(end, me, person, "emergency access cancelled").await
    }

    /// The person is there after all. Also ends access that the contact already has.
    pub async fn deny_emergency_access(&self, me: Uuid, person: Uuid) -> Result<()> {
        let end = "update emergency_contacts set waited_hours = null where user_id = $1
                   and contact = (select id from accounts where person_id = $2) returning contact";
        self.settle(end, me, person, "emergency access denied").await
    }

    /// Runs what changes one row and says who the other one is.
    async fn settle(&self, change: &'static str, me: Uuid, person: Uuid, what: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let other: Uuid = sqlx::query_scalar(change)
            .bind(me)
            .bind(person)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(VaultError::NotFound)?;
        event(&mut tx, me, what, &other.to_string()).await?;
        tx.commit().await?;
        self.tell_both(me, other);
        Ok(())
    }

    /// To be called for every hour in which the hub was on.
    pub async fn count_emergency_hour(&self) -> Result<()> {
        let waiting: Vec<(Uuid, Uuid, bool)> = sqlx::query_as(
            "update emergency_contacts set waited_hours = waited_hours + 1
             where waited_hours < days * $1 returning user_id, contact, waited_hours = days * $1",
        )
        .bind(HOURS_A_DAY)
        .fetch_all(&self.pool)
        .await?;
        for (user, contact, is_open) in waiting {
            if is_open {
                let mut tx = self.pool.begin().await?;
                event(&mut tx, user, "emergency access opened", &contact.to_string()).await?;
                tx.commit().await?;
                self.tell_both(user, contact);
            }
        }
        Ok(())
    }

    /// Whom a contact reads for, if they have access. It is the account of that person without a device, and without the
    /// person it belongs to: whatever they share with a group is for the others in that group to share.
    pub async fn in_an_emergency(&self, contact: Uuid, person: Uuid) -> Result<Option<SignedInDevice>> {
        let user: Option<Uuid> = sqlx::query_scalar(
            "select user_id from emergency_contacts join accounts on accounts.id = user_id
             where contact = $1 and accounts.person_id = $2 and waited_hours >= days * $3",
        )
        .bind(contact)
        .bind(person)
        .bind(HOURS_A_DAY)
        .fetch_optional(&self.pool)
        .await?;
        let Some(user) = user else { return Ok(None) };
        self.note_export(user, contact).await?;
        let who = self.without_device(user).await?;
        Ok(who.map(|who| SignedInDevice { person_id: Uuid::nil(), role: Role::Member, ..who }))
    }

    /// Lets the person see that there is a copy. It takes many requests to make one, and the first of them says it.
    async fn note_export(&self, user: Uuid, contact: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let is_new = sqlx::query(
            "update emergency_contacts set exported_at = now() where user_id = $1 and contact = $2
             and (exported_at is null or exported_at < now() - interval '1 hour')",
        )
        .bind(user)
        .bind(contact)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if is_new {
            event(&mut tx, user, "emergency export", &contact.to_string()).await?;
            tx.commit().await?;
            self.tell_both(user, contact);
        }
        Ok(())
    }

    fn tell_both(&self, one: Uuid, other: Uuid) {
        for user in [one, other] {
            self.live.tell(To::User(user), EMERGENCY);
            self.live.tell(To::User(user), NOTICES);
        }
    }
}
