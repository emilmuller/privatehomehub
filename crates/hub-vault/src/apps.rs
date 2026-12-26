//! Apps that somebody else made, and the secrets they get in with.

use hub_crypto::secret::{hash_secret, new_password, new_secret, tidy_password};
use hub_live::To;
use hub_protocol::apps::{Allowed, ConnectedApp};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{Result, Vault, VaultError, event};

/// How long an access token works, in seconds. Refresh tokens last until the app is not used for `UNUSED_DAYS`.
const ACCESS_SECONDS: i32 = 60 * 60;
const UNUSED_DAYS: i32 = 180;
/// An answer can get lost on the way, so a refresh token works again for a moment. Later it was copied.
const TRY_AGAIN_SECONDS: i32 = 60;
/// For how long the hub recognises a copied refresh token.
const REMEMBER_DAYS: i32 = 14;

/// An app and the person it works for, as established by a secret.
#[derive(Debug, Clone)]
pub struct AppOfUser {
    pub app_id: Uuid,
    pub user_id: Uuid,
    pub person_id: Uuid,
    pub username: String,
    /// What the app is called.
    pub name: String,
    pub allowed: Allowed,
}

pub struct NewConnection<'a> {
    pub user_id: Uuid,
    pub name: &'a str,
    /// The address of the app's description. Empty for an app with a password.
    pub client_id: Option<&'a str>,
    pub allowed: &'a Allowed,
}

/// What an app gets through OAuth.
pub struct Tokens {
    pub access: String,
    pub access_seconds: i32,
    pub refresh: String,
    pub allowed: Allowed,
}

type Row = (Uuid, String, Option<String>, Json<Allowed>, SqlTimestamp, Option<SqlTimestamp>);
const COLUMNS: &str = "id, name, client_id, allowed, connected_at, last_used_at";

fn shown((id, name, client_id, Json(allowed), connected_at, last_used_at): Row) -> ConnectedApp {
    ConnectedApp {
        id,
        name,
        website: client_id.as_deref().and_then(host).map(str::to_owned),
        allowed,
        connected_at: connected_at.to_jiff(),
        last_used_at: last_used_at.map(|at| at.to_jiff()),
    }
}

/// Client ids were checked to be plain https addresses before they got here.
fn host(client_id: &str) -> Option<&str> {
    client_id.strip_prefix("https://")?.split('/').next()
}

/// The topic for whoever shows connected apps.
const TOPIC: &str = "apps";

impl Vault {
    fn apps_changed(&self, user_id: Uuid) {
        self.live.tell(To::User(user_id), TOPIC);
    }

    /// The apps of one person, the ones used last first.
    pub async fn apps(&self, user_id: Uuid) -> Result<Vec<ConnectedApp>> {
        // An app whose last secret has run out cannot come back, so it is not connected any more.
        sqlx::query(
            "delete from apps where user_id = $1 and not exists (
                 select from app_secrets where app_id = apps.id and (expires_at is null or expires_at > now())
             )",
        )
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "select {COLUMNS} from apps where user_id = $1 order by coalesce(last_used_at, connected_at) desc"
        )))
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(shown).collect())
    }

    /// Connects an app that signs in with a password. Returns the password, which nobody can look up again.
    pub async fn connect_with_password(&self, app: NewConnection<'_>) -> Result<(ConnectedApp, String)> {
        let user_id = app.user_id;
        let mut tx = self.pool.begin().await?;
        let connected = connect(&mut tx, app).await?;
        let password = new_password();
        sqlx::query("insert into app_secrets (secret_hash, app_id, purpose) values ($1, $2, 'password')")
            .bind(hash_secret(&tidy_password(&password)).as_slice())
            .bind(connected.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.apps_changed(user_id);
        Ok((connected, password))
    }

    /// Connects an app that signs in with OAuth.
    pub async fn connect_with_tokens(&self, app: NewConnection<'_>) -> Result<Tokens> {
        let mut tx = self.pool.begin().await?;
        let (user_id, allowed) = (app.user_id, app.allowed.clone());
        let connected = connect(&mut tx, app).await?;
        let tokens = issue(&mut tx, connected.id, allowed).await?;
        tx.commit().await?;
        self.apps_changed(user_id);
        Ok(tokens)
    }

    /// Exchanges a refresh token for new tokens. Empty if it is not valid (any more).
    pub async fn refresh_app(&self, client_id: &str, refresh_token: &str) -> Result<Option<Tokens>> {
        let mut tx = self.pool.begin().await?;
        let hash = hash_secret(refresh_token);
        let found: Option<(Uuid, Uuid, String, Json<Allowed>, bool)> = sqlx::query_as(
            "select a.id, a.user_id, a.name, a.allowed,
                    coalesce(s.replaced_at < now() - make_interval(secs => $3), false) as copied
             from app_secrets s join apps a on a.id = s.app_id
             where s.secret_hash = $1 and s.purpose = 'refresh' and s.expires_at > now() and a.client_id = $2
             for update of a, s",
        )
        .bind(hash.as_slice())
        .bind(client_id)
        .bind(f64::from(TRY_AGAIN_SECONDS))
        .fetch_optional(&mut *tx)
        .await?;
        let Some((app_id, user_id, name, Json(allowed), copied)) = found else { return Ok(None) };
        if copied {
            // Either the app or a thief has the newer one, and nobody can tell which. The person connects it again.
            sqlx::query("delete from apps where id = $1").bind(app_id).execute(&mut *tx).await?;
            event(&mut tx, user_id, "app-token-copied", &name).await?;
            tx.commit().await?;
            self.apps_changed(user_id);
            tracing::warn!("Disconnected {name}, because somebody used an old token of it");
            return Ok(None);
        }
        sqlx::query(
            "update app_secrets set replaced_at = coalesce(replaced_at, now()),
                    expires_at = least(expires_at, now() + make_interval(days => $2))
             where secret_hash = $1",
        )
        .bind(hash.as_slice())
        .bind(REMEMBER_DAYS)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from app_secrets where app_id = $1 and expires_at < now()")
            .bind(app_id)
            .execute(&mut *tx)
            .await?;
        let tokens = issue(&mut tx, app_id, allowed).await?;
        tx.commit().await?;
        Ok(Some(tokens))
    }

    /// Finds the app a password or an access token belongs to and notes that it was used.
    pub async fn app_for_secret(&self, secret: &str) -> Result<Option<AppOfUser>> {
        type Found = (Uuid, Uuid, Uuid, String, String, Json<Allowed>, bool);
        let row: Option<Found> = sqlx::query_as(
            "select a.id, a.user_id, u.person_id, u.username, a.name, a.allowed,
                    coalesce(a.last_used_at > now() - interval '1 minute', false) as used_recently
             from app_secrets s join apps a on a.id = s.app_id join accounts u on u.id = a.user_id
             where (s.secret_hash = $1 and s.purpose = 'access' or s.secret_hash = $2 and s.purpose = 'password')
               and (s.expires_at is null or s.expires_at > now())",
        )
        .bind(hash_secret(secret).as_slice())
        .bind(hash_secret(&tidy_password(secret)).as_slice())
        .fetch_optional(&self.pool)
        .await?;
        let Some((app_id, user_id, person_id, username, name, Json(allowed), used_recently)) = row else {
            return Ok(None);
        };
        if !used_recently {
            sqlx::query("update apps set last_used_at = now() where id = $1").bind(app_id).execute(&self.pool).await?;
            self.apps_changed(user_id);
        }
        Ok(Some(AppOfUser { app_id, user_id, person_id, username, name, allowed }))
    }

    /// Works at once, also for tokens the app already has.
    pub async fn change_app(&self, user_id: Uuid, app_id: Uuid, allowed: &Allowed) -> Result<ConnectedApp> {
        let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "update apps set allowed = $3 where id = $1 and user_id = $2 returning {COLUMNS}"
        )))
        .bind(app_id)
        .bind(user_id)
        .bind(Json(allowed))
        .fetch_optional(&self.pool)
        .await?;
        let app = row.map(shown).ok_or(VaultError::NotFound)?;
        self.apps_changed(user_id);
        Ok(app)
    }

    pub async fn disconnect_app(&self, user_id: Uuid, app_id: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let name: Option<String> = sqlx::query_scalar("delete from apps where id = $1 and user_id = $2 returning name")
            .bind(app_id)
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await?;
        event(&mut tx, user_id, "app-disconnected", &name.ok_or(VaultError::NotFound)?).await?;
        tx.commit().await?;
        self.apps_changed(user_id);
        Ok(())
    }

    /// An app says goodbye with one of its own tokens. Unknown ones are fine, they do not work anyway.
    pub async fn app_leaves(&self, token: &str) -> Result<()> {
        let left: Option<Uuid> = sqlx::query_scalar(
            "delete from apps where id = (
                 select app_id from app_secrets where secret_hash = $1 and purpose in ('access', 'refresh')
             ) returning user_id",
        )
        .bind(hash_secret(token).as_slice())
        .fetch_optional(&self.pool)
        .await?;
        if let Some(user_id) = left {
            self.apps_changed(user_id);
        }
        Ok(())
    }
}

async fn connect(tx: &mut Transaction<'_, Postgres>, app: NewConnection<'_>) -> Result<ConnectedApp> {
    let row: Row = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "insert into apps (user_id, name, client_id, allowed) values ($1, $2, $3, $4) returning {COLUMNS}"
    )))
    .bind(app.user_id)
    .bind(app.name)
    .bind(app.client_id)
    .bind(Json(app.allowed))
    .fetch_one(&mut **tx)
    .await?;
    event(tx, app.user_id, "app-connected", app.name).await?;
    Ok(shown(row))
}

async fn issue(tx: &mut Transaction<'_, Postgres>, app_id: Uuid, allowed: Allowed) -> Result<Tokens> {
    let (access, refresh) = (new_secret(), new_secret());
    sqlx::query(
        "insert into app_secrets (secret_hash, app_id, purpose, expires_at) values
             ($2, $1, 'access', now() + make_interval(secs => $3)),
             ($4, $1, 'refresh', now() + make_interval(days => $5))",
    )
    .bind(app_id)
    .bind(hash_secret(&access).as_slice())
    .bind(f64::from(ACCESS_SECONDS))
    .bind(hash_secret(&refresh).as_slice())
    .bind(UNUSED_DAYS)
    .execute(&mut **tx)
    .await?;
    Ok(Tokens { access, access_seconds: ACCESS_SECONDS, refresh, allowed })
}
