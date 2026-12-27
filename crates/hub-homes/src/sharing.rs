//! What one home shows another, whatever kind of thing it is.
//!
//! A part of the hub with things that people can share is [`Shareable`]. It says what a thing is called, who can share it
//! and what others can be allowed to do with it. Everything else is the same for all of them and happens here: the dialog
//! of the app, the list of what a home may see, the one of what it gets, telling the other home when something is new, and
//! taking things back when they are gone or belong to somebody else now.
//!
//! What a thing looks like from the other side is up to the part that knows it. It opens routes with
//! [`crate::between_homes`], and asks [`Homes::given`] in every one of them. Whoever has no hub can get a link instead,
//! see [`crate::links`].

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use futures::future::BoxFuture;
use hub_live::Changed;
use hub_protocol::{
    Audience,
    chats::POSITIONS,
    clean_name,
    homes::{Access, CONTACTS, HOMES, OpenLink, PEOPLE, SharedWith, Sharing, THINGS, WIKI},
    known::is_name,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{FromHome, HomeNews, Homes, HomesError, Outsider, Result, Share, store::ShareRow};

/// What homes tell each other when the list itself is another one.
pub(crate) const SHARED: &str = "shared";

/// While somebody moves things around there is news all the time.
const PAUSE: Duration = Duration::from_millis(400);

/// What one home can make another one remember.
const MOST_THINGS: usize = 5000;

/// Somebody at home who shares something. What they cannot see themselves, they cannot share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sharer {
    pub account: Uuid,
    pub person: Uuid,
}

/// Something that can be shared, as it is right now.
#[derive(Debug, Clone)]
pub struct Thing {
    pub name: String,
    /// One emoji, or the name of an icon.
    pub icon: Option<String>,
    /// What another home can be allowed to do with it, from the least to the most. Nothing if it is not theirs to share,
    /// such as a calendar of yet another home.
    pub ways: Vec<Access>,
    /// Who can see it here. The same people find it in the list of what is shared.
    pub audience: Audience,
    /// Whether whoever asks can change that with [`Shareable::show_to`].
    pub can_move: bool,
    /// Another one whenever something in it is another one. The homes that see it hear of that, as a change of the area.
    pub state: String,
    /// What it is made of, for things that can be made of anything, such as the tables that a page reads. A change of a
    /// topic with one of these names is a change of the thing. And if it shows more than when somebody shared it, the
    /// other homes wait until somebody has agreed to that too, see [`Given::knows`].
    pub shows: Vec<String>,
}

/// A part of the hub with things that people can share with other homes.
pub trait Shareable: Send + Sync + 'static {
    /// Always the same word, because the list of what is shared remembers it. Other homes hear of changes by it too, and
    /// know what kind of thing it is by the [`hub_protocol::homes::Feature`] with that name.
    fn area(&self) -> &'static str;

    /// What this is, if whoever asks can see it. Nothing that is gone or belongs to somebody else now stays shared.
    fn thing<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<Thing>>>;

    /// Lets these people at home see it from now on, and nobody else, with everything that is in it.
    fn show_to<'a>(&'a self, _sharer: Sharer, _item: &'a str, _audience: Audience) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Err(cannot_move()) })
    }

    /// Why whoever asks can't hide it from anyone who sees it now, if that is so. People read it before they choose, so
    /// [`Shareable::show_to`] has to refuse it for the same reason.
    fn why_stays<'a>(&'a self, _sharer: Sharer, _item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        Box::pin(async { Ok(None) })
    }

    /// What something is in, such as the albums of a photo, by area. Whoever sees one of them sees that as well.
    fn around(&self, _sharer: Sharer, _id: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<(String, Uuid)>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Whether anybody can open a thing in a browser once there is a link to it, see [`crate::links`]. Then the page of
    /// `hub-links` has to know how to show it, and the routes that it asks take an [`Outsider`].
    fn opens_in_browsers(&self) -> bool {
        false
    }

    /// Whether things can be another one after a change of this topic, see `hub_live`. Nothing is when somebody moves, and
    /// that happens every few seconds.
    fn concerns(&self, topic: &str) -> bool {
        topic != POSITIONS
    }
}

fn cannot_move() -> HomesError {
    HomesError::Refused("You can't change who sees this".into())
}

/// What somebody from outside may do with something, and on whose behalf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    pub access: Access,
    pub by: Sharer,
    /// [`Thing::shows`] at the moment when it was shared.
    pub shows: Vec<String>,
}

impl Given {
    /// Whether whoever shared it knew that it shows all of this, and could agree to it.
    pub fn knows(&self, shows: &[String]) -> bool {
        is_known(&self.shows, shows) && !stays_here(shows)
    }
}

/// How far something reaches, whatever part of the hub keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extent {
    /// Under which area people share the thing itself. `None` if they cannot.
    pub itself: Option<(&'static str, Sharing)>,
    /// What it is in and those who see it there, such as its calendar. The name is empty for what nobody can share by
    /// itself.
    pub around: Vec<Around>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Around {
    pub area: String,
    pub id: Uuid,
    pub name: String,
    pub with: Vec<SharedWith>,
    pub link: Option<OpenLink>,
}

/// What nobody can share with another home, whatever shows it: what was added about people and organizations.
/// Whoever wants to tell somebody there has to do it themselves. Nothing but this is in these tables, see
/// `hub_home::columns`.
const STAYS_HERE: &[&str] = &["people_details", "organizations_details"];

/// Whether something with these [`Thing::shows`] has to stay in this home.
pub fn stays_here(shows: &[String]) -> bool {
    shows.iter().any(|one| STAYS_HERE.contains(&one.as_str()))
}

impl Thing {
    /// Why no other home can see it, if that is so.
    pub(crate) fn why_not(&self, area: &str) -> Option<&'static str> {
        match self.ways.is_empty() {
            true if [CONTACTS, THINGS, WIKI].contains(&area) => Some("This can only be shared with people at home"),
            _ if stays_here(&self.shows) => {
                Some("Details about people and organizations can't be shared with other homes")
            }
            true => Some("Only the home it belongs to can share this"),
            false => None,
        }
    }
}

fn is_known(known: &[String], shows: &[String]) -> bool {
    shows.iter().all(|one| known.contains(one))
}

/// Something that a connected home may see.
#[derive(Debug, Clone)]
pub struct Shared {
    pub home: FromHome,
    pub item: String,
    pub given: Given,
}

/// Something that another home shares with this one.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Got {
    /// What it is called here, wherever a part of the hub keeps something of it.
    pub id: Uuid,
    pub home: Uuid,
    pub area: String,
    /// What it is called there.
    pub item: String,
    pub name: String,
    pub icon: Option<String>,
    #[sqlx(try_from = "String")]
    pub access: Granted,
    pub by: Option<Uuid>,
    pub since: jiff_sqlx::Timestamp,
    pub hidden: bool,
}

impl Got {
    pub fn access(&self) -> Access {
        self.access.0
    }
}

/// [`Access`] as the database writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Granted(pub Access);

impl Granted {
    pub(crate) fn word(self) -> &'static str {
        match self.0 {
            Access::Busy => "busy",
            Access::Read => "read",
            Access::Edit => "edit",
        }
    }
}

impl TryFrom<String> for Granted {
    type Error = &'static str;

    fn try_from(word: String) -> Result<Self, &'static str> {
        let all = [Access::Busy, Access::Read, Access::Edit].map(Self);
        all.into_iter().find(|access| access.word() == word).ok_or("nobody can be allowed to do this")
    }
}

/// One line of the list that a home gets of everything it may see here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Gift {
    pub area: String,
    pub item: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    /// Only for the screen. What it really allows is decided there, whenever somebody asks.
    #[serde(default = "read")]
    pub access: Access,
    #[serde(default)]
    pub by: Option<Uuid>,
    pub since: Timestamp,
}

fn read() -> Access {
    Access::Read
}

impl Gift {
    /// Nothing from another home is believed without a look at it. What it is can be something that this hub does not know.
    /// Then people hear that it is there.
    fn checked(mut self) -> Option<Self> {
        self.name = clean_name(&self.name).unwrap_or_else(|_| "Shared".into());
        self.icon = self.icon.filter(|icon| !icon.is_empty() && icon.len() <= 64);
        (is_name(&self.area) && (1..=200).contains(&self.item.len())).then_some(self)
    }
}

impl Homes {
    /// Everything that people can share. Until this is said, nothing is, and nothing is taken back either.
    pub fn offers(&self, all: Vec<Arc<dyn Shareable>>) {
        let all = all.into_iter().map(|kind| (kind.area(), kind)).collect();
        *self.0.kinds.write() = all;
    }

    fn kinds(&self) -> HashMap<&'static str, Arc<dyn Shareable>> {
        self.0.kinds.read().clone()
    }

    pub(crate) async fn sharers(&self) -> Result<HashMap<Uuid, Sharer>> {
        let all = self.0.vault.owners().await?.into_iter();
        Ok(all.map(|(account, person)| (account, Sharer { account, person })).collect())
    }

    pub(crate) async fn who_shares(&self, account: Uuid, area: &str) -> Result<(Arc<dyn Shareable>, Sharer)> {
        let kind = self.kinds().remove(area).ok_or(HomesError::NotFound)?;
        let sharer = self.sharers().await?.remove(&account).ok_or(HomesError::NotFound)?;
        Ok((kind, sharer))
    }

    pub(crate) async fn thing(&self, account: Uuid, area: &str, item: &str) -> Result<Thing> {
        let (kind, sharer) = self.who_shares(account, area).await?;
        kind.thing(sharer, item).await?.ok_or(HomesError::NotFound)
    }

    /// Something that this person could share, and the homes that see it already.
    pub async fn sharing(&self, account: Uuid, area: &str, item: &str) -> Result<Sharing> {
        let (kind, sharer) = self.who_shares(account, area).await?;
        let thing = kind.thing(sharer, item).await?.ok_or(HomesError::NotFound)?;
        self.sharing_of(&*kind, sharer, thing, item).await
    }

    /// Which of all the things that people can share this one is, and who sees it in other homes, also because of what it is
    /// in. For whoever knows nothing but its id.
    pub async fn how_far(&self, account: Uuid, id: Uuid) -> Result<Extent> {
        let Some(sharer) = self.sharers().await?.remove(&account) else { return Err(HomesError::NotFound) };
        let mut found = Extent::default();
        let kinds = self.kinds();
        for (area, kind) in &kinds {
            // Anything at all is one of the things, so another area says more.
            let is_better = found.itself.as_ref().is_none_or(|(known, _)| *known == THINGS);
            if is_better && let Some(thing) = kind.thing(sharer, &id.to_string()).await? {
                found.itself = Some((area, self.sharing_of(&**kind, sharer, thing, &id.to_string()).await?));
            }
            for (area, around) in kind.around(sharer, id).await? {
                let item = around.to_string();
                let (with, link) = (self.shared_with(&area, &item).await?, self.link_to(&area, &item).await?);
                let name = match kinds.get(area.as_str()) {
                    Some(kind) if !with.is_empty() || link.is_some() => {
                        kind.thing(sharer, &item).await?.map(|thing| thing.name)
                    }
                    _ => None,
                };
                found.around.push(Around { area, id: around, name: name.unwrap_or_default(), with, link });
            }
        }
        Ok(found)
    }

    async fn sharing_of(&self, kind: &dyn Shareable, sharer: Sharer, thing: Thing, item: &str) -> Result<Sharing> {
        let area = kind.area();
        let why_stays = match thing.audience {
            Audience::Private => None,
            _ => kind.why_stays(sharer, item).await?,
        };
        let why_not = thing.why_not(area).map(str::to_owned);
        let with = self.homes_that_see(area, item, &thing.shows).await?;
        let link = self.link_state(kind, sharer, &thing, item).await?;
        let Thing { name, ways, audience, can_move, .. } = thing;
        let ways = if why_not.is_some() { vec![] } else { ways };
        // Nobody is left to show it to.
        let can_move = can_move && (audience != Audience::Home || why_stays.is_none());
        let connected = self.connected().into_iter().map(|home| home.id);
        let unsupported_by = connected.filter(|home| !self.knows(*home, area)).collect();
        Ok(Sharing { name, audience, can_move, why_stays, ways, why_not, with, unsupported_by, link })
    }

    /// The homes that see something. `shows` is what it shows now, see [`Thing::shows`].
    async fn homes_that_see(&self, area: &str, item: &str, shows: &[String]) -> Result<Vec<SharedWith>> {
        let (people, connected) = (self.sharers().await?, self.connected());
        let with = self.0.store.shares_of(area, item).await?.into_iter();
        let with = with.filter(|share| connected.iter().any(|home| home.id == share.home)).map(|share| SharedWith {
            home: share.home,
            access: share.access.0,
            by: people.get(&share.by).map(|by| by.person),
            since: share.since.to_jiff(),
            shows_more: !is_known(&share.shows, shows),
        });
        Ok(with.collect())
    }

    /// The homes that see something which its part of the hub shares in its own way, such as a post.
    pub async fn shared_with(&self, area: &str, item: &str) -> Result<Vec<SharedWith>> {
        self.homes_that_see(area, item, &[]).await
    }

    /// Lets these people at home see something from now on, and nobody else. Other homes that see it go on doing so, as long
    /// as whoever shared it with them can see it.
    pub async fn show_to(&self, account: Uuid, area: &str, item: &str, audience: Audience) -> Result<()> {
        let thing = self.thing(account, area, item).await?;
        if thing.audience == audience {
            return Ok(());
        }
        let (kind, sharer) = self.who_shares(account, area).await?;
        if !thing.can_move {
            return Err(cannot_move());
        }
        kind.show_to(sharer, item, audience).await?;
        // Whoever doesn't see it any more doesn't read its name in the list of what is shared either. What is in it
        // follows with the next look at everything.
        self.0.store.show_shared_to(area, item, audience).await?;
        self.changed();
        Ok(())
    }

    /// Lets a home see something, or changes what it can do with it.
    pub async fn share_thing(&self, account: Uuid, home: Uuid, area: &str, item: &str, access: Access) -> Result<()> {
        let thing = self.thing(account, area, item).await?;
        if let Some(why) = thing.why_not(area) {
            return Err(HomesError::Refused(why.into()));
        }
        if !thing.ways.contains(&access) {
            return Err(HomesError::Refused("This can't be shared that way".into()));
        }
        let (label, shows) = (&thing.name, &thing.shows);
        self.share(home, Share { area, item, label, by: account, audience: thing.audience, access, shows }).await
    }

    pub async fn stop_sharing_thing(&self, account: Uuid, home: Uuid, area: &str, item: &str) -> Result<()> {
        self.thing(account, area, item).await?;
        self.stop_sharing(home, area, item).await
    }

    /// What somebody from outside may do with something. Everything that nobody shared is a no.
    pub async fn given(&self, to: Outsider, area: &str, item: &str) -> Result<Option<Given>> {
        let store = &self.0.store;
        let given = match to {
            Outsider::Home(home) => {
                store.given(home, area, item).await?.map(|share| (share.access.0, share.by, share.shows))
            }
            Outsider::Link(id) => {
                let link = store.link(id).await?.filter(|link| (&*link.area, &*link.item) == (area, item));
                link.map(|link| (Access::Read, link.by, vec![]))
            }
        };
        let Some((access, by, shows)) = given else { return Ok(None) };
        // An account that is gone cannot let anybody see anything.
        let by = self.sharers().await?.remove(&by);
        Ok(by.map(|by| Given { access, by, shows }))
    }

    /// Everything of one area that any connected home may see.
    pub async fn all_shared(&self, area: &str) -> Result<Vec<Shared>> {
        let (sharers, connected) = (self.sharers().await?, self.connected());
        let shares = self.0.store.shares().await?.into_iter().filter(|share| share.area == area);
        Ok(shares
            .filter_map(|share| {
                let home = connected.iter().find(|home| home.id == share.home)?.clone();
                let given = Given { access: share.access.0, by: *sharers.get(&share.by)?, shows: share.shows };
                Some(Shared { home, item: share.item, given })
            })
            .collect())
    }

    /// The list that another home gets of what it may see here.
    pub(crate) async fn gifts(&self, home: Uuid) -> Result<Vec<Gift>> {
        let (kinds, sharers) = (self.kinds(), self.sharers().await?);
        let mut gifts = vec![];
        for share in self.0.store.shares().await?.into_iter().filter(|share| share.home == home) {
            let (Some(kind), Some(by)) = (kinds.get(share.area.as_str()), sharers.get(&share.by)) else { continue };
            let icon = kind.thing(*by, &share.item).await?.and_then(|thing| thing.icon);
            gifts.push(Gift {
                name: share.label,
                icon,
                access: share.access.0,
                // Only if they can be found from there. Otherwise it is nobody's business who it was.
                by: self.may(home, PEOPLE, &by.person.to_string()).await?.then_some(by.person),
                since: share.since.to_jiff(),
                area: share.area,
                item: share.item,
            });
        }
        Ok(gifts)
    }

    /// Keeps what other homes may see right, for as long as the hub runs: names, things that are gone, and telling them
    /// what is new.
    pub(crate) async fn follow_shares(&self) {
        let mut listening = self.0.live.listen_for_all();
        let mut told: HashMap<(Uuid, String, String), String> = HashMap::new();
        let mut concerned: Option<HashSet<&'static str>> = None;
        let mut topics: Option<BTreeSet<Arc<str>>> = Some(BTreeSet::new());
        loop {
            let kinds = self.kinds();
            for (area, kind) in &kinds {
                if concerned.as_ref().is_some_and(|concerned| !concerned.contains(area)) {
                    continue;
                }
                if let Err(error) = self.look_after(kind.as_ref(), topics.as_ref(), &mut told).await {
                    tracing::warn!(%error, area, "the list of what other homes may see is behind");
                }
                if let Err(error) = self.look_after_links(kind.as_ref()).await {
                    tracing::warn!(%error, area, "the list of links is behind");
                }
            }
            let Some(changed) = listening.next().await else { return };
            tokio::time::sleep(PAUSE).await;
            topics = match &changed {
                Changed::Everything => None,
                Changed::Topics(topics) => Some(topics.clone()),
            };
            concerned = match changed {
                Changed::Everything => None,
                Changed::Topics(topics) => {
                    // What somebody just shared has to be looked at too.
                    let is_new = topics.iter().any(|topic| &**topic == HOMES || &**topic == "accounts");
                    let kinds = self.kinds().into_iter();
                    let concerned = kinds.filter(|(_, kind)| is_new || topics.iter().any(|topic| kind.concerns(topic)));
                    Some(concerned.map(|(area, _)| area).collect())
                }
            };
        }
    }

    /// `topics` is what has changed. Nothing means that anything may have.
    async fn look_after(
        &self,
        kind: &dyn Shareable,
        topics: Option<&BTreeSet<Arc<str>>>,
        told: &mut HashMap<(Uuid, String, String), String>,
    ) -> Result<()> {
        let area = kind.area();
        let shares: Vec<ShareRow> =
            self.0.store.shares().await?.into_iter().filter(|share| share.area == area).collect();
        told.retain(|(home, of, item), _| {
            of != area || shares.iter().any(|share| (share.home, &share.item) == (*home, item))
        });
        if shares.is_empty() {
            return Ok(());
        }
        let sharers = self.sharers().await?;
        let mut known: HashMap<(Uuid, String), Option<Thing>> = HashMap::new();
        for share in shares {
            let of = (share.by, share.item.clone());
            if !known.contains_key(&of) {
                let thing = match sharers.get(&share.by) {
                    Some(by) => match kind.thing(*by, &share.item).await {
                        Ok(thing) => thing,
                        // Nobody knows, so it stays the way it is.
                        Err(error) => {
                            tracing::debug!(%error, area, "it is not clear what became of something that is shared");
                            continue;
                        }
                    },
                    None => None,
                };
                known.insert(of.clone(), thing);
            }
            let Some(thing) = known[&of].as_ref().filter(|thing| thing.why_not(area).is_none()) else {
                self.stop_sharing_lost(share.home, area, &share.item).await?;
                continue;
            };
            // Somebody else could have been allowed more than is possible now.
            let access = thing.ways.iter().rev().find(|way| **way <= share.access.0).unwrap_or(&thing.ways[0]);
            if self.0.store.update_share(share.id, &thing.name, thing.audience, Granted(*access)).await? {
                self.changed();
                self.tell(share.home, SHARED);
            }
            let state = told.insert((share.home, area.to_owned(), share.item), thing.state.clone());
            let is_touched = topics.is_none_or(|topics| thing.shows.iter().any(|one| topics.contains(one.as_str())));
            // The first time, nobody knows how it was when the other home asked for it.
            if state.as_ref() != Some(&thing.state) || is_touched && !thing.shows.is_empty() {
                self.tell(share.home, area);
            }
        }
        Ok(())
    }

    // What other homes share with this one

    /// Everything of one area that connected homes share with this one, also while they are away.
    pub async fn got(&self, area: &str) -> Result<Vec<Got>> {
        let connected: HashSet<Uuid> = self.connected().iter().map(|home| home.id).collect();
        let mut all = self.0.store.received().await?;
        all.retain(|got| got.area == area && connected.contains(&got.home));
        Ok(all)
    }

    /// One of them, whatever it is.
    pub async fn got_one(&self, id: Uuid) -> Result<Got> {
        let found = self.0.store.received().await?.into_iter().find(|got| got.id == id);
        found.filter(|got| self.connected().iter().any(|home| home.id == got.home)).ok_or(HomesError::NotFound)
    }

    /// Takes something of another home off the pages here, or shows it again.
    pub async fn hide(&self, id: Uuid, hidden: bool) -> Result<()> {
        if let Some(home) = self.0.store.hide(id, hidden).await? {
            self.changed();
            _ = self.0.news.send(HomeNews::Shared(home));
        }
        Ok(())
    }

    pub(crate) fn learn_shared(&self, home: Uuid) {
        let homes = self.clone();
        self.learn(home, SHARED, move || {
            let homes = homes.clone();
            async move { homes.try_learn_shared(home).await }
        });
    }

    async fn try_learn_shared(&self, home: Uuid) -> Result<()> {
        let gifts: Vec<Gift> = self.list(home, "/shared", MOST_THINGS).await?;
        let gifts: Vec<Gift> = gifts.into_iter().filter_map(Gift::checked).collect();
        if self.0.store.learn_received(home, &gifts).await? {
            self.changed();
            _ = self.0.news.send(HomeNews::Shared(home));
        }
        Ok(())
    }
}
