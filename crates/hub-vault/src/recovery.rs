//! Codes with which somebody gets back into their account, and the contacts who can give them one.
//!
//! The person makes a code for themselves in advance, and it works right away. Any other code could have been asked for
//! by somebody else: by a contact, at a computer that was left open, or at the computer of the hub. So it takes hours in
//! which the hub is on, and until then the person hears of it on every device and can deny it.

use hub_crypto::{away::AwayKey, secret::hash_secret};
use hub_live::To;
use hub_protocol::{
    Bytes, LinkPurpose, Role,
    notices::NOTICES,
    recovery::{
        CONTACT_DAYS, ChooseRecoveryContact, GiveRecoveryCode, NewRecoveryCode, ON_HUB_HOURS, RECOVERY, Recovery,
        RecoveryContact, RecoveryDetails, RecoveryFrom, RecoveryRequest, UNPROVEN_HOURS,
    },
};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use crate::{Link, Result, SignedInDevice, Vault, VaultError, event, role_from};

/// A code that had to wait does not work forever after that, because somebody else has it as well.
const WORKS_FOR_HOURS: i32 = 14 * 24;

/// How somebody gets back in with a code.
#[derive(Debug, Clone)]
pub struct WithCode {
    id: Uuid,
    /// Who has given it, as an account and a person.
    pub contact: Option<(Uuid, Uuid)>,
    pub details: RecoveryDetails,
}

#[derive(FromRow)]
struct Code {
    id: Uuid,
    /// The person of the contact.
    contact: Option<Uuid>,
    device: Option<String>,
    wait_hours: i32,
    waited_hours: i32,
    created_at: SqlTimestamp,
}

fn opens_at(wait_hours: i32, waited_hours: i32) -> Option<Timestamp> {
    let left = wait_hours - waited_hours;
    (left > 0).then(|| Timestamp::now() + SignedDuration::from_hours(left.into()))
}

impl Code {
    /// Whether nobody else can have it.
    fn is_kept(&self) -> bool {
        self.wait_hours == 0
    }

    fn request(self) -> RecoveryRequest {
        let from = match (self.contact, self.device) {
            (Some(person), _) => RecoveryFrom::Contact { person },
            (None, Some(name)) => RecoveryFrom::Device { name },
            (None, None) => RecoveryFrom::Hub,
        };
        RecoveryRequest {
            id: self.id,
            from,
            made_at: self.created_at.to_jiff(),
            opens_at: opens_at(self.wait_hours, self.waited_hours),
        }
    }
}

impl Vault {
    pub async fn recovery(&self, me: Uuid) -> Result<Recovery> {
        let codes: Vec<Code> = sqlx::query_as(
            "select c.id, contact.person_id as contact, c.device, c.wait_hours, c.waited_hours, c.created_at
             from recovery_codes c left join accounts contact on contact.id = c.contact
             where c.user_id = $1 order by c.created_at",
        )
        .bind(me)
        .fetch_all(&self.pool)
        .await?;
        let contacts: Vec<(Uuid, i16)> = sqlx::query_as(
            "select accounts.person_id, days from recovery_contacts
             join accounts on accounts.id = contact where user_id = $1 order by accounts.created_at, accounts.id",
        )
        .bind(me)
        .fetch_all(&self.pool)
        .await?;
        let chosen_by: Vec<(Uuid, i16, Vec<u8>)> = sqlx::query_as(
            "select accounts.person_id, days, sealed_share from recovery_contacts
             join accounts on accounts.id = user_id where contact = $1 order by accounts.created_at, accounts.id",
        )
        .bind(me)
        .fetch_all(&self.pool)
        .await?;
        // What this one has given, with the person whose account it is for.
        let mut given: Vec<Code> = sqlx::query_as(
            "select c.id, whose.person_id as contact, c.device, c.wait_hours, c.waited_hours, c.created_at
             from recovery_codes c join accounts whose on whose.id = c.user_id where c.contact = $1",
        )
        .bind(me)
        .fetch_all(&self.pool)
        .await?;
        let (kept, requests): (Vec<_>, Vec<_>) = codes.into_iter().partition(Code::is_kept);
        let requests: Vec<_> = requests.into_iter().map(Code::request).collect();
        let contacts = contacts.into_iter().map(|(person, days)| RecoveryContact {
            person,
            days: days.unsigned_abs(),
            sealed_share: None,
            given: requests.iter().find(|one| one.from == RecoveryFrom::Contact { person }).cloned(),
        });
        let contacts = contacts.collect();
        let chosen_by = chosen_by.into_iter().map(|(person, days, sealed_share)| RecoveryContact {
            person,
            days: days.unsigned_abs(),
            sealed_share: Some(Bytes(sealed_share)),
            given: given
                .iter()
                .position(|code| code.contact == Some(person))
                .map(|index| given.swap_remove(index).request()),
        });
        let chosen_by = chosen_by.collect();
        Ok(Recovery { code: kept.last().map(|code| code.created_at.to_jiff()), requests, contacts, chosen_by })
    }

    /// A code that somebody makes for themselves. If they have just shown that it is them, it works at once and takes the
    /// place of the one they had. Otherwise it may be somebody at their open computer, and the one they had stays.
    pub async fn make_recovery_code(&self, me: &SignedInDevice, new: &NewRecoveryCode) -> Result<Option<Timestamp>> {
        let hours = if me.is_confirmed { 0 } else { i32::from(UNPROVEN_HOURS) };
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "delete from recovery_codes where user_id = $1 and contact is null and (wait_hours = 0) = ($2 = 0)
             and (wait_hours = 0 or device is not null)",
        )
        .bind(me.user_id)
        .bind(hours)
        .execute(&mut *tx)
        .await?;
        let device: Option<String> = match me.is_confirmed {
            true => None,
            false => {
                sqlx::query_scalar("select name from devices where id = $1")
                    .bind(me.device_id)
                    .fetch_optional(&mut *tx)
                    .await?
            }
        };
        sqlx::query(
            "insert into recovery_codes (user_id, secret_hash, endpoint, device, wrapped_account_key, wait_hours)
             values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(me.user_id)
        .bind(hash_secret(&new.proof).as_slice())
        .bind(AwayKey::of_link(&new.proof).name().as_slice())
        .bind(&device)
        .bind(&new.wrapped_account_key.0)
        .bind(hours)
        .execute(&mut *tx)
        .await?;
        event(&mut tx, me.user_id, "recovery code", device.as_deref().unwrap_or_default()).await?;
        tx.commit().await?;
        self.tell_about_recovery([me.user_id]);
        Ok(opens_at(hours, 0))
    }

    /// Somebody can help this person back in from now on. Neither of them can be a child, whose parents do that. Returns
    /// the account of the contact if they were not one before.
    pub async fn choose_recovery_contact(
        &self,
        me: &SignedInDevice,
        person: Uuid,
        chosen: &ChooseRecoveryContact,
    ) -> Result<Option<Uuid>> {
        let days = Some(chosen.days).filter(|days| CONTACT_DAYS.contains(days)).and_then(|days| days.try_into().ok());
        let days: i16 = days.ok_or(VaultError::NotFound)?;
        if me.role == Role::Child {
            return Err(VaultError::StaysChild);
        }
        let mut tx = self.pool.begin().await?;
        let (contact, is_new): (Uuid, bool) = sqlx::query_as(
            "insert into recovery_contacts (user_id, contact, days, sealed_share, wrapped_account_key)
             select $1, id, $3, $4, $5 from accounts where person_id = $2 and id <> $1 and role <> 'child'
             on conflict (user_id, contact) do update set days = excluded.days, sealed_share = excluded.sealed_share,
                 wrapped_account_key = excluded.wrapped_account_key
             returning contact, old.user_id is null",
        )
        .bind(me.user_id)
        .bind(person)
        .bind(days)
        .bind(&chosen.sealed_share.0)
        .bind(&chosen.wrapped_account_key.0)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VaultError::NotFound)?;
        // It would open a share that is no more.
        sqlx::query("delete from recovery_codes where user_id = $1 and contact = $2")
            .bind(me.user_id)
            .bind(contact)
            .execute(&mut *tx)
            .await?;
        event(&mut tx, me.user_id, "recovery contact chosen", &format!("{contact}, {days} days")).await?;
        tx.commit().await?;
        self.tell_about_recovery([me.user_id, contact]);
        Ok(is_new.then_some(contact))
    }

    /// Ends it, whichever of the two wants that. A code that the contact has given goes with it.
    pub async fn remove_recovery_contact(&self, me: Uuid, person: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let (user, contact): (Uuid, Uuid) = sqlx::query_as(
            "delete from recovery_contacts using users other
             where other.person_id = $2 and (user_id, contact) in (($1, other.id), (other.id, $1))
             returning user_id, contact",
        )
        .bind(me)
        .bind(person)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VaultError::NotFound)?;
        sqlx::query("delete from recovery_codes where user_id = $1 and contact = $2")
            .bind(user)
            .bind(contact)
            .execute(&mut *tx)
            .await?;
        event(&mut tx, me, "recovery contact removed", &format!("{contact} of {user}")).await?;
        tx.commit().await?;
        self.tell_about_recovery([user, contact]);
        Ok(())
    }

    /// A contact gives somebody a code. It takes the place of one that they gave before, and the time begins again.
    /// Returns when it works.
    pub async fn give_recovery_code(
        &self,
        me: Uuid,
        person: Uuid,
        given: &GiveRecoveryCode,
    ) -> Result<Option<Timestamp>> {
        let mut tx = self.pool.begin().await?;
        let (user, days, wrapped_account_key): (Uuid, i16, Vec<u8>) = sqlx::query_as(
            "select user_id, days, c.wrapped_account_key from recovery_contacts c join accounts on accounts.id = user_id
             where contact = $1 and accounts.person_id = $2 for update of c",
        )
        .bind(me)
        .bind(person)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VaultError::NotFound)?;
        sqlx::query("delete from recovery_codes where user_id = $1 and contact = $2")
            .bind(user)
            .bind(me)
            .execute(&mut *tx)
            .await?;
        let hours = i32::from(days) * 24;
        sqlx::query(
            "insert into recovery_codes
                 (user_id, secret_hash, endpoint, contact, wrapped_account_key, wrapped_share, wait_hours)
             values ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(user)
        .bind(hash_secret(&given.proof).as_slice())
        .bind(AwayKey::of_link(&given.proof).name().as_slice())
        .bind(me)
        .bind(wrapped_account_key)
        .bind(&given.wrapped_share.0)
        .bind(hours)
        .execute(&mut *tx)
        .await?;
        event(&mut tx, user, "recovery code given", &me.to_string()).await?;
        tx.commit().await?;
        self.tell_about_recovery([user, me]);
        Ok(opens_at(hours, 0))
    }

    /// A code for the owner, made at the computer of the hub. Returns how many hours it takes.
    pub async fn recovery_code_on_hub(&self, user: Uuid, proof: &str) -> Result<u16> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("delete from recovery_codes where user_id = $1 and wrapped_account_key is null")
            .bind(user)
            .execute(&mut *tx)
            .await?;
        sqlx::query("insert into recovery_codes (user_id, secret_hash, endpoint, wait_hours) values ($1, $2, $3, $4)")
            .bind(user)
            .bind(hash_secret(proof).as_slice())
            .bind(AwayKey::of_link(proof).name().as_slice())
            .bind(i32::from(ON_HUB_HOURS))
            .execute(&mut *tx)
            .await?;
        event(&mut tx, user, "recovery code on the hub", "").await?;
        tx.commit().await?;
        Ok(ON_HUB_HOURS)
    }

    /// The person is still there, so nobody needs a code for their account. The contact can take back what they gave, too.
    /// The code that the person keeps for themselves is not one of these.
    pub async fn deny_recovery(&self, me: Uuid, id: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let (user, contact): (Uuid, Option<Uuid>) = sqlx::query_as(
            "delete from recovery_codes where id = $2 and $1 in (user_id, contact) and wait_hours > 0
             returning user_id, contact",
        )
        .bind(me)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VaultError::NotFound)?;
        event(&mut tx, user, "recovery denied", &format!("by {me}")).await?;
        tx.commit().await?;
        self.tell_about_recovery([user].into_iter().chain(contact));
        Ok(())
    }

    /// To be called for every hour in which the hub was on.
    pub async fn count_recovery_hour(&self) -> Result<()> {
        sqlx::query("delete from recovery_codes where wait_hours > 0 and waited_hours >= wait_hours + $1")
            .bind(WORKS_FOR_HOURS)
            .execute(&self.pool)
            .await?;
        let opened: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
            "with counted as (
                 update recovery_codes set waited_hours = waited_hours + 1 where wait_hours > 0
                 returning user_id, contact, waited_hours = wait_hours as opens)
             select user_id, contact from counted where opens",
        )
        .fetch_all(&self.pool)
        .await?;
        for (user, contact) in opened {
            let mut tx = self.pool.begin().await?;
            event(&mut tx, user, "recovery code works", "").await?;
            tx.commit().await?;
            self.tell_about_recovery([user].into_iter().chain(contact));
        }
        Ok(())
    }

    /// The account that a code gets somebody back into, also if it does not work yet.
    pub(crate) async fn link_of_code(&self, proof: &str) -> Result<Link> {
        #[derive(FromRow)]
        struct Row {
            id: Uuid,
            user_id: Uuid,
            person_id: Uuid,
            role: String,
            is_removed: bool,
            contact: Option<Uuid>,
            contact_person: Option<Uuid>,
            wrapped_account_key: Option<Vec<u8>>,
            wrapped_share: Option<Vec<u8>>,
            wait_hours: i32,
            waited_hours: i32,
        }
        let row: Row = sqlx::query_as(
            "select c.id, c.user_id, u.person_id, u.role, u.removed_at is not null as is_removed, c.contact,
                    contact.person_id as contact_person, c.wrapped_account_key, c.wrapped_share, c.wait_hours,
                    c.waited_hours
             from recovery_codes c join users u on u.id = c.user_id left join users contact on contact.id = c.contact
             where c.secret_hash = $1",
        )
        .bind(hash_secret(proof).as_slice())
        .fetch_optional(&self.pool)
        .await?
        .ok_or(VaultError::LinkNotValid)?;
        if row.is_removed {
            return Err(VaultError::Removed);
        }
        let opens_at = opens_at(row.wait_hours, row.waited_hours);
        // What opens the account stays here until then.
        let once_it_works = |bytes: Option<Vec<u8>>| bytes.filter(|_| opens_at.is_none()).map(Bytes);
        let details = RecoveryDetails {
            opens_at,
            wrapped_account_key: once_it_works(row.wrapped_account_key),
            wrapped_share: once_it_works(row.wrapped_share),
        };
        Ok(Link {
            id: row.id,
            purpose: LinkPurpose::Recover,
            user_id: row.user_id,
            person_id: row.person_id,
            role: role_from(&row.role),
            code: Some(WithCode { id: row.id, contact: row.contact.zip(row.contact_person), details }),
        })
    }

    /// Whether somebody who is long at home could still lose everything that is private to them, because nothing but their
    /// password and one device opens it. The parents of a child help it.
    pub async fn has_no_way_back(&self, user: Uuid) -> Result<bool> {
        let has_none = "select role <> 'child' and created_at < now() - interval '1 day'
                 and not exists (select from recovery_codes where user_id = $1 and wait_hours = 0)
                 and not exists (select from recovery_contacts c join accounts on accounts.id = c.contact
                                 where c.user_id = $1)
                 and (select count(*) from passkeys where user_id = $1) < 2
             from accounts where id = $1";
        Ok(sqlx::query_scalar(has_none).bind(user).fetch_optional(&self.pool).await?.unwrap_or(false))
    }

    /// Whoever chose this person as a contact, as accounts and persons.
    pub async fn who_chose_for_recovery(&self, contact: Uuid) -> Result<Vec<(Uuid, Uuid)>> {
        Ok(sqlx::query_as(
            "select accounts.id, person_id from recovery_contacts join accounts on accounts.id = user_id
             where contact = $1",
        )
        .bind(contact)
        .fetch_all(&self.pool)
        .await?)
    }

    pub(crate) fn tell_about_recovery(&self, users: impl IntoIterator<Item = Uuid>) {
        for user in users {
            self.live.tell(To::User(user), RECOVERY);
            self.live.tell(To::User(user), NOTICES);
        }
    }
}

/// Deleting it makes sure that of two people using the code at the same moment only one gets through.
pub(crate) async fn use_up(tx: &mut Transaction<'_, Postgres>, code: &WithCode) -> Result<()> {
    let used = sqlx::query("delete from recovery_codes where id = $1 and waited_hours >= wait_hours")
        .bind(code.id)
        .execute(&mut **tx)
        .await?;
    if used.rows_affected() == 0 { Err(VaultError::LinkNotValid) } else { Ok(()) }
}

/// Whoever knows the password needs no code from somebody else.
pub(crate) async fn forget_requests(tx: &mut Transaction<'_, Postgres>, user: Uuid) -> Result<()> {
    sqlx::query("delete from recovery_codes where user_id = $1 and wait_hours > 0")
        .bind(user)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Leaves nothing of these ways once the account has another account key, because they open the one before.
pub(crate) async fn forget_all(tx: &mut Transaction<'_, Postgres>, user: Uuid) -> Result<()> {
    for ends in [
        "delete from recovery_codes where user_id = $1",
        "delete from recovery_contacts where user_id = $1",
        // Whoever chose them has to do it again, because they cannot open any more what they were given.
        "delete from recovery_codes where contact = $1",
        "delete from recovery_contacts where contact = $1",
    ] {
        sqlx::query(ends).bind(user).execute(&mut **tx).await?;
    }
    Ok(())
}
