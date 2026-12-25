//! The websites that a person is signed in to in the browser of the AI.
//!
//! They sign in themselves, in a window of the app that shows the page, and the AI gets nothing of it. From then on it can
//! use that website as them, in a browser that is only for this person and this website, see [`hub_browser::Profile`].
//!
//! What the browser remembers lets anybody in who has it. It stays in the books of the person, encrypted with a key of its
//! own. That key is sealed with a secret from the hub's safe, so the database alone opens nothing.

use std::{
    io,
    sync::{Arc, Mutex},
};

use anyhow::Context;
use data_encoding::BASE64;
use futures::future::BoxFuture;
use hub_browser::{BrowserError, Keep, Profile};
use hub_crypto::{locker::Locker, secret::random_bytes};
use hub_protocol::ai::{AiEvent, Website};
use hub_safe::Safe;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::PgPool;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::account::{Account, lock};

/// The name of the secret in the safe.
const SECRET: &str = "browser";

#[derive(Debug, thiserror::Error)]
pub enum WebsiteError {
    #[error("Enter the address of a website, such as example.com")]
    NoAddress,
    #[error("This website is no longer in the list")]
    NotFound,
    #[error("The page was closed. Open it again to sign in")]
    Closed,
    /// In words for people.
    #[error("{0}")]
    Page(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl From<BrowserError> for WebsiteError {
    fn from(error: BrowserError) -> Self {
        Self::Page(error.to_string())
    }
}

type Result<T> = std::result::Result<T, WebsiteError>;

/// What seals the keys of all websites, for everybody.
pub struct Seal {
    safe: Safe,
    /// So that two people who begin at the same moment get the same one.
    first: Mutex<()>,
}

impl Seal {
    pub fn new(safe: Safe) -> Self {
        Self { safe, first: Mutex::default() }
    }

    fn locker(&self) -> anyhow::Result<Locker> {
        let _first = lock(&self.first);
        let secret = match self.safe.get(SECRET)? {
            Some(secret) => secret,
            None => {
                let secret = Zeroizing::new(BASE64.encode(&*Zeroizing::new(random_bytes::<32>())));
                self.safe.put(SECRET, &secret)?;
                secret
            }
        };
        let secret = Zeroizing::new(BASE64.decode(secret.as_bytes())?);
        let secret = secret.as_slice().try_into().context("the secret for the browser has the wrong length")?;
        Ok(Locker::new(&Zeroizing::new(secret)))
    }
}

/// Where the data of one website stays while no browser uses it.
struct Shelf {
    pool: PgPool,
    id: Uuid,
}

impl Keep for Shelf {
    fn read(&self) -> BoxFuture<'_, io::Result<Option<Vec<u8>>>> {
        Box::pin(async {
            let kept = sqlx::query_scalar("select kept from websites where id = $1").bind(self.id);
            let kept: Option<Option<Vec<u8>>> = kept.fetch_optional(&self.pool).await.map_err(io::Error::other)?;
            Ok(kept.flatten())
        })
    }

    fn write(&self, encrypted: Vec<u8>) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async {
            let kept = sqlx::query("update websites set kept = $2 where id = $1").bind(self.id).bind(encrypted);
            kept.execute(&self.pool).await.map(drop).map_err(io::Error::other)
        })
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    sites: Vec<String>,
    address: String,
    key: Vec<u8>,
    signed_in_at: Option<SqlTimestamp>,
    used_at: Option<SqlTimestamp>,
}

impl Row {
    fn shown(&self) -> Website {
        Website {
            id: self.id,
            site: hub_sites::readable(self.sites.first().map(String::as_str).unwrap_or_default()),
            address: self.address.clone(),
            signed_in_at: self.signed_in_at.map(SqlTimestamp::to_jiff),
            used_at: self.used_at.map(SqlTimestamp::to_jiff),
        }
    }
}

/// A complete address, also of what people only began to write.
pub fn complete(address: &str) -> Option<String> {
    let address = address.trim();
    let address = if address.contains("://") { address.to_owned() } else { format!("https://{address}") };
    let url = reqwest::Url::parse(&address).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
    let is_a_place = url.host_str().is_some_and(|host| host.contains('.'));
    is_a_place.then(|| url.into())
}

impl Account {
    /// Those that the person has signed in to.
    pub async fn websites(&self) -> sqlx::Result<Vec<Website>> {
        let rows = "select id, sites, address, key, signed_in_at, used_at from websites
             where signed_in_at is not null order by sites[1]";
        let rows: Vec<Row> = sqlx::query_as(rows).fetch_all(&self.books.pool).await?;
        Ok(rows.iter().map(Row::shown).collect())
    }

    async fn website(&self, id: Uuid) -> Result<Row> {
        let row = "select id, sites, address, key, signed_in_at, used_at from websites where id = $1";
        let row = sqlx::query_as(row).bind(id).fetch_optional(&self.books.pool).await?;
        row.ok_or(WebsiteError::NotFound)
    }

    pub async fn is_my_website(&self, id: Uuid) -> sqlx::Result<bool> {
        sqlx::query_scalar("select exists (select from websites where id = $1)")
            .bind(id)
            .fetch_one(&self.books.pool)
            .await
    }

    async fn website_at(&self, site: &str) -> sqlx::Result<Option<Row>> {
        let row = "select id, sites, address, key, signed_in_at, used_at from websites
             where $1 = any(sites) order by sites[1] = $1 desc, created_at limit 1";
        sqlx::query_as(row).bind(site).fetch_optional(&self.books.pool).await
    }

    /// None if the key doesn't open any more, because the hub had to begin a new safe.
    fn profile(&self, row: &Row) -> anyhow::Result<Option<Profile>> {
        let Ok(key) = self.hub.seal.locker()?.open(row.id.as_bytes(), &row.key) else { return Ok(None) };
        let key = Zeroizing::new(Zeroizing::new(key).as_slice().try_into()?);
        let keep = Arc::new(Shelf { pool: self.books.pool.clone(), id: row.id });
        Ok(Some(Profile { id: row.id, sites: row.sites.clone(), key, keep }))
    }

    /// The browser in which this person is signed in at an address, if they are.
    pub async fn signed_in_at(&self, address: &str) -> anyhow::Result<Option<Profile>> {
        let Some(site) = hub_sites::site(address) else { return Ok(None) };
        let row = self.website_at(&site).await?.filter(|row| row.signed_in_at.is_some());
        row.map(|row| self.profile(&row)).transpose().map(Option::flatten)
    }

    /// The same for using it right now.
    pub async fn use_website(&self, address: &str) -> anyhow::Result<Option<Profile>> {
        let profile = self.signed_in_at(address).await?;
        if let Some(profile) = &profile {
            let used = sqlx::query("update websites set used_at = now() where id = $1").bind(profile.id);
            used.execute(&self.books.pool).await?;
            self.emit(AiEvent::WebsitesChanged);
        }
        Ok(profile)
    }

    /// Opens a page on which the person signs in. It belongs to a conversation with the id of the website, and only they see
    /// it.
    pub async fn begin_sign_in(&self, address: &str) -> Result<Website> {
        let address = complete(address).ok_or(WebsiteError::NoAddress)?;
        let site = hub_sites::site(&address).ok_or(WebsiteError::NoAddress)?;
        let mut row = self.website_at(&site).await?;
        let mut profile = row.as_ref().map(|row| self.profile(row)).transpose()?.flatten();
        if profile.is_none() {
            // Whatever was there can't be opened by anybody any more.
            if let Some(old) = row {
                self.forget_website(old.id).await?;
            }
            let (id, key) = (Uuid::now_v7(), Zeroizing::new(random_bytes::<32>()));
            let new = "insert into websites (id, sites, address, key) values ($1, array[$2], $3, $4)
                 returning id, sites, address, key, signed_in_at, used_at";
            let sealed = self.hub.seal.locker()?.seal(id.as_bytes(), &*key);
            let new = sqlx::query_as(new).bind(id).bind(&site).bind(&address).bind(sealed);
            let new: Row = new.fetch_one(&self.books.pool).await?;
            profile = self.profile(&new)?;
            row = Some(new);
        }
        let (row, profile) = row.zip(profile).ok_or(WebsiteError::NotFound)?;
        let tab = self.hub.browsers.kept(row.id, &profile).await?;
        let mut tab = tab.lock().await;
        tab.set_private(false);
        tab.go_to(&address).await?;
        tab.set_private(true);
        Ok(Website { address, ..row.shown() })
    }

    /// The person says that they are done, so the AI can use the website as them from now on.
    pub async fn end_sign_in(&self, id: Uuid) -> Result<Website> {
        let row = self.website(id).await?;
        let browsers = &self.hub.browsers;
        let mut sites = row.sites;
        {
            let tab = browsers.current(id).await.ok_or(WebsiteError::Closed)?;
            let mut tab = tab.lock().await;
            tab.set_private(false);
            // Nothing is lost if it can't be found out. Then the AI stops where the other website begins.
            let other = tab.leads_to(&row.address).await;
            let other = other.inspect_err(|error| tracing::info!("Where a website leads isn't known: {error}"));
            sites.extend(other.ok().flatten().filter(|other| !sites.contains(other)));
        }
        browsers.close(id).await;
        browsers.note(id).await;
        let done = "update websites set sites = $2, signed_in_at = now() where id = $1
             returning id, sites, address, key, signed_in_at, used_at";
        let done: Option<Row> = sqlx::query_as(done).bind(id).bind(sites).fetch_optional(&self.books.pool).await?;
        self.emit(AiEvent::WebsitesChanged);
        Ok(done.ok_or(WebsiteError::NotFound)?.shown())
    }

    /// The person has closed the window without signing in. Whatever was there before stays.
    pub async fn cancel_sign_in(&self, id: Uuid) -> Result<()> {
        if self.website(id).await?.signed_in_at.is_none() {
            return self.forget_website(id).await;
        }
        self.hub.browsers.close(id).await;
        Ok(())
    }

    /// Nobody is signed in there any more, and nothing is left of it.
    pub async fn forget_website(&self, id: Uuid) -> Result<()> {
        let gone = sqlx::query("delete from websites where id = $1").bind(id).execute(&self.books.pool).await?;
        // The browsers of everyone are in one place, so what isn't theirs ends here.
        if gone.rows_affected() == 0 {
            return Err(WebsiteError::NotFound);
        }
        self.hub.browsers.forget(id).await;
        self.emit(AiEvent::WebsitesChanged);
        Ok(())
    }

    /// Everything that a browser may have left behind when the hub was switched off at a bad moment.
    pub async fn browser_profiles(&self) -> anyhow::Result<Vec<Profile>> {
        let rows = "select id, sites, address, key, signed_in_at, used_at from websites";
        let rows: Vec<Row> = sqlx::query_as(rows).fetch_all(&self.books.pool).await?;
        let profiles = rows.iter().filter_map(|row| self.profile(row).transpose());
        profiles.collect()
    }

    /// Ends the browsers of this person, so that everything in them is encrypted.
    pub async fn put_browsers_away(&self) {
        let ids = sqlx::query_scalar("select id from websites").fetch_all(&self.books.pool).await;
        let ids: Vec<Uuid> =
            ids.inspect_err(|error| tracing::error!("Browsers stay open: {error}")).unwrap_or_default();
        futures::future::join_all(ids.into_iter().map(|id| self.hub.browsers.put_away(id))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_write_addresses_as_they_like() {
        assert_eq!(complete(" oda.com ").as_deref(), Some("https://oda.com/"));
        assert_eq!(complete("http://shop.example/cart?a=1").as_deref(), Some("http://shop.example/cart?a=1"));
        for wrong in ["", "oda", "file:///etc/passwd", "javascript:alert(1)", "https://"] {
            assert_eq!(complete(wrong), None, "{wrong}");
        }
    }
}
