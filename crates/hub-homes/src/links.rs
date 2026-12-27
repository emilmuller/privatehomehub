//! Links with which anybody can open something in a browser, without an account and without a hub of their own.
//!
//! There is one link for each thing, whoever made it, and everybody who sees the thing can copy it or turn it off. It
//! ends in a secret, which browsers keep to themselves. The hub works it out from the id of the link and a key of its
//! own, so it can show the link again and the database doesn't have it.
//!
//! What the link leads to is up to `hub-links`, and what somebody sees there to the part of the hub that has the thing.
//! It hears of them as an [`Outsider`], and asks [`Homes::given`] as it does for other homes.

use std::collections::HashSet;

use data_encoding::BASE64URL_NOPAD;
use hub_primitives::derive;
use hub_protocol::{
    Audience, Role,
    homes::{LinkAddress, LinkState, Linked, MakeLink, OpenLink},
};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{AssertSqlSafe, FromRow};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{Homes, HomesError, Result, Shareable, Sharer, sharing::Thing, store::Store};

/// Where the page is that a link leads to, at the address of the hub.
pub const PAGE: &str = "/shared/";

/// In front of the secret.
const VERSION: u8 = 1;
const SALT: &[u8] = b"private home hub, a link, version 1";

const NEEDS_ADDRESS: &str = "Links need a web address for this home";
const NO_ADDRESS: &str = "Links need a web address. An administrator can set one up in Settings > Your home";
const NOT_FOR_CHILDREN: &str = "Ask a parent to create a link";

/// Who asks for something that is shared: another home, or a browser with a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outsider {
    Home(Uuid),
    Link(Uuid),
}

/// What a link opens.
#[derive(Debug, Clone)]
pub struct Opens {
    /// By which [`Outsider::Link`] knows it.
    pub id: Uuid,
    /// Only the hub and whoever has the link have it.
    pub key: Zeroizing<[u8; 32]>,
    pub area: String,
    pub item: String,
    pub name: String,
    /// Who made the link, as people call them.
    pub by: Option<String>,
    pub until: Option<Timestamp>,
}

#[derive(Debug, Clone, FromRow)]
pub(crate) struct LinkRow {
    pub id: Uuid,
    pub area: String,
    pub item: String,
    pub label: String,
    pub by: Uuid,
    #[sqlx(try_from = "String")]
    pub audience: Audience,
    pub since: SqlTimestamp,
    pub until: Option<SqlTimestamp>,
    pub opened: i32,
    pub opened_at: Option<SqlTimestamp>,
}

impl LinkRow {
    fn show(&self, by: Option<Uuid>) -> OpenLink {
        OpenLink {
            id: self.id,
            by,
            since: self.since.to_jiff(),
            until: self.until.map(|until| until.to_jiff()),
            opened: self.opened as u32,
            opened_at: self.opened_at.map(|at| at.to_jiff()),
        }
    }
}

const LINK: &str = "select id, area, item, label, by, audience, since, until, opened, opened_at from links";
/// The others are over.
const WORKS: &str = "gone_at is null and (until is null or until > now())";

impl Store {
    async fn links(&self) -> Result<Vec<LinkRow>> {
        let all = sqlx::query_as(AssertSqlSafe(format!("{LINK} where {WORKS} order by since desc, id")));
        Ok(all.fetch_all(&self.0).await?)
    }

    pub(crate) async fn link_of(&self, area: &str, item: &str) -> Result<Option<LinkRow>> {
        let link = sqlx::query_as(AssertSqlSafe(format!("{LINK} where area = $1 and item = $2 and {WORKS}")));
        Ok(link.bind(area).bind(item).fetch_optional(&self.0).await?)
    }

    pub(crate) async fn link(&self, id: Uuid) -> Result<Option<LinkRow>> {
        let link = sqlx::query_as(AssertSqlSafe(format!("{LINK} where id = $1 and {WORKS}")));
        Ok(link.bind(id).fetch_optional(&self.0).await?)
    }

    async fn link_known_by(&self, known_by: Uuid) -> Result<Option<LinkRow>> {
        let link = sqlx::query_as(AssertSqlSafe(format!("{LINK} where known_by = $1 and {WORKS}")));
        Ok(link.bind(known_by).fetch_optional(&self.0).await?)
    }

    /// Takes the place of one that is over. If there is one that works, that one stays, and the answer is no.
    async fn add_link(&self, known_by: Uuid, link: &LinkRow) -> Result<bool> {
        let mut tx = self.0.begin().await?;
        let over = format!("delete from links where area = $1 and item = $2 and not ({WORKS})");
        sqlx::query(AssertSqlSafe(over)).bind(&link.area).bind(&link.item).execute(&mut *tx).await?;
        let added = sqlx::query(
            "insert into links (id, known_by, area, item, label, by, audience, until)
             values ($1, $2, $3, $4, $5, $6, $7, $8) on conflict (area, item) do nothing",
        )
        .bind(link.id)
        .bind(known_by)
        .bind(&link.area)
        .bind(&link.item)
        .bind(&link.label)
        .bind(link.by)
        .bind(link.audience.to_string())
        .bind(link.until)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(added.rows_affected() > 0)
    }

    async fn set_link_until(&self, id: Uuid, until: Option<Timestamp>) -> Result<bool> {
        let changed = sqlx::query("update links set until = $2 where id = $1 and until is distinct from $2");
        Ok(changed.bind(id).bind(until.map(|until| until.to_sqlx())).execute(&self.0).await?.rows_affected() > 0)
    }

    async fn update_link(&self, id: Uuid, label: &str, audience: Audience) -> Result<bool> {
        let changed = sqlx::query(
            "update links set label = $2, audience = $3 where id = $1 and (label, audience) is distinct from ($2, $3)",
        );
        Ok(changed.bind(id).bind(label).bind(audience.to_string()).execute(&self.0).await?.rows_affected() > 0)
    }

    async fn end_link(&self, id: Uuid, is_gone: bool) -> Result<bool> {
        let end =
            if is_gone { "update links set gone_at = now() where id = $1" } else { "delete from links where id = $1" };
        Ok(sqlx::query(end).bind(id).execute(&self.0).await?.rows_affected() > 0)
    }

    async fn bring_back_links(&self, things: &[Uuid], since: Timestamp) -> Result<Vec<LinkRow>> {
        let back = sqlx::query_as(
            "update links set gone_at = null where item = any($1::uuid[]::text[]) and gone_at >= $2
             returning id, area, item, label, by, audience, since, until, opened, opened_at",
        );
        Ok(back.bind(things).bind(since.to_sqlx()).fetch_all(&self.0).await?)
    }

    /// Those that are over. A thing that was deleted can be restored for a while.
    pub(crate) async fn forget_links(&self) -> Result<bool> {
        let forgotten =
            sqlx::query("delete from links where until < now() or gone_at < now() - make_interval(days => $1)");
        let forgotten = forgotten.bind(hub_home::changes::KEPT as i32).execute(&self.0).await?;
        Ok(forgotten.rows_affected() > 0)
    }

    async fn opened_link(&self, id: Uuid) -> Result<()> {
        let opened = sqlx::query("update links set opened = opened + 1, opened_at = now() where id = $1");
        opened.bind(id).execute(&self.0).await?;
        Ok(())
    }
}

/// What a browser asks for, which anybody may know.
fn known_by(secret: &[u8; 32]) -> Uuid {
    Uuid::from_slice(&derive(SALT, secret, b"id")[..16]).expect("an id has 16 bytes")
}

fn key_of(secret: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    derive(SALT, secret, b"key")
}

fn write(page: &str, secret: &[u8; 32]) -> String {
    let mut bytes = Zeroizing::new(vec![VERSION]);
    bytes.extend_from_slice(secret);
    format!("{page}#{}", BASE64URL_NOPAD.encode(&bytes))
}

impl Homes {
    fn link_secret(&self, id: Uuid) -> Zeroizing<[u8; 32]> {
        derive(SALT, &self.0.secret, &[b"secret ", id.as_bytes().as_slice()].concat())
    }

    /// Whether something has a link, or can have one.
    pub(crate) async fn link_state(
        &self,
        kind: &dyn Shareable,
        sharer: Sharer,
        thing: &Thing,
        item: &str,
    ) -> Result<LinkState> {
        if !kind.opens_in_browsers() || thing.why_not(kind.area()).is_some() {
            return Ok(LinkState::Never);
        }
        if let Some(link) = self.0.store.link_of(kind.area(), item).await? {
            let by = self.sharers().await?.get(&link.by).map(|by| by.person);
            return Ok(LinkState::On(link.show(by)));
        }
        Ok(match self.why_no_link(sharer).await? {
            Some(NEEDS_ADDRESS) => LinkState::Not { why: NEEDS_ADDRESS.into(), can_set_up: true },
            Some(why) => LinkState::Not { why: why.into(), can_set_up: false },
            None => LinkState::Off,
        })
    }

    async fn why_no_link(&self, sharer: Sharer) -> Result<Option<&'static str>> {
        let account = self.0.vault.account_of(sharer.person).await?;
        Ok(match account {
            Some(account) if account.role == Role::Child => Some(NOT_FOR_CHILDREN),
            _ if self.0.address.now().is_some() => None,
            Some(account) if account.role.is_in_charge() => Some(NEEDS_ADDRESS),
            _ => Some(NO_ADDRESS),
        })
    }

    /// Everything that has a link, among it what is only for some of the people at home.
    pub(crate) async fn all_links(&self) -> Result<Vec<(Audience, Uuid, Linked)>> {
        let sharers = self.sharers().await?;
        let links = self.0.store.links().await?.into_iter().map(|row| {
            let link = row.show(sharers.get(&row.by).map(|by| by.person));
            (row.audience, row.by, Linked { area: row.area, item: row.item, label: row.label, link })
        });
        Ok(links.collect())
    }

    /// Everything that has a link, as its area and what it is there.
    pub async fn with_links(&self) -> Result<HashSet<(String, String)>> {
        Ok(self.0.store.links().await?.into_iter().map(|link| (link.area, link.item)).collect())
    }

    /// The link of something, if there is one. For what an [`Extent`](crate::Extent) says about what is around a thing.
    pub(crate) async fn link_to(&self, area: &str, item: &str) -> Result<Option<OpenLink>> {
        let Some(link) = self.0.store.link_of(area, item).await? else { return Ok(None) };
        let by = self.sharers().await?.get(&link.by).map(|by| by.person);
        Ok(Some(link.show(by)))
    }

    /// Makes a link for something, or changes how long the one works that is there. Either way, it says which one it is.
    pub async fn make_link(&self, account: Uuid, area: &str, item: &str, wish: MakeLink) -> Result<LinkAddress> {
        let (kind, sharer) = self.who_shares(account, area).await?;
        let thing = kind.thing(sharer, item).await?.ok_or(HomesError::NotFound)?;
        let refused = |why: &str| Err(HomesError::Refused(why.into()));
        if wish.until.is_some_and(|until| until <= Timestamp::now()) {
            return refused("Choose a date in the future");
        }
        let link = match self.link_state(&*kind, sharer, &thing, item).await? {
            LinkState::Never => return refused("There can't be a link for this"),
            LinkState::Not { why, .. } => return refused(&why),
            LinkState::On(link) => {
                if self.0.store.set_link_until(link.id, wish.until).await? {
                    self.changed();
                }
                return self.address_of(link.id);
            }
            LinkState::Off => LinkRow {
                id: Uuid::new_v4(),
                area: area.into(),
                item: item.into(),
                label: thing.name,
                by: account,
                audience: thing.audience,
                since: Timestamp::now().to_sqlx(),
                until: wish.until.map(|until| until.to_sqlx()),
                opened: 0,
                opened_at: None,
            },
        };
        // If somebody else has just made one, it is that one.
        if self.0.store.add_link(known_by(&self.link_secret(link.id)), &link).await? {
            self.changed();
            self.note_link(&link, true, false).await;
        }
        self.link_address(account, area, item).await
    }

    /// The link itself, for everybody who can see the thing.
    pub async fn link_address(&self, account: Uuid, area: &str, item: &str) -> Result<LinkAddress> {
        self.thing(account, area, item).await?;
        let link = self.0.store.link_of(area, item).await?.ok_or(HomesError::NotFound)?;
        self.address_of(link.id)
    }

    fn address_of(&self, link: Uuid) -> Result<LinkAddress> {
        let page = self.0.address.of(PAGE).ok_or_else(|| HomesError::Refused(NO_ADDRESS.into()))?;
        Ok(LinkAddress { address: write(&page, &self.link_secret(link)) })
    }

    /// Whoever has the link can't open anything with it any more, and a new link for the same thing is another one.
    pub async fn turn_off_link(&self, account: Uuid, area: &str, item: &str) -> Result<()> {
        self.thing(account, area, item).await?;
        if let Some(link) = self.0.store.link_of(area, item).await? {
            self.end_link(&link, false).await?;
        }
        Ok(())
    }

    async fn end_link(&self, link: &LinkRow, is_gone: bool) -> Result<()> {
        if self.0.store.end_link(link.id, is_gone).await? {
            self.changed();
            self.note_link(link, false, is_gone).await;
        }
        Ok(())
    }

    /// The links to something that is gone, whoever made them.
    pub(crate) async fn end_link_of(&self, area: &str, item: &str) -> Result<()> {
        match self.0.store.link_of(area, item).await? {
            Some(link) => self.end_link(&link, true).await,
            None => Ok(()),
        }
    }

    /// See [`Self::share_again`].
    pub(crate) async fn link_again(&self, things: &[Uuid], deleted_at: Timestamp) -> Result<()> {
        for link in self.0.store.bring_back_links(things, deleted_at).await? {
            self.changed();
            self.note_link(&link, true, false).await;
        }
        Ok(())
    }

    /// Keeps the links right that lead to things of this kind.
    pub(crate) async fn look_after_links(&self, kind: &dyn Shareable) -> Result<()> {
        let mut links = self.0.store.links().await?;
        links.retain(|link| link.area == kind.area());
        if links.is_empty() {
            return Ok(());
        }
        let sharers = self.sharers().await?;
        for link in links {
            let thing = match sharers.get(&link.by) {
                Some(by) => kind.thing(*by, &link.item).await?,
                None => None,
            };
            match thing.filter(|thing| thing.why_not(kind.area()).is_none()) {
                Some(thing) => {
                    if self.0.store.update_link(link.id, &thing.name, thing.audience).await? {
                        self.changed();
                    }
                }
                None => self.end_link(&link, true).await?,
            }
        }
        Ok(())
    }

    // For the page

    /// What somebody can open who knows this about a link. Nothing if it doesn't work any more.
    pub async fn opens_with(&self, known: Uuid) -> Result<Option<Opens>> {
        let Some(link) = self.0.store.link_known_by(known).await? else { return Ok(None) };
        let by = match self.sharers().await?.get(&link.by) {
            Some(by) => self.0.home.person(by.person).await?.map(|person| person.name),
            None => return Ok(None),
        };
        let key = key_of(&self.link_secret(link.id));
        let until = link.until.map(|until| until.to_jiff());
        Ok(Some(Opens { id: link.id, key, area: link.area, item: link.item, name: link.label, by, until }))
    }

    /// Somebody has opened the page with this link.
    pub async fn was_opened(&self, link: Uuid) -> Result<()> {
        self.0.store.opened_link(link).await?;
        self.changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_says_nothing_about_the_key_but_to_whoever_has_it() {
        let secret = [7; 32];
        let link = write("https://home.example.org/shared/", &secret);
        let (page, code) = link.split_once('#').unwrap();
        assert_eq!((page, code.len()), ("https://home.example.org/shared/", 44));
        let bytes = BASE64URL_NOPAD.decode(code.as_bytes()).unwrap();
        assert_eq!((bytes[0], &bytes[1..]), (VERSION, &secret[..]));
        // The page works out the same two.
        assert_eq!(known_by(&secret).to_string(), "500ed79a-e5a8-42b8-4f6e-1fbab93c52ba");
        assert_eq!(data_encoding::HEXLOWER.encode(&key_of(&secret)[..8]), "95a4a0f128340686");
    }
}
