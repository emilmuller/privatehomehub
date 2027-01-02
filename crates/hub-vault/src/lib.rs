//! Accounts, signed-in devices and invitation links.
//!
//! This database is separate from the one with the family's data on purpose. The AI may reorganise that one freely and
//! older versions of it can be brought back, and neither may ever affect who can sign in.

mod apps;
mod away;
mod carers;
mod children;
mod codes;
mod emergency;
mod passkeys;
mod pictures;
mod recovery;
mod removed;

pub use apps::{AppOfUser, NewConnection, Tokens};
pub use away::KnownAddress;
pub use children::{May, SentAlert, Wish};
pub use codes::Code;
pub use passkeys::{FoundPasskey, NewPasskey};
pub use recovery::WithCode;

use hub_crypto::{
    away::AwayKey,
    device::DevicePublicKey,
    secret::{hash_secret, new_secret},
};
use hub_live::{Changed, Live, To};
use hub_protocol::{Account, Device, DeviceKind, LinkPurpose, PasswordState, Role};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

/// Said by whatever signs a device in or out.
pub const DEVICES: &str = "devices";

/// How long a device stays signed in without being used.
const DEVICE_IDLE_DAYS: i32 = 180;
/// The same for a browser. A page that is open says something more often than that.
const BROWSER_IDLE_MINUTES: i32 = 10;
/// Then somebody has to sign in again, however much they use it.
const BROWSER_HOURS: i32 = 12;
/// How long it counts that somebody has shown that it is them.
const CONFIRMED_MINUTES: i32 = 10;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("the link was used, has expired or was replaced")]
    LinkNotValid,
    #[error("the username is taken")]
    UsernameTaken,
    #[error("not found")]
    NotFound,
    #[error("the owner stays the owner")]
    StaysOwner,
    #[error("only the owner can do this")]
    OnlyOwner,
    #[error("the account was removed")]
    Removed,
    #[error("the account was removed a short time ago")]
    RemovedJustNow,
    #[error("somebody has to look after a child")]
    NeedsCarer,
    #[error("the account of a child has no other role")]
    StaysChild,
    /// Whoever manages this child was asked just now, or has not answered yet.
    #[error("the child has to wait for permission")]
    NeedsPermission,
    #[error("the child may not do this")]
    NoPermission,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Migration(#[from] hub_migrations::Error),
}

type Result<T> = std::result::Result<T, VaultError>;

#[derive(Clone)]
pub struct Vault {
    pool: PgPool,
    live: Live,
}

#[derive(Debug, Clone)]
pub struct Hub {
    pub name: String,
    pub claimed: bool,
}

/// A link that is still valid.
#[derive(Debug, Clone)]
pub struct Link {
    id: Uuid,
    pub purpose: LinkPurpose,
    pub user_id: Uuid,
    pub person_id: Uuid,
    pub role: Role,
    /// Set if it is a recovery code, and only the person keeps the account key that it opens.
    pub code: Option<WithCode>,
}

impl Link {
    /// Whether it can be used now, and not only later.
    pub fn works(&self) -> bool {
        self.code.as_ref().is_none_or(|code| code.details.opens_at.is_none())
    }

    /// Whether whoever uses it gets the account key back.
    pub fn has_account_key(&self) -> bool {
        self.code.as_ref().is_some_and(|code| code.details.wrapped_account_key.is_some())
    }
}

pub struct Credentials {
    pub user_id: Uuid,
    pub password_record: Vec<u8>,
    /// Whether it is hard to guess, if an app has said so.
    pub is_strong: Option<bool>,
}

/// A user on a device, as established by a signed request.
#[derive(Debug, Clone)]
pub struct SignedInDevice {
    pub device_id: Uuid,
    pub user_id: Uuid,
    pub person_id: Uuid,
    pub username: String,
    pub role: Role,
    pub key_thumbprint: [u8; 32],
    pub kind: DeviceKind,
    /// Whether they have shown a moment ago that it is still them, and not somebody who found the device open.
    pub is_confirmed: bool,
}

pub struct NewAccount<'a> {
    pub username: &'a str,
    pub password: NewPassword<'a>,
    /// Only used when claiming the hub.
    pub hub_name: Option<&'a str>,
}

#[derive(Clone, Copy)]
pub struct NewPassword<'a> {
    pub record: &'a [u8],
    pub wrapped_account_key: &'a [u8],
    /// Whether it is hard to guess.
    pub is_strong: bool,
}

#[derive(Clone, Copy)]
pub struct NewDevice<'a> {
    pub name: &'a str,
    pub platform: &'a str,
    pub key: &'a DevicePublicKey,
    /// What the network layer calls it when it is not at home.
    pub away: Option<[u8; 32]>,
    pub kind: DeviceKind,
}

/// An account that was removed keeps its username, except for the same person.
const IS_TAKEN: &str =
    "select exists (select from users where username = $1 and (removed_at is null or person_id <> $2))";

impl Vault {
    /// Opens the vault, creating or updating its tables.
    pub async fn open(pool: PgPool, default_hub_name: &str, live: Live) -> Result<Self> {
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        sqlx::query("insert into hub (name) values ($1) on conflict do nothing")
            .bind(default_hub_name)
            .execute(&pool)
            .await?;
        Ok(Self { pool, live })
    }

    /// What tells everybody when something changes.
    pub fn live(&self) -> &Live {
        &self.live
    }

    pub async fn hub(&self) -> Result<Hub> {
        let (name, claimed) =
            sqlx::query_as("select name, claimed_at is not null from hub").fetch_one(&self.pool).await?;
        Ok(Hub { name, claimed })
    }

    pub async fn rename_hub(&self, name: &str) -> Result<()> {
        sqlx::query("update hub set name = $1").bind(name).execute(&self.pool).await?;
        self.live.tell(To::Everyone, "hub");
        Ok(())
    }

    /// Whether the hub may ask a weather service about the area it is in.
    pub async fn weather_allowed(&self) -> Result<bool> {
        Ok(sqlx::query_scalar("select weather from hub").fetch_one(&self.pool).await?)
    }

    pub async fn allow_weather(&self, allowed: bool) -> Result<()> {
        sqlx::query("update hub set weather = $1").bind(allowed).execute(&self.pool).await?;
        Ok(())
    }

    // Links

    /// Creates the link to set up this hub, and makes earlier ones useless. Fails once the hub is set up. `prepared` is the
    /// secret for it if an app has made one already.
    pub async fn claim_link(&self, prepared: Option<String>) -> Result<String> {
        if self.hub().await?.claimed {
            return Err(VaultError::LinkNotValid);
        }
        sqlx::query("delete from links where purpose = 'claim'").execute(&self.pool).await?;
        // Valid for as long as nobody has used it: it never leaves the computer of whoever installs the hub.
        let secret = prepared.unwrap_or_else(new_secret);
        let (user, person, hours) = (Uuid::now_v7(), Uuid::now_v7(), 365 * 24);
        self.keep_link(&secret, LinkPurpose::Claim, user, person, Role::Owner, None, hours).await?;
        Ok(secret)
    }

    /// Creates a link for a person to get an account, and makes earlier ones for that person useless. If an account of
    /// theirs was removed, it stays that way. The account of a child stays with those who look after them, or with whoever
    /// invites them if nobody does.
    pub async fn join_link(&self, person_id: Uuid, is_child: bool, invited_by: Uuid) -> Result<(String, Timestamp)> {
        if self.account_of(person_id).await?.is_some() {
            return Err(VaultError::UsernameTaken);
        }
        sqlx::query("delete from links where person_id = $1").bind(person_id).execute(&self.pool).await?;
        if is_child {
            sqlx::query(
                "insert into carers (person_id, user_id) select $1, $2 where not exists (
                     select from carers join accounts on accounts.id = carers.user_id where carers.person_id = $1)",
            )
            .bind(person_id)
            .bind(invited_by)
            .execute(&self.pool)
            .await?;
            self.live.tell(To::Everyone, "accounts");
        }
        let role = if is_child { Role::Child } else { Role::Member };
        self.create_link(LinkPurpose::Join, Uuid::now_v7(), person_id, role, Some(invited_by), 7 * 24).await
    }

    /// Whose account it is, and what they may do here.
    pub async fn role_of(&self, username: &str) -> Result<Option<(Uuid, Role)>> {
        let found: Option<(Uuid, String)> = sqlx::query_as("select id, role from accounts where username = $1")
            .bind(username)
            .fetch_optional(&self.pool)
            .await?;
        Ok(found.map(|(user, role)| (user, role_from(&role))))
    }

    /// Creates a link to choose a new password for an existing account. `by` is set if somebody else asks for it, who
    /// looks after a child.
    pub async fn recover_link(&self, username: &str, by: Option<Uuid>) -> Result<(String, Timestamp)> {
        let (user_id, person_id, role): (Uuid, Uuid, String) =
            sqlx::query_as("select id, person_id, role from accounts where username = $1")
                .bind(username)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(VaultError::NotFound)?;
        sqlx::query("delete from links where user_id = $1").bind(user_id).execute(&self.pool).await?;
        self.create_link(LinkPurpose::Recover, user_id, person_id, role_from(&role), by, 24).await
    }

    async fn create_link(
        &self,
        purpose: LinkPurpose,
        user_id: Uuid,
        person_id: Uuid,
        role: Role,
        created_by: Option<Uuid>,
        hours: i64,
    ) -> Result<(String, Timestamp)> {
        let secret = new_secret();
        let expires_at = self.keep_link(&secret, purpose, user_id, person_id, role, created_by, hours).await?;
        Ok((secret, expires_at))
    }

    #[expect(clippy::too_many_arguments, reason = "each is a column")]
    async fn keep_link(
        &self,
        secret: &str,
        purpose: LinkPurpose,
        user_id: Uuid,
        person_id: Uuid,
        role: Role,
        created_by: Option<Uuid>,
        hours: i64,
    ) -> Result<Timestamp> {
        let expires_at = Timestamp::now() + SignedDuration::from_hours(hours);
        sqlx::query(
            "insert into links (secret_hash, purpose, user_id, person_id, role, created_by, expires_at, endpoint)
             values ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(hash_secret(secret).as_slice())
        .bind(purpose_text(purpose))
        .bind(user_id)
        .bind(person_id)
        .bind(role_text(role))
        .bind(created_by)
        .bind(expires_at.to_sqlx())
        .bind(AwayKey::of_link(secret).name().as_slice())
        .execute(&self.pool)
        .await?;
        Ok(expires_at)
    }

    /// What a link is for, or a recovery code by what shows that somebody has it.
    pub async fn link(&self, secret: &str) -> Result<Link> {
        let found: Option<(Uuid, String, Uuid, Uuid, String)> = sqlx::query_as(
            "select id, purpose, user_id, person_id, role from links where secret_hash = $1 and expires_at > now()",
        )
        .bind(hash_secret(secret).as_slice())
        .fetch_optional(&self.pool)
        .await?;
        let Some((id, purpose, user_id, person_id, role)) = found else { return self.link_of_code(secret).await };
        let purpose = match purpose.as_str() {
            "claim" => LinkPurpose::Claim,
            "join" => LinkPurpose::Join,
            _ => LinkPurpose::Recover,
        };
        Ok(Link { id, purpose, user_id, person_id, role: role_from(&role), code: None })
    }

    /// The person who made this invitation, if their account is still there.
    pub async fn who_invited(&self, link: &Link) -> Result<Option<Uuid>> {
        let by = "select accounts.person_id from links join accounts on accounts.id = created_by where links.id = $1";
        Ok(sqlx::query_scalar(by).bind(link.id).fetch_optional(&self.pool).await?)
    }

    // Accounts

    /// Uses up a recovery code that opened the account key: replaces the password and signs the device in. Everything else
    /// that opens the account stays, unless the others are to be signed out, as in [`Self::change_password`]. Returns the
    /// new session token.
    pub async fn get_back_in(
        &self,
        link: &Link,
        password: NewPassword<'_>,
        sign_out_others: bool,
        device: NewDevice<'_>,
    ) -> Result<String> {
        let code = link.code.as_ref().filter(|_| link.has_account_key()).ok_or(VaultError::LinkNotValid)?;
        let mut tx = self.pool.begin().await?;
        recovery::use_up(&mut tx, code).await?;
        new_password(&mut tx, link.user_id, password).await?;
        // The same as when somebody who is signed in chooses another password.
        recovery::forget_requests(&mut tx, link.user_id).await?;
        for ends in
            ["delete from links where user_id = $1", "delete from devices where user_id = $1 and kind = 'browser'"]
        {
            sqlx::query(ends).bind(link.user_id).execute(&mut *tx).await?;
        }
        if sign_out_others {
            for others in [
                "delete from devices where user_id = $1 and key_thumbprint <> $2",
                "delete from known_devices where user_id = $1 and key_thumbprint <> $2",
                "delete from codes where user_id = $1 and key_thumbprint <> $2",
            ] {
                let this = device.key.thumbprint();
                sqlx::query(others).bind(link.user_id).bind(this.as_slice()).execute(&mut *tx).await?;
            }
        }
        let token = sign_in(&mut tx, link.user_id, device, true).await?;
        event(&mut tx, link.user_id, "recovered", device.name).await?;
        tx.commit().await?;
        self.tell_about_recovery([link.user_id].into_iter().chain(code.contact.map(|(user, _)| user)));
        Ok(token)
    }

    /// Uses up a link: creates the account or replaces its password, and signs the device in. All or nothing.
    ///
    /// Returns the new session token.
    pub async fn redeem_link(&self, link: &Link, account: NewAccount<'_>, device: NewDevice<'_>) -> Result<String> {
        let mut tx = self.pool.begin().await?;
        // Deleting first makes sure that of two people using the link at the same moment only one gets through.
        let used = sqlx::query(match link.code {
            // From the computer of the hub.
            Some(_) => "delete from recovery_codes where id = $1 and waited_hours >= wait_hours",
            None => "delete from links where id = $1 and expires_at > now()",
        });
        let used = used.bind(link.id).execute(&mut *tx).await?;
        if used.rows_affected() == 0 {
            return Err(VaultError::LinkNotValid);
        }
        if link.purpose == LinkPurpose::Recover {
            new_password(&mut tx, link.user_id, account.password).await?;
            // Whoever had the old password may still be signed in somewhere, or have let an app in.
            sqlx::query("delete from devices where user_id = $1").bind(link.user_id).execute(&mut *tx).await?;
            sqlx::query("delete from known_devices where user_id = $1").bind(link.user_id).execute(&mut *tx).await?;
            sqlx::query("delete from codes where user_id = $1").bind(link.user_id).execute(&mut *tx).await?;
            // They lock an account key that is no more.
            sqlx::query("delete from passkeys where user_id = $1").bind(link.user_id).execute(&mut *tx).await?;
            recovery::forget_all(&mut tx, link.user_id).await?;
            sqlx::query("delete from apps where user_id = $1").bind(link.user_id).execute(&mut *tx).await?;
        } else {
            if sqlx::query_scalar(IS_TAKEN).bind(account.username).bind(link.person_id).fetch_one(&mut *tx).await? {
                return Err(VaultError::UsernameTaken);
            }
            sqlx::query(
                "insert into users (id, person_id, username, role, password_record, wrapped_account_key,
                                    password_is_strong)
                 values ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(link.user_id)
            .bind(link.person_id)
            .bind(account.username)
            .bind(role_text(link.role))
            .bind(account.password.record)
            .bind(account.password.wrapped_account_key)
            .bind(account.password.is_strong)
            .execute(&mut *tx)
            .await
            .map_err(|error| match error.as_database_error().and_then(|e| e.constraint()) {
                Some("accounts_username") => VaultError::UsernameTaken,
                Some("accounts_person") => VaultError::LinkNotValid,
                _ => error.into(),
            })?;
            if link.role != Role::Child {
                // From now on they decide for themselves.
                sqlx::query("delete from carers where person_id = $1").bind(link.person_id).execute(&mut *tx).await?;
            }
        }
        if link.purpose == LinkPurpose::Claim {
            let claimed =
                sqlx::query("update hub set claimed_at = now(), name = coalesce($1, name) where claimed_at is null")
                    .bind(account.hub_name)
                    .execute(&mut *tx)
                    .await?;
            if claimed.rows_affected() == 0 {
                return Err(VaultError::LinkNotValid);
            }
        }
        let token = sign_in(&mut tx, link.user_id, device, true).await?;
        event(&mut tx, link.user_id, purpose_text(link.purpose), device.name).await?;
        tx.commit().await?;
        Ok(token)
    }

    /// Whether this person has to choose another username.
    pub async fn is_username_taken(&self, username: &str, person: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar(IS_TAKEN).bind(username).bind(person).fetch_one(&self.pool).await?)
    }

    /// What proves that somebody knows the password. Also for accounts that were removed: whoever knows it hears what
    /// happened when they sign in.
    pub async fn credentials(&self, username: &str) -> Result<Option<Credentials>> {
        let row: Option<(Uuid, Vec<u8>, Option<bool>)> = sqlx::query_as(
            "select id, password_record, password_is_strong from users where username = $1
             order by removed_at desc nulls first limit 1",
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(user_id, password_record, is_strong)| Credentials { user_id, password_record, is_strong }))
    }

    pub async fn password_state(&self, user_id: Uuid) -> Result<PasswordState> {
        let (changed_at, is_strong): (SqlTimestamp, Option<bool>) =
            sqlx::query_as("select password_changed_at, password_is_strong from accounts where id = $1")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(VaultError::NotFound)?;
        Ok(PasswordState { changed_at: changed_at.to_jiff(), is_strong })
    }

    /// Notes what the app said about the password that somebody has just typed.
    pub async fn password_is_strong(&self, user_id: Uuid, is_strong: bool) -> Result<()> {
        sqlx::query("update users set password_is_strong = $2 where id = $1")
            .bind(user_id)
            .bind(is_strong)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Signs a device in after the password was checked, or something else. `confirms` says whether that was enough to show
    /// who it is, as the password and a passkey are. Returns the session token.
    pub async fn sign_in(&self, user_id: Uuid, device: NewDevice<'_>, confirms: bool) -> Result<String> {
        let mut tx = self.pool.begin().await?;
        let token = sign_in(&mut tx, user_id, device, confirms).await?;
        event(&mut tx, user_id, "sign-in", device.name).await?;
        tx.commit().await?;
        Ok(token)
    }

    /// Another password for whoever uses `by`. The account key stays the same one, and with it everything else that opens
    /// it. Browsers are signed out, because one of them may be the reason. With `sign_out_others`, only this device stays
    /// signed in, as if each of the others was [signed out](Self::sign_out).
    pub async fn change_password(
        &self,
        by: &SignedInDevice,
        code: Option<&WithCode>,
        password: NewPassword<'_>,
        sign_out_others: bool,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        if let Some(code) = code {
            recovery::use_up(&mut tx, code).await?;
        }
        new_password(&mut tx, by.user_id, password).await?;
        sqlx::query("delete from devices where user_id = $1 and kind = 'browser'")
            .bind(by.user_id)
            .execute(&mut *tx)
            .await?;
        // One to choose another password is of no use any more, except to somebody else.
        sqlx::query("delete from links where user_id = $1").bind(by.user_id).execute(&mut *tx).await?;
        recovery::forget_requests(&mut tx, by.user_id).await?;
        if sign_out_others {
            sqlx::query("delete from devices where user_id = $1 and id <> $2")
                .bind(by.user_id)
                .bind(by.device_id)
                .execute(&mut *tx)
                .await?;
            for others in [
                "delete from codes where user_id = $1 and key_thumbprint <> $2",
                "delete from known_devices where user_id = $1 and key_thumbprint <> $2",
            ] {
                sqlx::query(others).bind(by.user_id).bind(by.key_thumbprint.as_slice()).execute(&mut *tx).await?;
            }
        }
        event(&mut tx, by.user_id, "password", if sign_out_others { "signed out others" } else { "" }).await?;
        tx.commit().await?;
        self.tell_about_recovery([by.user_id]);
        Ok(())
    }

    /// Somebody has just shown on this device that it is still them.
    pub async fn confirm(&self, device: &SignedInDevice) -> Result<()> {
        sqlx::query("update devices set confirmed_at = now() where id = $1")
            .bind(device.device_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn wrapped_account_key(&self, user_id: Uuid) -> Result<Vec<u8>> {
        sqlx::query_scalar("select wrapped_account_key from accounts where id = $1")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(VaultError::NotFound)
    }

    pub async fn account_of(&self, person_id: Uuid) -> Result<Option<Account>> {
        let row: Option<(String, String)> = sqlx::query_as("select username, role from accounts where person_id = $1")
            .bind(person_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|(username, role)| Account { username, role: role_from(&role) }))
    }

    /// Every account with the person it belongs to.
    pub async fn accounts(&self) -> Result<Vec<(Uuid, Account)>> {
        let rows: Vec<(Uuid, String, String)> =
            sqlx::query_as("select person_id, username, role from accounts").fetch_all(&self.pool).await?;
        Ok(rows
            .into_iter()
            .map(|(person, username, role)| (person, Account { username, role: role_from(&role) }))
            .collect())
    }

    /// The id of every account and of the person it belongs to.
    pub async fn owners(&self) -> Result<Vec<(Uuid, Uuid)>> {
        Ok(sqlx::query_as("select id, person_id from accounts").fetch_all(&self.pool).await?)
    }

    /// Those who take care of the hub, with the person they are.
    pub async fn in_charge(&self) -> Result<Vec<(Uuid, Uuid)>> {
        let query = "select id, person_id from accounts where role in ('owner', 'administrator')";
        Ok(sqlx::query_as(query).fetch_all(&self.pool).await?)
    }

    /// Makes somebody an administrator, or a member again. A hub always has exactly one owner, so this neither makes one
    /// nor takes it from them. Returns the account if it was something else before.
    pub async fn change_role(&self, by: &SignedInDevice, person_id: Uuid, role: Role) -> Result<Option<Uuid>> {
        match role {
            Role::Owner => return Err(VaultError::StaysOwner),
            Role::Child => return Err(VaultError::StaysChild),
            Role::Administrator | Role::Member => {}
        }
        let mut tx = self.pool.begin().await?;
        let (user, before): (Uuid, String) =
            sqlx::query_as("select id, role from accounts where person_id = $1 for update")
                .bind(person_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(VaultError::NotFound)?;
        match role_from(&before) {
            Role::Owner => return Err(VaultError::StaysOwner),
            Role::Child => return Err(VaultError::StaysChild),
            before if before == role => return Ok(None),
            _ => {}
        }
        sqlx::query("update users set role = $2 where id = $1")
            .bind(user)
            .bind(role_text(role))
            .execute(&mut *tx)
            .await?;
        event(&mut tx, user, "role", &format!("{} by {}", role_text(role), by.username)).await?;
        tx.commit().await?;
        self.live.tell(To::Everyone, "accounts");
        Ok(Some(user))
    }

    // Devices

    /// Finds the device a session token belongs to and notes that it was seen.
    /// Somebody for whom the hub itself does something. There is no device.
    pub async fn without_device(&self, user: Uuid) -> Result<Option<SignedInDevice>> {
        let row: Option<(Uuid, String, String)> =
            sqlx::query_as("select person_id, username, role from accounts where id = $1")
                .bind(user)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|(person_id, username, role)| SignedInDevice {
            device_id: Uuid::nil(),
            user_id: user,
            person_id,
            username,
            role: role_from(&role),
            key_thumbprint: [0; 32],
            kind: DeviceKind::App,
            is_confirmed: false,
        }))
    }

    pub async fn device_for_token(&self, token: &str) -> Result<Option<SignedInDevice>> {
        #[derive(FromRow)]
        struct Row {
            id: Uuid,
            user_id: Uuid,
            person_id: Uuid,
            username: String,
            role: String,
            key_thumbprint: Vec<u8>,
            kind: String,
            seen_recently: bool,
            is_confirmed: bool,
        }
        let row: Option<Row> = sqlx::query_as(
            "select d.id, d.user_id, u.person_id, u.username, u.role, d.key_thumbprint, d.kind,
                    d.last_seen_at > now() - interval '1 minute' as seen_recently,
                    coalesce(d.confirmed_at > now() - make_interval(mins => $5), false) as is_confirmed
             from devices d join accounts u on u.id = d.user_id
             where d.token_hash = $1 and d.last_seen_at > now() - make_interval(days => $2)
               and (d.kind <> 'browser' or (d.last_seen_at > now() - make_interval(mins => $3)
                                            and d.signed_in_at > now() - make_interval(hours => $4)))",
        )
        .bind(hash_secret(token).as_slice())
        .bind(DEVICE_IDLE_DAYS)
        .bind(BROWSER_IDLE_MINUTES)
        .bind(BROWSER_HOURS)
        .bind(CONFIRMED_MINUTES)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        // Once a minute is precise enough and spares the database a write for every request.
        if !row.seen_recently {
            sqlx::query("update devices set last_seen_at = now() where id = $1")
                .bind(row.id)
                .execute(&self.pool)
                .await?;
        }
        Ok(Some(SignedInDevice {
            device_id: row.id,
            user_id: row.user_id,
            person_id: row.person_id,
            username: row.username,
            role: role_from(&row.role),
            key_thumbprint: row.key_thumbprint.try_into().unwrap_or_default(),
            kind: kind_from(&row.kind),
            is_confirmed: row.is_confirmed,
        }))
    }

    /// Whether a device is still signed in. Does not count as using it.
    pub async fn is_signed_in(&self, device_id: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar("select exists (select from devices where id = $1)")
            .bind(device_id)
            .fetch_one(&self.pool)
            .await?)
    }

    /// Returns once this device is signed out, for whoever tells it something all the time.
    pub fn signed_out(&self, user_id: Uuid, device_id: Uuid) -> impl Future<Output = ()> + Send + use<> {
        let (vault, mut news) = (self.clone(), self.live.listen(user_id, None));
        async move {
            loop {
                let is_about_it = match news.next().await {
                    Some(Changed::Everything) => true,
                    Some(Changed::Topics(topics)) => topics.iter().any(|topic| **topic == *DEVICES),
                    // The hub is about to stop.
                    None => return std::future::pending().await,
                };
                if is_about_it && !vault.is_signed_in(device_id).await.unwrap_or(false) {
                    return;
                }
            }
        }
    }

    /// Every device that is signed in, with the account it belongs to.
    pub async fn all_devices(&self) -> Result<Vec<(Uuid, Uuid)>> {
        Ok(sqlx::query_as("select id, user_id from devices").fetch_all(&self.pool).await?)
    }

    pub async fn devices(&self, user_id: Uuid, current: Uuid) -> Result<Vec<Device>> {
        let rows: Vec<(Uuid, String, String, String, SqlTimestamp, SqlTimestamp)> = sqlx::query_as(
            "select id, name, platform, kind, signed_in_at, last_seen_at from devices where user_id = $1
             order by last_seen_at desc",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, name, platform, kind, signed_in_at, last_seen_at)| Device {
                id,
                name,
                platform,
                kind: kind_from(&kind),
                signed_in_at: signed_in_at.to_jiff(),
                last_seen_at: last_seen_at.to_jiff(),
                current: id == current,
            })
            .collect())
    }

    /// Gives one of the devices of this person another name.
    pub async fn rename_device(&self, user_id: Uuid, device_id: Uuid, name: &str) -> Result<()> {
        let renamed = sqlx::query("update devices set name = $3, is_named = true where id = $1 and user_id = $2")
            .bind(device_id)
            .bind(user_id)
            .bind(name)
            .execute(&self.pool)
            .await?;
        if renamed.rows_affected() == 0 { Err(VaultError::NotFound) } else { Ok(()) }
    }

    /// Signs out one of the devices of whoever uses `by`.
    ///
    /// Another one than that may be lost or stolen, so it does not get to the door from outside any more either, and a
    /// browser never comes back. A code that got in there is gone in any case.
    pub async fn sign_out(&self, by: &SignedInDevice, device_id: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let device: Option<(String, Vec<u8>, String)> =
            sqlx::query_as("delete from devices where id = $1 and user_id = $2 returning name, key_thumbprint, kind")
                .bind(device_id)
                .bind(by.user_id)
                .fetch_optional(&mut *tx)
                .await?;
        let (name, key_thumbprint, kind) = device.ok_or(VaultError::NotFound)?;
        codes::forget(&mut tx, by.user_id, &key_thumbprint).await?;
        if device_id != by.device_id || kind_from(&kind) == DeviceKind::Browser {
            sqlx::query("delete from known_devices where user_id = $1 and key_thumbprint = $2")
                .bind(by.user_id)
                .bind(key_thumbprint)
                .execute(&mut *tx)
                .await?;
        }
        event(&mut tx, by.user_id, "sign-out", &name).await?;
        tx.commit().await?;
        Ok(())
    }
}

async fn sign_in(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    device: NewDevice<'_>,
    confirms: bool,
) -> Result<String> {
    // Holds back whoever removes the account right now, so that no device stays behind.
    let removed: bool = sqlx::query_scalar("select removed_at is not null from users where id = $1 for share")
        .bind(user_id)
        .fetch_one(&mut **tx)
        .await?;
    if removed {
        return Err(VaultError::Removed);
    }
    let token = new_secret();
    // A device that signs in again stays the one it was, also in its chats, and the last time it signed in is over.
    let known = sqlx::query(
        "update devices set name = case when is_named then name else $3 end, platform = $4, token_hash = $5, kind = $6,
                signed_in_at = now(), last_seen_at = now(), confirmed_at = case when $7 then now() end
         where user_id = $1 and key_thumbprint = $2",
    )
    .bind(user_id)
    .bind(device.key.thumbprint().as_slice())
    .bind(device.name)
    .bind(device.platform)
    .bind(hash_secret(&token).as_slice())
    .bind(kind_name(device.kind))
    .bind(confirms)
    .execute(&mut **tx)
    .await?;
    if known.rows_affected() == 0 {
        sqlx::query(
            "insert into devices (user_id, name, platform, key_thumbprint, token_hash, kind, confirmed_at)
             values ($1, $2, $3, $4, $5, $6, case when $7 then now() end)",
        )
        .bind(user_id)
        .bind(device.name)
        .bind(device.platform)
        .bind(device.key.thumbprint().as_slice())
        .bind(hash_secret(&token).as_slice())
        .bind(kind_name(device.kind))
        .bind(confirms)
        .execute(&mut **tx)
        .await?;
    }
    if let Some(endpoint) = device.away {
        away::goes_by(tx, user_id, &device.key.thumbprint(), &endpoint).await?;
    }
    codes::came_in(tx, user_id, &device.key.thumbprint()).await?;
    Ok(token)
}

async fn new_password(tx: &mut Transaction<'_, Postgres>, user_id: Uuid, password: NewPassword<'_>) -> Result<()> {
    sqlx::query(
        "update users set password_record = $2, wrapped_account_key = $3, password_is_strong = $4,
                password_changed_at = now()
         where id = $1",
    )
    .bind(user_id)
    .bind(password.record)
    .bind(password.wrapped_account_key)
    .bind(password.is_strong)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn event(tx: &mut Transaction<'_, Postgres>, user_id: Uuid, kind: &str, detail: &str) -> Result<()> {
    sqlx::query("insert into events (user_id, kind, detail) values ($1, $2, $3)")
        .bind(user_id)
        .bind(kind)
        .bind(detail)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

fn role_text(role: Role) -> &'static str {
    match role {
        Role::Owner => "owner",
        Role::Administrator => "administrator",
        Role::Child => "child",
        Role::Member => "member",
    }
}

/// Anything unknown gets the least rights.
fn role_from(text: &str) -> Role {
    match text {
        "owner" => Role::Owner,
        "administrator" => Role::Administrator,
        "child" => Role::Child,
        _ => Role::Member,
    }
}

fn kind_name(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::App => "app",
        DeviceKind::Helper => "helper",
        DeviceKind::Browser => "browser",
    }
}

/// Anything unknown gets the least rights.
fn kind_from(text: &str) -> DeviceKind {
    match text {
        "app" => DeviceKind::App,
        "browser" => DeviceKind::Browser,
        _ => DeviceKind::Helper,
    }
}

fn purpose_text(purpose: LinkPurpose) -> &'static str {
    match purpose {
        LinkPurpose::Claim => "claim",
        LinkPurpose::Join => "join",
        LinkPurpose::Recover => "recover",
    }
}
