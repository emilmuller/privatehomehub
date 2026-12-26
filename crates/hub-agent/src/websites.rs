//! The websites that a person is signed in to in the browser of the AI.
//!
//! They sign in themselves, in a window of the app that shows the page, and the AI gets nothing of it. From then on it can
//! use that website as them, in a browser that is only for this person and this website, see [`hub_browser::Profile`].
//!
//! What the browser remembers lets anybody in who has it. It stays in the books of the person, encrypted with a key of its
//! own. That key is sealed with a secret from the hub's safe, so the database alone opens nothing.
//!
//! Many websites sign people out after a while. The hub remembers how they signed in, except for what only they know, and
//! does those steps for them the next time, see [`WayIn`]. It begins when they say so. Only where the website has asked
//! nothing of them the last time, the hub signs in by itself, see [`Account::sign_in_alone`].

use std::{
    io,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Context;
use data_encoding::BASE64;
use futures::future::BoxFuture;
use hub_browser::{BrowserError, Helps, Keep, Profile, Progress, WayIn};
use hub_crypto::{locker::Locker, secret::random_bytes};
use hub_protocol::ai::{
    AiEvent, Answer, BeginSignIn, ChangeWebsite, Conversation, ConversationKind, SignIn, TheirPart, WaitsFor, Website,
    WebsiteRight,
};
use hub_safe::Safe;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::PgPool;
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{
    account::{Account, lock},
    tools,
};

/// The name of the secret in the safe.
const SECRET: &str = "browser";
/// What the steps of a sign-in are sealed for.
const WAY_IN: &[u8] = b"way in";
/// Somebody who says that they are done right after the hub has seen it is right.
const JUST_NOW: i64 = 60;
/// So long the hub tries to sign in without them.
const LONGEST_ALONE: Duration = Duration::from_secs(45);
const ALL_RIGHTS: [WebsiteRight; 3] = [WebsiteRight::Visit, WebsiteRight::Book, WebsiteRight::Send];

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
    way_in: Option<Vec<u8>>,
    reader: Option<String>,
    /// The keys of what the AI may do there without asking.
    may: Vec<String>,
}

/// What a permission for this is called. `site` is the first one of the website.
pub fn right_key(site: &str, right: WebsiteRight) -> String {
    let right = match right {
        WebsiteRight::Visit => "visit",
        WebsiteRight::Book => "book",
        WebsiteRight::Send => "send",
    };
    format!("{RIGHTS}{site}:{right}")
}

/// How the names of all permissions for websites begin.
const RIGHTS: &str = "site:";

/// The same in words. None if it is a permission for something else.
pub fn about_right(key: &str) -> Option<String> {
    let (site, right) = key.strip_prefix(RIGHTS)?.rsplit_once(':')?;
    let site = hub_sites::readable(site);
    Some(match right {
        "book" => format!("Book, change and cancel appointments on {site}"),
        "send" => format!("Send messages and forms on {site}"),
        _ => format!("Open {site} as you"),
    })
}

/// A website that somebody has signed in to, for using it as them.
pub struct Known {
    pub id: Uuid,
    /// Where they signed in.
    pub address: String,
    pub profile: Profile,
    /// How they do that.
    pub way: Option<WayIn>,
    /// Which AI reads the pages, if not the usual one.
    pub reader: Option<String>,
}

impl Known {
    /// As people read it, such as `example.com`.
    pub fn site(&self) -> String {
        hub_sites::readable(self.name())
    }

    /// The first one of its sites, which stands for all of them.
    pub fn name(&self) -> &str {
        self.profile.sites.first().map(String::as_str).unwrap_or_default()
    }

    /// Whether the hub can sign in without them, as far as anybody knows.
    pub fn goes_alone(&self) -> bool {
        self.way.as_ref().is_some_and(WayIn::goes_without_them)
    }

    /// What there is to say when they have to sign in again.
    pub fn sign_in(&self, why: String) -> SignIn {
        let their_part = match &self.way {
            None => TheirPart::All,
            Some(way) if way.asks_only_for_passkey() => TheirPart::Passkey,
            Some(way) if way.asks() => TheirPart::Secrets,
            Some(_) => TheirPart::Approval,
        };
        let through = self.way.as_ref().map(|way| way.through(&self.profile.sites)).unwrap_or_default();
        SignIn {
            site: self.site(),
            address: self.address.clone(),
            why,
            is_new: false,
            through: through.iter().map(|site| hub_sites::readable(site)).collect(),
            their_part,
            reader: None,
            about: String::new(),
        }
    }
}

impl Row {
    fn permission(&self, right: WebsiteRight) -> String {
        let key = right_key(self.sites.first().map(String::as_str).unwrap_or_default(), right);
        // Nobody is asked for this one but where something from outside is the reason.
        if right == WebsiteRight::Visit { tools::came_in(key) } else { key }
    }

    fn shown(&self) -> Website {
        let may = |right: &WebsiteRight| self.may.contains(&self.permission(*right));
        Website {
            knows_way: self.way_in.is_some(),
            may: ALL_RIGHTS.into_iter().filter(may).collect(),
            reader: self.reader.clone(),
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

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

impl Account {
    /// Those that the person has signed in to.
    pub async fn websites(&self) -> sqlx::Result<Vec<Website>> {
        let rows = "select *, may_there(sites) as may from websites where signed_in_at is not null order by sites[1]";
        let rows: Vec<Row> = sqlx::query_as(rows).fetch_all(&self.books.pool).await?;
        Ok(rows.iter().map(Row::shown).collect())
    }

    async fn website(&self, id: Uuid) -> Result<Row> {
        let row = "select *, may_there(sites) as may from websites where id = $1";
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
        let row = "select *, may_there(sites) as may from websites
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

    /// What there is to know for using a website as this person. None if its key doesn't open any more.
    fn known(&self, row: Row) -> anyhow::Result<Option<Known>> {
        let Some(profile) = self.profile(&row)? else { return Ok(None) };
        let way = row.way_in.as_ref().and_then(|sealed| {
            let steps = Locker::new(&profile.key).open(WAY_IN, sealed).ok()?;
            // From an older hub, perhaps. They only have to do it themselves once more.
            serde_json::from_slice(&Zeroizing::new(steps)).ok()
        });
        Ok(Some(Known { id: row.id, address: row.address, profile, way, reader: row.reader }))
    }

    /// The website on which this person has signed in at an address, if they have.
    pub async fn signed_in_at(&self, address: &str) -> anyhow::Result<Option<Known>> {
        let Some(site) = hub_sites::site(address) else { return Ok(None) };
        let row = self.website_at(&site).await?.filter(|row| row.signed_in_at.is_some());
        row.map(|row| self.known(row)).transpose().map(Option::flatten)
    }

    /// Notes that a conversation uses a website as this person now. From then on, the AI that they chose for the website
    /// goes on with it, see [`Self::chosen_for_websites`].
    pub async fn use_website(&self, website: &Known, talk: &Conversation) -> anyhow::Result<()> {
        if let Some(name) = &website.reader {
            let is_there = self.models().iter().any(|one| one.choice.name == *name);
            anyhow::ensure!(
                is_there,
                "{name}, the AI that was chosen for {}, isn't there any more. Another one can be chosen in Settings > \
                 Assistant > Websites",
                website.site()
            );
        }
        // Whoever has asked a helper reads what it has found.
        let asked_by = talk.parent.filter(|_| talk.kind == ConversationKind::Helper);
        for conversation in std::iter::once(talk.id).chain(asked_by) {
            let visit =
                "insert into website_visits (conversation_id, website_id) values ($1, $2) on conflict do nothing";
            sqlx::query(visit).bind(conversation).bind(website.id).execute(&self.books.pool).await?;
        }
        let used = sqlx::query("update websites set used_at = now() where id = $1").bind(website.id);
        used.execute(&self.books.pool).await?;
        self.emit(AiEvent::WebsitesChanged);
        Ok(())
    }

    /// The AI that goes on with a conversation because it was chosen for a website that was used there.
    pub async fn chosen_for_websites(&self, conversation: Uuid) -> sqlx::Result<Option<String>> {
        let readers = "select w.reader from website_visits v join websites w on w.id = v.website_id
             where v.conversation_id = $1 and w.reader is not null order by w.sites[1]";
        let readers: Vec<String> = sqlx::query_scalar(readers).bind(conversation).fetch_all(&self.books.pool).await?;
        // Whoever wanted one of them to stay at home does not want it anywhere else because of another.
        let at_home = readers.iter().find(|name| self.is_at_home(name)).cloned();
        Ok(at_home.or_else(|| readers.into_iter().next()))
    }

    /// The AI at home that a conversation stays with. Whatever becomes of it, such as something planned for later, stays
    /// with that one as well.
    pub async fn stays_with(&self, talk: &Conversation) -> sqlx::Result<Option<String>> {
        let chosen = self.chosen_for_websites(talk.id).await?.or_else(|| talk.model.clone());
        Ok(chosen.filter(|name| self.is_at_home(name)))
    }

    /// The conversations that must not come up in this one, because an AI outside reads it, and another one at home was
    /// chosen for a website that was used there. If the AI opens one of them on purpose, it is the one at home that goes on.
    pub async fn stays_out_of(&self, talk: &Conversation) -> sqlx::Result<Vec<Uuid>> {
        if self.reads_outside(talk, None).await?.is_none() {
            return Ok(Vec::new());
        }
        let at_home = self.models().into_iter().filter(|one| one.choice.at_home).map(|one| one.choice.name);
        let those = "select distinct v.conversation_id from website_visits v join websites w on w.id = v.website_id
             where w.reader = any($1)";
        sqlx::query_scalar(those).bind(at_home.collect::<Vec<_>>()).fetch_all(&self.books.pool).await
    }

    pub async fn change_website(&self, id: Uuid, change: ChangeWebsite) -> Result<Website> {
        let row = self.website(id).await?;
        if let Some(reader) = &change.reader {
            let reader = Some(reader.as_str()).filter(|name| !name.is_empty());
            if reader.is_some_and(|name| !self.models().iter().any(|one| one.choice.name == name)) {
                return Err(WebsiteError::Page("This AI isn't available".into()));
            }
            let set = sqlx::query("update websites set reader = $2 where id = $1").bind(row.id).bind(reader);
            set.execute(&self.books.pool).await?;
        }
        if let Some(may) = &change.may {
            for right in ALL_RIGHTS {
                let key = row.permission(right);
                if may.contains(&right) {
                    self.allow(&key, None).await?;
                } else {
                    self.disallow(&key).await?;
                }
            }
        }
        if change.forget_way {
            let forget = sqlx::query("update websites set way_in = null where id = $1").bind(id);
            forget.execute(&self.books.pool).await?;
        }
        self.emit(AiEvent::WebsitesChanged);
        Ok(self.website(id).await?.shown())
    }

    /// Opens a page on which the person signs in. It belongs to a conversation with the id of the website, and only they see
    /// it. The hub does the steps that it knows and notices when they are in, unless they want to do it all by hand.
    pub async fn begin_sign_in(self: &Arc<Self>, begin: BeginSignIn) -> Result<Website> {
        let helps = if begin.by_hand { Helps::Not } else { Helps::Along };
        let (website, mut progress) = self.lead_in(begin, helps).await?;
        let (account, id) = (self.clone(), website.id);
        tokio::spawn(async move {
            while progress.changed().await.is_ok() {
                if *progress.borrow_and_update() != Progress::Done {
                    continue;
                }
                if let Err(error) = account.end_sign_in(id).await {
                    tracing::info!("They have to say themselves that they are signed in: {error}");
                }
                return;
            }
        });
        Ok(website)
    }

    async fn lead_in(&self, begin: BeginSignIn, helps: Helps) -> Result<(Website, watch::Receiver<Progress>)> {
        let BeginSignIn { address, call, has_passkeys, .. } = begin;
        let address = complete(&address).ok_or(WebsiteError::NoAddress)?;
        let site = hub_sites::site(&address).ok_or(WebsiteError::NoAddress)?;
        let row = self.website_at(&site).await?;
        let (old, shown) = (row.as_ref().map(|row| row.id), row.as_ref().map(Row::shown));
        let known = row.map(|row| self.known(row)).transpose()?.flatten();
        let (website, known) = match shown.zip(known) {
            Some(known) => known,
            None => {
                // Whatever was there can't be opened by anybody any more.
                if let Some(old) = old {
                    self.forget_website(old).await?;
                }
                let (id, key) = (Uuid::now_v7(), Zeroizing::new(random_bytes::<32>()));
                let new = "insert into websites (id, sites, address, key) values ($1, array[$2], $3, $4)
                     returning *, may_there(sites) as may";
                let sealed = self.hub.seal.locker()?.seal(id.as_bytes(), &*key);
                let new = sqlx::query_as(new).bind(id).bind(&site).bind(&address).bind(sealed);
                let new: Row = new.fetch_one(&self.books.pool).await?;
                (new.shown(), self.known(new)?.ok_or(WebsiteError::NotFound)?)
            }
        };
        // The hub may find out in a moment that they are signed in already.
        match call {
            Some(call) => self.signs_in_for(call, &website, &address).await?,
            None => drop(lock(&self.signing_in).remove(&known.id)),
        }
        let browsers = &self.hub.browsers;
        let progress = {
            let tab = browsers.kept(known.id, &known.profile).await?;
            let mut tab = tab.lock().await;
            tab.set_private(false);
            tab.let_passkeys(has_passkeys).await?;
            tab.go_to(&address).await?;
            tab.set_private(true);
            tab.view().sign_in()
        };
        browsers.lead_in(known.id, known.way, helps).await?;
        Ok((Website { address, ..website }, progress))
    }

    /// Signs in without them, if nothing was left for them to do the last time, such as where Google still knows them. As
    /// soon as the website wants something from them, the hub stops, and they are asked from then on.
    pub async fn sign_in_alone(self: &Arc<Self>, known: &Known) -> anyhow::Result<bool> {
        if !known.goes_alone() || self.hub.browsers.current(known.id).await.is_some() {
            return Ok(false);
        }
        let begin = BeginSignIn { address: known.address.clone(), ..BeginSignIn::default() };
        let (_, mut progress) = self.lead_in(begin, Helps::Alone).await?;
        let is_in = tokio::time::timeout(LONGEST_ALONE, async {
            while progress.changed().await.is_ok() {
                match *progress.borrow_and_update() {
                    Progress::Done => return true,
                    Progress::Theirs | Progress::Waits => return false,
                    Progress::ByHand | Progress::Goes => {}
                }
            }
            false
        });
        if is_in.await.unwrap_or_default() {
            self.end_sign_in(known.id).await?;
            return Ok(true);
        }
        let has_waited = *progress.borrow() == Progress::Waits;
        let waits = match self.hub.browsers.current(known.id).await.filter(|_| has_waited) {
            Some(tab) => tab.lock().await.address().await.ok(),
            None => None,
        };
        self.hub.browsers.close(known.id).await;
        if let Some(way) = known.way.clone() {
            let way = self.sealed_way(&way.needs_them(waits.as_ref().map(|url| url.as_str())), &known.profile.key)?;
            let asks = sqlx::query("update websites set way_in = $2 where id = $1").bind(known.id).bind(way);
            asks.execute(&self.books.pool).await?;
        }
        Ok(false)
    }

    fn sealed_way(&self, way: &WayIn, key: &[u8; 32]) -> anyhow::Result<Vec<u8>> {
        let way = Zeroizing::new(serde_json::to_vec(way).context("the way in can't be written")?);
        Ok(Locker::new(key).seal(WAY_IN, &way))
    }

    /// They are signed in, so the AI can use the website as them from now on. The hub notices that by itself where it knows
    /// the way in, and otherwise they say so.
    pub async fn end_sign_in(self: &Arc<Self>, id: Uuid) -> Result<Website> {
        let row = self.website(id).await?;
        let browsers = &self.hub.browsers;
        let Some(tab) = browsers.current(id).await else {
            // They can be a moment later than the hub.
            let is_done = row.signed_in_at.is_some_and(|at| at.to_jiff().as_second() + JUST_NOW > now());
            return if is_done { Ok(row.shown()) } else { Err(WebsiteError::Closed) };
        };
        let key = self.profile(&row)?.ok_or(WebsiteError::NotFound)?.key;
        let mut sites = row.sites;
        let way = {
            let mut tab = tab.lock().await;
            let way = tab.way_in().await;
            tab.set_private(false);
            // Nothing is lost if it can't be found out. Then the AI stops where the other website begins.
            let other = tab.leads_to(&row.address).await;
            let other = other.inspect_err(|error| tracing::info!("Where a website leads isn't known: {error}"));
            sites.extend(other.ok().flatten().filter(|other| !sites.contains(other)));
            way
        };
        let way = way.map(|way| self.sealed_way(&way, &key)).transpose()?;
        browsers.close(id).await;
        browsers.note(id).await;
        let done = "update websites set sites = $2, signed_in_at = now(), way_in = coalesce($3, way_in) where id = $1
             returning *, may_there(sites) as may";
        let done = sqlx::query_as(done).bind(id).bind(&sites).bind(way);
        let done: Option<Row> = done.fetch_optional(&self.books.pool).await?;
        self.emit(AiEvent::WebsitesChanged);
        let asked = lock(&self.signing_in).remove(&id);
        self.signed_in(&sites, asked).await?;
        Ok(done.ok_or(WebsiteError::NotFound)?.shown())
    }

    /// One sign-in is enough for everything that waits for it. `asked` is the call whose question they said yes to, and
    /// the others that they wanted themselves go on with it. What something from outside is the reason for asks for
    /// itself, because they may not have seen that it waits, but they don't have to sign in for it again.
    async fn signed_in(self: &Arc<Self>, sites: &[String], asked: Option<Uuid>) -> Result<()> {
        let yes = serde_json::to_value(Answer::AllowOnce).context("an answer can't be written")?;
        let names: Vec<String> = sites.iter().map(|site| hub_sites::readable(site)).collect();
        for call in self.books.waiting_sign_ins().await? {
            let (is_asked, wanted) = (Some(call.id) == asked, call.wanted.as_deref().and_then(complete));
            let is_here = match call.site.is_empty() {
                true => wanted.and_then(|address| hub_sites::site(&address)).is_some_and(|site| sites.contains(&site)),
                false => names.contains(&call.site),
            };
            let conversation = match (is_asked || is_here, is_asked || !call.from_outside) {
                (false, _) => None,
                (true, true) => self.books.answer_call(call.id, &yes).await?,
                (true, false) => self.books.ask_anew(call.id).await?,
            };
            if let Some(conversation) = conversation {
                self.nudge(conversation);
            }
        }
        Ok(())
    }

    /// The person does not want to sign in there now, and is not asked again for each thing that waits for it.
    pub async fn stay_out(self: &Arc<Self>, site: &str, answer: &Answer) -> Result<()> {
        let answer = serde_json::to_value(answer).context("an answer can't be written")?;
        for call in self.books.waiting_sign_ins().await?.into_iter().filter(|call| call.site == site) {
            if let Some(conversation) = self.books.answer_call(call.id, &answer).await? {
                self.nudge(conversation);
            }
        }
        Ok(())
    }

    /// The person signs in for this call. If it did not know which website it is about, they have said it now.
    async fn signs_in_for(&self, call: Uuid, website: &Website, address: &str) -> Result<()> {
        lock(&self.signing_in).insert(website.id, call);
        let waits_for = self.books.call(call).await?.and_then(|call| call.waits_for);
        if let Some(WaitsFor::SignIn(sign_in)) = waits_for
            && sign_in.site.is_empty()
        {
            let (site, address) = (website.site.clone(), address.to_owned());
            let waits_for = WaitsFor::SignIn(Box::new(SignIn { site, address, ..*sign_in }));
            self.books.call_waits(call, &waits_for).await?;
        }
        Ok(())
    }

    /// The person has closed the window without signing in. Whatever was there before stays.
    pub async fn cancel_sign_in(&self, id: Uuid) -> Result<()> {
        lock(&self.signing_in).remove(&id);
        if self.website(id).await?.signed_in_at.is_none() {
            return self.forget_website(id).await;
        }
        self.hub.browsers.close(id).await;
        Ok(())
    }

    /// Nobody is signed in there any more, and nothing is left of it.
    pub async fn forget_website(&self, id: Uuid) -> Result<()> {
        let gone = sqlx::query_scalar("delete from websites where id = $1 returning sites").bind(id);
        let gone: Option<Vec<String>> = gone.fetch_optional(&self.books.pool).await?;
        // The browsers of everyone are in one place, so what isn't theirs ends here.
        let sites = gone.ok_or(WebsiteError::NotFound)?;
        self.hub.browsers.forget(id).await;
        let rights = sqlx::query("delete from permissions where key = any(may_there($1))").bind(sites);
        rights.execute(&self.books.pool).await?;
        self.emit(AiEvent::PermissionsChanged);
        self.emit(AiEvent::WebsitesChanged);
        Ok(())
    }

    /// Everything that a browser may have left behind when the hub was switched off at a bad moment.
    pub async fn browser_profiles(&self) -> anyhow::Result<Vec<Profile>> {
        let rows = "select *, may_there(sites) as may from websites";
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
