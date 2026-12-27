//! The post office for chats.
//!
//! Devices seal letters for each other (`hub-messenger`). The hub gives every letter of a chat a number, so that all
//! devices see the same order, and keeps it until everybody has it. It cannot open any of them. What it decides is
//! only what keeps the post moving: who is in a chat, that a letter is sealed for the newest keys, and that nobody is
//! left out.

mod ai_rooms;
mod between;
mod calls;
mod chats;
mod error;
mod files;
mod forget;
mod guests;
mod now;
mod old_chats;
mod positions;
mod routes;
mod sent;
mod signals;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use hub_guests::Guests;
use hub_home::Home;
use hub_homes::{Chosen, Homes};
use hub_live::{Live, To};
use hub_protocol::{Era, HubKey, chats::*, meet::Guest};
use hub_vault::Vault;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use uuid::Uuid;

pub use ai_rooms::{AiRoom, AiTold, AiWish};
pub use between::between_homes;
pub use error::{MessagesError, Result};
pub use files::Files;
pub use guests::GuestWish;
pub use hub_guests::{RELAYS, SERVERS};
pub use positions::PositionForAi;
pub use routes::router;

/// Letters are kept this long, and longer if somebody has not put them into their own archive yet.
const KEEP_DAYS: i32 = 30;

/// How many letters or archived messages go out at once.
const PAGE: i64 = 200;

/// Cheap to clone.
#[derive(Clone)]
pub struct Messages(Arc<Inner>);

struct Inner {
    pool: PgPool,
    vault: Vault,
    home: Home,
    homes: Homes,
    /// The key of this hub, which is how others know this home.
    key: HubKey,
    era: Era,
    live: Live,
    files: Files,
    positions: positions::Positions,
    signals: signals::Signals,
    between: between::Between,
    calls: hub_relay::Calls,
    far_calls: calls::FarCalls,
    guests: Guests,
    /// Who is at the door of other homes, as each of them said it last.
    far_guests: Mutex<HashMap<Uuid, Vec<Guest>>>,
    /// The page that guests open, if it is not the usual one.
    guest_page: Option<String>,
    renewing_links: tokio::sync::Mutex<()>,
    /// Which chats have a change in their calls. Only [`Messages::work`] listens.
    changed_calls: tokio::sync::Mutex<UnboundedReceiver<Uuid>>,
    /// Which chats have a change among their guests.
    changed_guests: tokio::sync::Mutex<UnboundedReceiver<Uuid>>,
}

/// How people without an account reach this hub.
pub struct ForGuests {
    /// The key by which relays know this hub.
    pub key: [u8; 32],
    /// The relays where they can meet the hub, and the public ones to choose from if it uses those.
    pub relays: Chosen,
    pub public: Vec<String>,
    /// Servers that say how a device looks from outside, as `host:port`.
    pub servers: Vec<String>,
    /// The page they open, if it is not the usual one.
    pub page: Option<String>,
}

/// The device that asks, of this home or another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub address: Address,
    pub device: Uuid,
}

/// Devices and other homes remember up to where they have read something. After a restore the counters would give out the
/// same numbers again and nobody would look there, so in each era they begin higher than ever before: at the time.
async fn begin_era(pool: &PgPool, era: Uuid) -> Result<()> {
    let mut tx = pool.begin().await?;
    let is_new = sqlx::query("insert into eras (id) values ($1) on conflict do nothing").bind(era).execute(&mut *tx);
    if is_new.await?.rows_affected() > 0 {
        sqlx::query(
            "select setval(counter, greatest(nextval(counter), (extract(epoch from clock_timestamp()) * 1000000)::bigint))
             from (values (pg_get_serial_sequence('archive', 'running')), (pg_get_serial_sequence('files', 'running')))
                 as counters (counter)",
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

fn hub_key(bytes: Vec<u8>) -> HubKey {
    // The database only takes keys of the right length.
    HubKey(bytes.try_into().unwrap_or_default())
}

impl Messages {
    pub async fn open(
        pool: PgPool,
        vault: Vault,
        home: Home,
        homes: Homes,
        key: HubKey,
        era: Era,
        live: Live,
        files: Files,
        for_guests: ForGuests,
    ) -> anyhow::Result<Self> {
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        begin_era(&pool, era.id).await?;
        let (changed, changed_calls) = unbounded_channel();
        let calls = hub_relay::Calls::start(changed, None)?;
        let (changed, changed_guests) = unbounded_channel();
        let ForGuests { key: secret, relays: chosen, public, servers, page } = for_guests;
        let guests =
            Guests::start(hub_guests::Setup { secret, chosen, public, servers, calls: calls.clone(), changed });
        Ok(Self(Arc::new(Inner {
            pool,
            vault,
            home,
            homes,
            key,
            era,
            live,
            files,
            positions: Default::default(),
            signals: Default::default(),
            between: Default::default(),
            calls,
            far_calls: Default::default(),
            guests,
            far_guests: Default::default(),
            guest_page: page,
            renewing_links: Default::default(),
            changed_calls: changed_calls.into(),
            changed_guests: changed_guests.into(),
        })))
    }

    /// Keeps up with other homes, throws away what everybody has, and tells people about calls and guests, for as long
    /// as the hub runs.
    pub async fn work(self) {
        tokio::join!(
            self.clone().follow_calls(),
            self.clone().follow_guests(),
            self.clone().follow_homes(),
            self.clone().fetch_files(),
            self.throw_away()
        );
    }

    async fn throw_away(self) {
        let mut hours = tokio::time::interval(Duration::from_secs(60 * 60));
        loop {
            hours.tick().await;
            if let Err(error) = self.sweep().await {
                tracing::error!("Old letters could not be thrown away: {error}");
            }
            if let Err(error) = self.renew_links().await {
                tracing::error!("Guests cannot join with links: {error}");
            }
        }
    }

    async fn sweep(&self) -> Result<()> {
        self.forget_old_positions();
        // Changes of the group are of use for as long as an older letter is still there.
        sqlx::query(
            "with wanted as (
                 select l.chat, min(l.number) as number from letters l
                 where l.at > now() - make_interval(days => $1)
                     or l.kind = 'message' and exists (
                         select from members m where m.chat = l.chat and m.home = $2 and not exists (
                             select from archive a
                             where a.account = m.account and a.chat = l.chat and a.letter = l.id))
                     or exists (select from visitors v where v.chat = l.chat and v.got < l.number)
                 group by l.chat)
             delete from letters l
             where l.at <= now() - make_interval(days => $1)
                 and l.number < coalesce((select number from wanted w where w.chat = l.chat), l.number + 1)",
        )
        .bind(KEEP_DAYS)
        .bind(&self.0.key.0[..])
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }

    /// Somebody who lives here.
    pub fn here(&self, account: Uuid) -> Address {
        Address { home: self.0.key, account }
    }

    // People

    /// Everybody on this hub, then those of other homes who can be found from here, and the AI last.
    pub async fn contacts(&self) -> Result<Vec<Contact>> {
        let rows: Vec<(Vec<u8>, Uuid, Vec<u8>, Vec<u8>, bool)> =
            sqlx::query_as("select home, account, signing, sealing, is_ai from identities")
                .fetch_all(&self.0.pool)
                .await?;
        let home = self.0.vault.hub().await?.name;
        let mut ai = None;
        let mut identities = HashMap::new();
        for (at, account, signing, sealing, is_ai) in rows {
            let address = Address { home: hub_key(at), account };
            let identity = PublicIdentity { signing: signing.into(), sealing: sealing.into() };
            if is_ai {
                ai = Some(Contact {
                    address,
                    home: home.clone(),
                    person: None,
                    name: self.0.home.assistant().await?.name,
                    identity: Some(identity),
                });
            } else {
                identities.insert(address, identity);
            }
        }
        let names: HashMap<Uuid, String> =
            self.0.home.people().await?.into_iter().map(|person| (person.id, person.name)).collect();
        let accounts: HashMap<Uuid, String> =
            self.0.vault.accounts().await?.into_iter().map(|(person, account)| (person, account.username)).collect();
        let mut contacts: Vec<Contact> = self
            .0
            .vault
            .owners()
            .await?
            .into_iter()
            .map(|(account, person)| (self.here(account), person))
            .map(|(address, person)| Contact {
                address,
                home: home.clone(),
                person: Some(person),
                // The home database may have been taken back to before this person was added.
                name: names.get(&person).or(accounts.get(&person)).cloned().unwrap_or_default(),
                identity: identities.remove(&address),
            })
            .collect();
        contacts.sort_by_key(|contact| contact.name.to_lowercase());
        for (at, person) in self.0.homes.people_elsewhere().await? {
            // Children without an account have nobody to write to.
            let Some(account) = person.account else { continue };
            let address = Address { home: at.key, account };
            let identity = identities.remove(&address);
            contacts.push(Contact { address, home: at.name, person: Some(person.id), name: person.name, identity });
        }
        contacts.extend(ai);
        Ok(contacts)
    }

    pub async fn set_identity(&self, account: Uuid, identity: &PublicIdentity, is_ai: bool) -> Result<()> {
        let changed = sqlx::query(
            "insert into identities (account, signing, sealing, is_ai, home) values ($1, $2, $3, $4, $5)
             on conflict (home, account) do update set signing = $2, sealing = $3, since = now()
             where (identities.signing, identities.sealing) is distinct from ($2, $3)",
        )
        .bind(account)
        .bind(&identity.signing.0)
        .bind(&identity.sealing.0)
        .bind(is_ai)
        .bind(&self.0.key.0[..])
        .execute(&self.0.pool)
        .await?;
        if changed.rows_affected() > 0 {
            self.0.live.tell(To::Everyone, CONTACTS);
            for home in self.0.homes.connected() {
                self.0.homes.tell(home.id, CONTACTS);
            }
        }
        Ok(())
    }

    /// Devices of this home that are signed in. The AI is always there.
    async fn devices_in_use(&self) -> Result<HashSet<Uuid>> {
        let mut devices: HashSet<Uuid> =
            self.0.vault.all_devices().await?.into_iter().map(|(device, _)| device).collect();
        let ai: Vec<Uuid> = sqlx::query_scalar(
            "select distinct d.device from devices d join identities i using (home, account) where i.is_ai",
        )
        .fetch_all(&self.0.pool)
        .await?;
        devices.extend(ai);
        Ok(devices)
    }

    // The archive

    /// What the other devices of this person, or somebody who wrote to them, put into the archive after `running`.
    pub async fn archive(&self, me: Sender, running: i64) -> Result<ArchivePage> {
        type Row = (i64, Uuid, Uuid, i64, SqlTimestamp, Vec<u8>, Option<Vec<u8>>);
        let rows: Vec<Row> = sqlx::query_as(
            "select running, chat, letter, number, at, data, key from archive
             where account = $1 and running > $2 and device <> $3 order by running limit $4",
        )
        .bind(me.address.account)
        .bind(running)
        .bind(me.device)
        .bind(PAGE)
        .fetch_all(&self.0.pool)
        .await?;
        let next = rows.last().map_or(running, |row| row.0);
        let more = rows.len() as i64 == PAGE;
        let items = rows.into_iter().map(|(_, chat, letter, number, at, data, key)| Archived {
            chat,
            letter,
            number,
            at: at.to_jiff(),
            data: data.into(),
            key: key.map(Into::into),
        });
        Ok(ArchivePage { era: Some(self.0.era.clone()), items: items.collect(), next, more })
    }

    /// Adds messages this device could open. Its own version replaces a copy from somebody else.
    pub async fn put_away(&self, me: Sender, items: &[Archived]) -> Result<()> {
        let mut tx = self.0.pool.begin().await?;
        chats::hold_archives(&mut tx, vec![me.address.account]).await?;
        let mut new = 0;
        for item in items {
            let put = sqlx::query(
                "insert into archive (account, chat, letter, number, at, data, device)
                 values ($1, $2, $3, $4, $5, $6, $7)
                 on conflict (account, chat, letter) do update set data = excluded.data, key = null
                 where archive.key is not null",
            )
            .bind(me.address.account)
            .bind(item.chat)
            .bind(item.letter)
            .bind(item.number)
            .bind(item.at.to_sqlx())
            .bind(&item.data.0)
            .bind(me.device)
            .execute(&mut *tx)
            .await?;
            new += put.rows_affected();
        }
        tx.commit().await?;
        if new > 0 {
            // Such as a new device, which knows only from the archive what was said before it came.
            self.0.live.tell(To::User(me.address.account), ARCHIVE);
        }
        Ok(())
    }
}
