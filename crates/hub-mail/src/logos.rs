//! The logos of the companies that write to somebody, so that they find an email at a glance.
//!
//! The hub looks for each on the website of the company itself, and asks nobody else. A logo makes people trust a mail. So
//! only those get one whose mail provably comes from their site, with nothing that speaks against it, and who are no
//! strangers: the AI has read a mail of theirs and found nothing wrong with it, or they have written before. If two sites
//! have the same picture, it belongs to the one that the person has known for longer.
//!
//! Whose picture it is stays with the person whose mail it is, see [`Party::picture`].

use std::collections::{BTreeMap, HashMap};

use futures::StreamExt;
use hub_logos::{Logo, Print, is_company};
use hub_protocol::mail::{Doubt, Draft, MAIL, Party};
use hub_sites::{name, site_of_mail};
use jiff::{Timestamp, ToSpan};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    Mail, MailError, Reader, Result,
    store::{MailRow, Store},
};

const TOGETHER: usize = 4;
/// How many to look for before the first ones are shown.
const AT_ONCE: usize = 24;
/// When to look again, in days: after a logo was there, after there was none, and after the website did not answer.
const FOUND: i64 = 60;
const NONE: i64 = 14;
const LATER: i64 = 1;
/// Whoever has written so often, for so many days, may have the same logo as another one.
const LONG_KNOWN: (i64, i32) = (5, 30);

/// The logos that are here, by the site they belong to.
pub struct Known(HashMap<String, Uuid>);

impl Known {
    /// Whoever calls this has made sure that they are who they say they are.
    pub fn show(&self, party: &mut Party, is_automatic: bool) {
        let logo = site_of_mail(&party.address).and_then(|site| self.0.get(&site));
        party.picture = logo.copied().filter(|_| is_company(&party.name, &party.address, is_automatic));
    }

    /// The same for whoever sent a mail, if it is really from them.
    pub fn show_sender(&self, from: &mut Party, is_automatic: bool, is_trusted: bool) {
        if is_trusted {
            self.show(from, is_automatic);
        }
    }

    pub fn in_draft(&self, draft: &mut Draft) {
        let content = &mut draft.content;
        self.show_all(content.to.iter_mut().chain(&mut content.cc).chain(&mut content.bcc));
    }

    pub fn show_all<'p>(&self, parties: impl IntoIterator<Item = &'p mut Party>) {
        parties.into_iter().for_each(|party| self.show(party, false));
    }
}

/// Whether a mail is from whom it says, as far as the hub can tell. In SQL it is [`TRUSTED`].
pub fn is_trusted(is_proven: Option<bool>, doubts: &[Doubt], is_vouched: bool) -> bool {
    is_proven == Some(true) && (doubts.is_empty() || is_vouched)
}

/// The same as [`is_trusted`] for a mail `m`.
pub const TRUSTED: &str = "(m.is_proven is true and (m.doubts = '[]' or m.is_vouched))";

impl MailRow {
    /// Shows the logos of whoever wrote it and got it.
    pub fn show_logos(&mut self, logos: &Known) {
        let is_trusted = is_trusted(self.is_proven, &self.doubts, self.is_vouched);
        logos.show_sender(&mut self.sender, self.is_automatic, is_trusted);
        if is_trusted || self.is_mine {
            logos.show_all(self.receivers.iter_mut().chain(self.copied.iter_mut()));
        }
    }
}

#[derive(FromRow)]
struct Sender {
    address: String,
    name: String,
    is_automatic: bool,
}

impl Store {
    pub async fn logos(&self) -> Result<Known> {
        let all = sqlx::query_as("select site, id from logos where id is not null").fetch_all(&self.pool).await?;
        Ok(Known(all.into_iter().collect()))
    }

    async fn logo(&self, id: Uuid) -> Result<Vec<u8>> {
        let picture = sqlx::query_scalar("select picture from logos where id = $1").bind(id);
        picture.fetch_optional(&self.pool).await?.ok_or(MailError::NotFound)
    }

    /// Where the logo of a site came from.
    pub async fn source_of_logo(&self, id: Uuid) -> Result<Option<String>> {
        let source = sqlx::query_scalar("select source from logos where id = $1").bind(id);
        Ok(source.fetch_optional(&self.pool).await?.flatten())
    }

    /// The sites of companies whose logo it is time to look for, those who wrote last first.
    async fn without_logo(&self) -> Result<Vec<String>> {
        let query = format!(
            "select m.sender ->> 'address' as address, (array_agg(m.sender ->> 'name' order by m.at desc))[1] as name,
                 bool_or(m.is_automatic) as is_automatic
             from mails m join threads t on t.id = m.thread join mailboxes b on b.id = m.mailbox
             where not m.is_mine and {TRUSTED} and b.loads_pictures and not t.is_gone and m.at > now() - interval '1 year'
                 and (t.gist is not null or exists (
                     select from acquaintances a where a.address = lower(m.sender ->> 'address')
                     group by a.address having sum(a.heard) >= 3 or sum(a.written) > 0))
             group by 1 order by max(m.at) desc"
        );
        let senders: Vec<Sender> = sqlx::query_as(sqlx::AssertSqlSafe(query)).fetch_all(&self.pool).await?;
        let known: Vec<String> =
            sqlx::query_scalar("select site from logos where look_again_at > now()").fetch_all(&self.pool).await?;
        let mut sites = vec![];
        for sender in senders.iter().filter(|one| is_company(&one.name, &one.address, one.is_automatic)) {
            let Some(site) = site_of_mail(&sender.address) else { continue };
            if !known.contains(&site) && !sites.contains(&site) {
                sites.push(site);
            }
        }
        Ok(sites)
    }

    /// Since when the person has had mail with somebody at a site, and whether that has been for long.
    async fn known_since(&self, site: &str) -> Result<(Timestamp, bool)> {
        let (since, is_long): (Option<SqlTimestamp>, bool) = sqlx::query_as(
            "select min(first_at), coalesce(sum(heard) >= $2 and min(first_at) < now() - make_interval(days => $3), false)
             from acquaintances where split_part(address, '@', 2) = $1
                 or right(split_part(address, '@', 2), length($1) + 1) = '.' || $1",
        )
        .bind(site)
        .bind(LONG_KNOWN.0)
        .bind(LONG_KNOWN.1)
        .fetch_one(&self.pool)
        .await?;
        Ok((since.map_or(Timestamp::MAX, |since| since.to_jiff()), is_long))
    }

    /// Puts a logo aside, or that there is none. Says whether anybody would notice.
    async fn keep_logo(&self, site: &str, found: Option<Logo>, days: i64) -> Result<bool> {
        let mut found = found;
        let mut is_other = false;
        if let Some(logo) = &found {
            let same: Vec<(String, Vec<u8>)> =
                sqlx::query_as("select site, print from logos where id is not null and site <> $1")
                    .bind(site)
                    .fetch_all(&self.pool)
                    .await?;
            // The same company in two countries.
            let mut same = same.into_iter().filter(|(other, _)| name(other) != name(site));
            if let Some((other, _)) = same.find(|(_, print)| Print::from_bytes(print).is_like(&logo.print)) {
                let ((here, is_long), (there, _)) = (self.known_since(site).await?, self.known_since(&other).await?);
                match here < there {
                    true => {
                        let drop =
                            "update logos set id = null, picture = null, print = null, source = null where site = $1";
                        sqlx::query(drop).bind(&other).execute(&self.pool).await?;
                        is_other = true;
                    }
                    false if is_long => {}
                    false => {
                        tracing::info!("{site} has the same logo as {other}, so it is shown without one");
                        found = None;
                    }
                }
            }
        }
        let again = Timestamp::now().checked_add((days * 24).hours()).unwrap_or(Timestamp::MAX);
        let before: Option<Vec<u8>> = sqlx::query_scalar("select picture from logos where site = $1")
            .bind(site)
            .fetch_optional(&self.pool)
            .await?
            .flatten();
        // The one that is here stays, whether it is still there or the website does not answer today.
        if before.is_some() && found.as_ref().is_none_or(|logo| Some(&logo.picture) == before.as_ref()) {
            let query = "update logos set look_again_at = $2 where site = $1";
            sqlx::query(query).bind(site).bind(again.to_sqlx()).execute(&self.pool).await?;
            return Ok(is_other);
        }
        sqlx::query(
            "insert into logos (site, id, picture, print, source, look_again_at) values ($1, $2, $3, $4, $5, $6)
             on conflict (site) do update set id = excluded.id, picture = excluded.picture, print = excluded.print,
                 source = excluded.source, look_again_at = excluded.look_again_at",
        )
        .bind(site)
        .bind(found.as_ref().map(|_| Uuid::new_v4()))
        .bind(found.as_ref().map(|logo| &logo.picture))
        .bind(found.as_ref().map(|logo| logo.print.as_bytes()))
        .bind(found.as_ref().map(|logo| &logo.from))
        .bind(again.to_sqlx())
        .execute(&self.pool)
        .await?;
        Ok(is_other || found.is_some())
    }
}

impl Mail {
    /// The logo of a company that wrote to this person.
    pub async fn logo(&self, reader: Reader, id: Uuid) -> Result<Vec<u8>> {
        self.store(reader.user).await?.logo(id).await
    }

    /// Looks for the logos of new companies while nobody waits for them.
    pub(crate) async fn get_new_logos(&self, user: Uuid) -> Result<()> {
        // Somebody whose mail comes in while this goes on would ask the same websites again.
        let _turn = self.0.looking_for_logos.lock().await;
        let store = self.store(user).await?;
        let mut asked: BTreeMap<String, bool> = BTreeMap::new();
        loop {
            let mut sites = store.without_logo().await?;
            sites.retain(|site| !asked.contains_key(site));
            sites.truncate(AT_ONCE);
            if sites.is_empty() {
                break;
            }
            let logos = self.0.setup.logos.clone();
            let find = |site: String| {
                let logos = logos.clone();
                async move { (logos.find(&site).await, site) }
            };
            let mut found = futures::stream::iter(sites).map(find).buffer_unordered(TOGETHER);
            let mut is_news = false;
            while let Some((logo, site)) = found.next().await {
                asked.insert(site.clone(), matches!(logo, Ok(Some(_))));
                is_news |= match logo {
                    Ok(Some(logo)) => store.keep_logo(&site, Some(logo), FOUND).await?,
                    Ok(None) => store.keep_logo(&site, None, NONE).await?,
                    Err(problem) => {
                        tracing::debug!("The logo of a company did not arrive: {problem}");
                        store.keep_logo(&site, None, LATER).await?
                    }
                };
            }
            if is_news {
                self.0.setup.live.tell(hub_live::To::User(user), MAIL);
            }
        }
        self.has_looked_for_logos(user, &asked);
        Ok(())
    }
}
