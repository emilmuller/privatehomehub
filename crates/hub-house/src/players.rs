//! TVs and speakers in the network at home (`hub-tv`).
//!
//! They are kept next to the guests, so each has a name in code, a history, plans and a page like all other devices. But
//! the smart home talks with them itself, so they work while the hub is gone. Which ones there are to add, it knows from
//! the network.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, btree_map::Entry},
    net::SocketAddr,
    sync::Arc,
};

use data_encoding::BASE64;
use hub_house_line::{Cover, Guest, Medium, News, Row};
use hub_tv::{Around, Button, Can, Ear, Found, Order, Player, Plays, Says, State, Way};
use hub_protocol::house::{AddedNearby, CODE, Command, DeviceKind, Fact, HOLD, Nearby, PAIR, PRESS, TYPE};
use jiff::Timestamp;
use parking_lot::Mutex;
use tokio::sync::{Notify, mpsc::UnboundedReceiver, watch};
use url::Url;
use uuid::Uuid;

use crate::{
    SmartHome, SmartHomeError,
    automations::id_of,
    guests::{Known, Visitor, says},
    home::{NO_LONGER, refused},
    store::Store,
};

/// Under this name in the store are those that nobody wants to add.
const DISMISSED: &str = "dismissed nearby";

#[derive(Default)]
pub(crate) struct Players {
    all: Mutex<BTreeMap<Uuid, Player>>,
    around: Mutex<Around>,
    ear: Mutex<Option<Arc<Ear>>>,
    /// Somebody wants to know right now who is there.
    looks: Arc<Notify>,
    /// Where the picture of what each of them plays is.
    covers: Mutex<HashMap<Uuid, String>>,
    dismissed: Mutex<BTreeSet<String>>,
}

impl Players {
    pub(crate) fn new(store: &Store) -> Self {
        let dismissed = store.rules(DISMISSED).unwrap_or_else(|error| {
            tracing::warn!(%error, "Couldn't read which TVs and speakers nobody wants to add");
            None
        });
        Self { dismissed: Mutex::new(dismissed.unwrap_or_default()), ..Self::default() }
    }
}

/// The connections last for as long as somebody has this.
struct Connected(SmartHome);

impl Drop for Connected {
    fn drop(&mut self) {
        let players = &self.0.0.players;
        players.ear.lock().take();
        // Each of them ends outside of the lock.
        drop(std::mem::take(&mut *players.all.lock()));
    }
}

/// What one is, as long as nobody knows how it is.
fn blank(id: Uuid, found: &Found) -> Row {
    let mut row = Row {
        key: Guest::key(id),
        name: found.name.clone(),
        kind: DeviceKind::Media,
        what: Some(if found.is_tv { "tv" } else { "speaker" }.into()),
        can: abilities(found.way, &State::default()),
        ..Row::default()
    };
    (row.details.inside, row.details.is_media) = (Some(id), true);
    row
}

fn names(all: &[&str]) -> Vec<String> {
    all.iter().map(|name| (*name).to_owned()).collect()
}

/// What it can do in general. That something can't be paused right now doesn't make it another kind of device, neither for
/// people nor for automations.
fn abilities(way: Way, state: &State) -> Vec<String> {
    let mut can = match way {
        Way::Samsung | Way::Lg | Way::Android => names(&["on", "off", "play", "pause", "mode", PRESS, HOLD]),
        Way::Cast | Way::Sonos => names(&["play", "pause", "next", "previous"]),
        Way::Renderer => names(&["play", "pause"]),
        Way::Other => Vec::new(),
    };
    if !way.has_remote() || state.can.contains(&Can::Volume) {
        can.extend(names(&["level", "mute"]));
    }
    if !state.sources.is_empty() && !way.has_remote() {
        can.push("mode".into());
    }
    if !state.apps.is_empty() {
        can.push("app".into());
    }
    can
}

/// How it is now. What a TV could do before it was turned off, it can do again when it's on.
fn row_of(before: &Row, way: Way, state: State) -> Row {
    let mut row = before.clone();
    let is_off = state.is_on == Some(false);
    let word = match (state.is_on, state.plays) {
        (Some(false), _) => "off",
        (_, Plays::Playing) => "playing",
        (_, Plays::Paused) => "paused",
        (Some(true), Plays::Nothing) => "on",
        // A speaker that was stopped goes on with what it has.
        (None, Plays::Nothing) if state.can.contains(&Can::Play) => "paused",
        (None, Plays::Nothing) => "idle",
    };
    if !is_off && !state.can.is_empty() {
        row.can = abilities(way, &state);
        row.details.modes.clone_from(&state.sources);
        row.details.apps.clone_from(&state.apps);
        row.details.buttons = state.buttons.iter().map(|button| button.name().to_owned()).collect();
        let plays: &[&str] = match (state.can.contains(&Can::Show), row.what.as_deref()) {
            (true, Some("tv")) => &["image", "video", "audio"],
            (true, _) => &["audio"],
            _ => &[],
        };
        row.details.plays = names(plays);
    }
    row.can.retain(|can| ![TYPE, PAIR, CODE].contains(&&**can));
    if state.can.contains(&Can::Type) {
        row.can.push(TYPE.into());
    }
    if state.needs_permission {
        row.can.push(PAIR.into());
    }
    if state.shows_code {
        row.can.push(CODE.into());
    }
    row.reachable = true;
    row.state = Some(word.into());
    row.is_on = Some(state.is_on.unwrap_or(state.plays == Plays::Playing));
    // A TV that is off keeps its volume for the next time.
    row.level = state.volume.or(row.level.filter(|_| is_off));
    row.mode = state.source;
    let details = &mut row.details;
    (details.title, details.by, details.album) = (state.title, state.by, state.album);
    details.cover = state.picture.as_deref().map(id_of);
    (details.app, details.is_muted, details.with) = (state.app, state.is_muted, state.with);
    details.needs_permission = state.needs_permission;
    (details.needs_code, details.shows_code) = (state.needs_permission && way.has_code(), state.shows_code);
    row
}

/// Whether both are the same device, perhaps in two ways.
fn is_same(one: &Found, other: &Found) -> bool {
    one.is(&other.id) || other.is(&one.id)
}

/// The order for what people call it.
fn order(command: &Command) -> Option<Order> {
    let text = || command.to.as_str().map(str::to_owned);
    let button = || Button::named(command.to.as_str()?);
    Some(match command.name.as_str() {
        "on" => Order::On,
        "off" => Order::Off,
        "play" => Order::Play,
        "pause" => Order::Pause,
        "stop" => Order::Stop,
        "next" => Order::Next,
        "previous" => Order::Previous,
        "level" => Order::Volume(command.to.as_f64()?),
        "mute" => Order::Mute(command.to.as_bool()?),
        "mode" => Order::Source(text()?),
        "app" => Order::App(text()?),
        PRESS => Order::Press(button()?),
        HOLD => Order::Hold(button()?),
        TYPE => Order::Type(text()?),
        PAIR => Order::Ask,
        CODE => Order::Code(text()?),
        _ => return None,
    })
}

/// More about one than its row says.
pub(crate) fn about(found: &Found) -> Vec<Fact> {
    let facts = [("Manufacturer", &found.maker), ("Model", &found.model)];
    facts.into_iter().filter(|(_, text)| !text.is_empty()).map(|(name, text)| Fact::new(name, text.clone())).collect()
}

pub(crate) fn way(found: &Found) -> Vec<Fact> {
    vec![Fact::new("Protocol", found.way.name()), Fact::new("Address", found.address.ip().to_string())]
}

impl SmartHome {
    /// Keeps in touch with all TVs and speakers of this home, and looks who else is in the network. Never returns.
    pub async fn live_with_players(&self, mut around: watch::Receiver<Around>) {
        match Ear::open().await {
            Ok(ear) => *self.0.players.ear.lock() = Some(ear),
            Err(error) => return tracing::error!(%error, "TVs and speakers can't be reached"),
        }
        let _connected = Connected(self.clone());
        let known: Vec<(Uuid, Found)> = {
            let guests = self.0.guests.all.lock();
            guests.iter().filter_map(|(id, one)| Some((*id, one.known.player.clone()?))).collect()
        };
        known.into_iter().for_each(|(id, found)| self.begin_player(id, found));
        loop {
            let now = around.borrow_and_update().clone();
            self.are_around(now);
            if around.changed().await.is_err() {
                // Nobody looks around here, but those that are known stay.
                return std::future::pending().await;
            }
        }
    }

    /// Has whoever looks around ask everybody right now.
    pub fn looks_for_players(&self) -> Arc<Notify> {
        self.0.players.looks.clone()
    }

    fn are_around(&self, now: Around) {
        let (before, mut others) = (self.nearby(false), Vec::new());
        {
            let mut guests = self.0.guests.all.lock();
            let players = self.0.players.all.lock();
            for (id, visitor) in guests.iter_mut() {
                let Some(known) = &mut visitor.known.player else { continue };
                let found = now.get(&known.id).or_else(|| now.values().find(|found| found.is(&known.id)));
                let Some(found) = found else { continue };
                // What it has said once, it may leave out the next time.
                let mut found = found.clone();
                found.description = found.description.or(known.description.take());
                if found.adapters.is_empty() {
                    found.adapters.clone_from(&known.adapters);
                }
                if *known != found {
                    visitor.known.guest.through = found.way.name().into();
                    known.clone_from(&found);
                    visitor.is_new = true;
                }
                // It can do more in another way than in the one that somebody has added.
                if players.get(id).is_some_and(|player| player.found().way != found.way) {
                    others.push((*id, found));
                } else if let Some(player) = players.get(id) {
                    player.is_at(found);
                }
            }
        }
        for (id, found) in others {
            tracing::info!(name = found.name, way = ?found.way, "There is a better way to a TV or speaker");
            self.0.players.all.lock().remove(&id);
            self.begin_player(id, found);
        }
        *self.0.players.around.lock() = now;
        if self.nearby(false) != before {
            self.tell(News::Nearby);
        }
    }

    /// Who is in the network and not in the smart home.
    pub fn nearby(&self, looks: bool) -> Vec<Nearby> {
        if looks {
            self.0.players.looks.notify_one();
        }
        let guests = self.0.guests.all.lock();
        let is_added = |found: &Found| guests.values().any(|one| one.known.player.as_ref().is_some_and(|it| is_same(it, found)));
        let (around, dismissed) = (self.0.players.around.lock(), self.0.players.dismissed.lock());
        let new = around.values().filter(|found| !is_added(found)).map(|found| Nearby {
            id: found.id.clone(),
            name: found.name.clone(),
            maker: found.maker.clone(),
            model: found.model.clone(),
            is_tv: found.is_tv,
            asks: found.way.has_remote(),
            dismissed: dismissed.iter().any(|id| found.is(id)),
        });
        new.collect()
    }

    /// Whether one of them is still suggested.
    pub fn dismiss_nearby(&self, which: &str, is_dismissed: bool) -> Result<(), SmartHomeError> {
        let mut dismissed = self.0.players.dismissed.lock();
        let mut new = dismissed.clone();
        if if is_dismissed { new.insert(which.into()) } else { new.remove(which) } {
            self.0.store.keep_rules(DISMISSED, &new)?;
            *dismissed = new;
            drop(dismissed);
            self.tell(News::Nearby);
        }
        Ok(())
    }

    /// Adds one that is there. A TV asks on its screen then.
    pub fn add_nearby(&self, which: &str) -> Result<AddedNearby, SmartHomeError> {
        let Some(found) = self.0.players.around.lock().get(which).cloned() else {
            return refused("It isn't in the network any more. Check that it's turned on.");
        };
        let (at, id) = (Timestamp::now(), Uuid::now_v7());
        let mut guests = self.0.guests.all.lock();
        let known = guests.iter().find(|(_, one)| one.known.player.as_ref().is_some_and(|it| is_same(it, &found)));
        if let Some((id, _)) = known {
            return Ok(AddedNearby { inside: *id });
        }
        let guest = Guest { id, row: blank(id, &found), through: found.way.name().into() };
        let known = Known { guest, added_at: at, in_code: None, appliance: None, player: Some(found.clone()) };
        self.0.store.keep_guests(&[&known])?;
        let visitor = Visitor::new(known, at);
        self.tell(News::Changed { rows: vec![visitor.row()] });
        guests.insert(id, visitor);
        drop(guests);
        tracing::info!(name = found.name, way = ?found.way, "Added a TV or speaker");
        let asks = found.way.has_remote();
        self.begin_player(id, found);
        if asks {
            let home = self.clone();
            // Whoever adds it sees on its page how that goes.
            tokio::spawn(async move {
                if let Err(error) = home.order_player(id, &Command::new(PAIR)).await {
                    tracing::info!(%error, "Nobody has allowed it on the TV yet");
                }
            });
        }
        self.dismiss_nearby(which, false)?;
        self.tell(News::Nearby);
        self.name_in_code(&self.0.devices.lock());
        Ok(AddedNearby { inside: id })
    }

    /// Nobody needs it any more. Says whether there was one.
    pub(crate) fn remove_player(&self, id: Uuid) -> Result<bool, SmartHomeError> {
        let mut guests = self.0.guests.all.lock();
        let Some(which) = guests.get(&id).and_then(|one| one.known.player.as_ref()).map(|found| found.id.clone()) else {
            return Ok(false);
        };
        self.0.store.forget_guests(&[id])?;
        guests.remove(&id);
        self.0.players.all.lock().remove(&id);
        self.0.players.covers.lock().remove(&id);
        if let Err(error) = self.0.secrets.keep_player(id, None) {
            tracing::warn!(%error, "What a TV gave this home isn't deleted");
        }
        self.0.history.silent(&id.to_string(), Timestamp::now());
        self.0.rules.gone(id);
        self.tell(News::Gone { keys: vec![Guest::key(id)] });
        drop(guests);
        // Whoever removes one doesn't want to be asked right away whether to add it.
        self.dismiss_nearby(&which, true)?;
        self.tell(News::Nearby);
        Ok(true)
    }

    /// Gives one another name, or without one, the name that it came with. Says whether there is one.
    pub(crate) fn rename_player(&self, row: &str, name: &str) -> Result<bool, SmartHomeError> {
        let mut guests = self.0.guests.all.lock();
        let one = guests.values_mut().find(|one| one.known.player.is_some() && one.known.guest.row.key == row);
        let Some(visitor) = one else { return Ok(false) };
        let own = visitor.known.player.as_ref().map(|found| found.name.clone()).unwrap_or_default();
        let mut guest = visitor.known.guest.clone();
        guest.row.name = if name.is_empty() { own } else { name.to_owned() };
        self.player_is(visitor, guest);
        self.0.store.keep_guests(&[&visitor.known])?;
        drop(guests);
        self.name_in_code(&self.0.devices.lock());
        Ok(true)
    }

    fn begin_player(&self, id: Uuid, found: Found) {
        let Some(ear) = self.0.players.ear.lock().clone() else { return };
        let secret = self.0.secrets.player(id).inspect_err(|error| tracing::warn!(%error, "A TV has to ask again"));
        let way = found.way;
        let (player, heard) = Player::new(found, secret.ok().flatten(), ear);
        if let Entry::Vacant(place) = self.0.players.all.lock().entry(id) {
            place.insert(player);
            tokio::spawn(hear(self.clone(), id, way, heard));
        }
    }

    /// Has one do something. Returns when it has done it.
    pub(crate) async fn order_player(&self, id: Uuid, command: &Command) -> Result<(), SmartHomeError> {
        let Some(order) = order(command) else { return refused("It can't do this") };
        self.tell_player(id, order).await
    }

    /// Has one play something of the hub, or stop that.
    pub async fn play(&self, id: Uuid, medium: Option<Medium>) -> Result<(), SmartHomeError> {
        let Some(medium) = medium else { return self.tell_player(id, Order::Stop).await };
        let (at, is_off) = {
            let guests = self.0.guests.all.lock();
            let Some(known) = guests.get(&id).map(|one| &one.known) else { return refused(NO_LONGER) };
            let Some(found) = &known.player else { return refused("It can't play this") };
            (found.address.ip(), known.guest.row.state.as_deref() == Some("off"))
        };
        let Some(own) = hub_tv::own_address(at).await else { return refused("It isn't in the same network") };
        if is_off {
            self.tell_player(id, Order::On).await?;
        }
        let address = format!("http://{}{}", SocketAddr::new(own, medium.port), medium.path);
        let show = hub_tv::Medium { address, kind: medium.kind, title: medium.title, picture: None };
        self.tell_player(id, Order::Show(show)).await
    }

    /// The picture of what one plays, as long as it's still that one.
    pub async fn cover(&self, id: Uuid, cover: Uuid) -> Result<Cover, SmartHomeError> {
        let address = self.0.players.covers.lock().get(&id).filter(|address| id_of(address) == cover).cloned();
        let Some(address) = address else { return refused("Something else is playing now") };
        let at = self.0.guests.all.lock().get(&id).and_then(|one| Some(one.known.player.as_ref()?.address.ip()));
        let host = Url::parse(&address).ok().and_then(|url| url.host_str()?.trim_matches(['[', ']']).parse().ok());
        if host.is_none() || host != at {
            return Ok(Cover::Address(address));
        }
        match hub_tv::picture(&address).await {
            Ok(file) => Ok(Cover::File(BASE64.encode(&file))),
            Err(problem) => refused(problem.to_string()),
        }
    }

    async fn tell_player(&self, id: Uuid, order: Order) -> Result<(), SmartHomeError> {
        // Nobody else waits while one takes its time.
        let did = {
            let players = self.0.players.all.lock();
            let Some(player) = players.get(&id) else { return refused(NO_LONGER) };
            player.order(order)
        };
        match did.await {
            Ok(()) => Ok(()),
            Err(problem) => {
                let guests = self.0.guests.all.lock();
                let name = guests.get(&id).map_or_else(String::new, |one| one.known.guest.row.name.clone());
                refused(format!("{name}: {problem}"))
            }
        }
    }

    fn player_says(&self, id: Uuid, way: Way, says: Says) {
        let mut guests = self.0.guests.all.lock();
        let Some(visitor) = guests.get_mut(&id) else { return };
        let mut guest = visitor.known.guest.clone();
        match says {
            Says::State(state) => {
                let mut covers = self.0.players.covers.lock();
                match &state.picture {
                    Some(picture) => covers.insert(id, picture.clone()),
                    None => covers.remove(&id),
                };
                drop(covers);
                guest.row = row_of(&guest.row, way, state);
            }
            Says::Gone(problem) => {
                tracing::info!(name = guest.row.name, problem, "Connection lost");
                guest.row.reachable = false;
            }
            Says::Secret(secret) => {
                if let Err(error) = self.0.secrets.keep_player(id, secret.as_ref()) {
                    tracing::error!(%error, "A TV has to ask again after the next start");
                }
                return;
            }
        }
        if !self.player_is(visitor, guest) {
            return;
        }
        let (told, row) = (visitor.told(), visitor.row());
        let heard = self.parts_are_now(&mut guests, &[row], &[], Timestamp::now());
        drop(guests);
        self.0.rules.hear(told.into_iter().chain(heard).collect());
    }

    /// One is like this now. Says whether that is new.
    fn player_is(&self, visitor: &mut Visitor, mut guest: Guest) -> bool {
        guest.row.details.graph = says(&guest.row).first().map(|one| one.key.to_owned());
        if visitor.known.guest == guest {
            return false;
        }
        self.is_now(visitor, guest, Timestamp::now());
        self.tell(News::Changed { rows: vec![visitor.row()] });
        true
    }
}

async fn hear(home: SmartHome, id: Uuid, way: Way, mut heard: UnboundedReceiver<Says>) {
    while let Some(says) = heard.recv().await {
        home.player_says(id, way, says);
    }
}
