//! People without an account who join calls with a link: making the link, seeing who knocks, and telling them what they
//! need. `hub-meet` says how the keys work, and `hub-call` decides who gets the one of a call.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use hub_calls::{Caller, Coding, Giving, Guest, ToGuest};
use hub_client::{
    Chats as Client, Error, Session,
    messenger::{ChatKind, ChatView, MeetingLink, Wish},
    protocol::{
        Bytes,
        meet::{Decision, Guest as AtHub, GuestDoor, GuestStage, NewGuestLink},
    },
};
use hub_meet::{
    Keys, Link,
    link::new_secret,
    talk::{Card, Gives, Person, Room, Visitor},
};
use jiff::{SignedDuration, Timestamp};
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    watch,
};
use uuid::Uuid;

/// The page that guests open, unless the hub names another one. It is the same for everybody and learns nothing: a
/// browser keeps what is behind the `#` of a link to itself.
const PAGE: &str = "https://emilmuller.github.io/privatehomehub/meet/";
/// How long a link works that belongs to no event.
const WORKS: SignedDuration = SignedDuration::from_hours(24);
/// Whoever gets a link that worked before should have this much time left.
const LEFT: SignedDuration = SignedDuration::from_hours(12);
/// The hub does not always answer.
const TRIES: u32 = 4;
const PAUSE: Duration = Duration::from_millis(400);

/// Somebody who asks to join.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub chat: Uuid,
    /// The same as [`Guest::id`].
    pub guest: Uuid,
    /// What they call themselves.
    pub name: String,
}

type Answer = Box<dyn FnOnce(bool) + Send>;

/// Cheap to clone.
#[derive(Clone)]
pub struct Guests(Arc<Inner>);

struct Inner {
    session: Session,
    client: Client,
    /// By [`Guest::id`].
    known: Mutex<HashMap<Uuid, Known>>,
    /// The keys of all links there were, because guests who are in a call stay when their link is turned off.
    keys: Mutex<HashMap<Uuid, Arc<Keys>>>,
    waiting: watch::Sender<Vec<Waiting>>,
    look: Notify,
    /// What to tell guests, one after the other, so that nothing old arrives last.
    says: UnboundedSender<(ToGuest, Answer)>,
}

#[derive(Clone)]
struct Known {
    chat: Uuid,
    /// How the hub knows them.
    at_hub: Uuid,
    visitor: Visitor,
    /// Those of the link they came with.
    keys: Arc<Keys>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn giving(gives: Gives) -> Giving {
    Giving { voice: gives.voice, camera: gives.camera, screen: gives.screen }
}

fn gives(giving: Giving) -> Gives {
    Gives { voice: giving.voice, camera: giving.camera, screen: giving.screen }
}

/// The link of a chat, as long as it works.
pub fn link_of(chat: &ChatView) -> Option<&MeetingLink> {
    chat.link.as_ref().filter(|link| !link.is_over(Timestamp::now()))
}

impl Guests {
    pub(crate) fn new(session: Session, client: Client) -> (Self, UnboundedReceiver<(ToGuest, Answer)>) {
        let (says, to_say) = unbounded_channel();
        let inner = Inner {
            session,
            client,
            known: Mutex::default(),
            keys: Mutex::default(),
            waiting: watch::Sender::default(),
            look: Notify::new(),
            says,
        };
        (Self(Arc::new(inner)), to_say)
    }

    /// Everybody who asks to join one of the chats, now and whenever that changes.
    pub fn waiting(&self) -> watch::Receiver<Vec<Waiting>> {
        self.0.waiting.subscribe()
    }

    /// Something changed among the guests of a chat.
    pub fn look(&self) {
        self.0.look.notify_one();
    }

    fn chat(&self, id: Uuid) -> Option<Arc<ChatView>> {
        self.0.client.view().borrow().chat(id).cloned()
    }

    /// The link with which people without an account join the calls of a chat. Makes one if there is none, and lets the
    /// one there is work for longer if it is about to stop. `title` is what guests see before they join.
    ///
    /// A link that is `planned` belongs to a meeting in the calendar, and the hub knows when that is.
    pub async fn link(&self, chat: Uuid, title: &str, planned: bool) -> Result<String, Error> {
        let now = Timestamp::now();
        let view = self.chat(chat).ok_or(Error::Protocol)?;
        let before = link_of(&view);
        let lasts = |link: &&MeetingLink| link.until.is_none_or(|until| !planned && until > now + LEFT);
        if let Some(link) = before.filter(lasts) {
            return Ok(link.link.clone());
        }
        let GuestDoor { page, key, relay } = self.0.session.guest_door(chat).await?;
        let door: [u8; 32] = key.0.try_into().map_err(|_| Error::Protocol)?;
        // One that people have already goes on.
        let known = before.and_then(|link| Link::read(&link.link).ok()).filter(|link| link.door == door);
        let link = known.unwrap_or_else(|| Link { secret: new_secret(), door, relay });
        let until = (!planned).then(|| now + WORKS);
        self.tell_hub(&view, &link, title, until).await?;
        let text = link.write(page.as_deref().unwrap_or(PAGE));
        let link = MeetingLink { link: text.clone(), until, newer: Default::default() };
        self.0.client.change(chat, Wish::Link(Some(link))).map_err(|error| {
            tracing::error!(%error, "a chat does not take its meeting link");
            Error::Protocol
        })?;
        Ok(text)
    }

    /// Guests see another title before they join. Does nothing if there is no link.
    pub async fn rename(&self, chat: Uuid, title: &str) -> Result<(), Error> {
        let view = self.chat(chat).ok_or(Error::Protocol)?;
        let Some((link, until)) = link_of(&view).and_then(|it| Some((Link::read(&it.link).ok()?, it.until))) else {
            return Ok(());
        };
        self.tell_hub(&view, &link, title, until).await
    }

    async fn tell_hub(&self, chat: &ChatView, link: &Link, title: &str, until: Option<Timestamp>) -> Result<(), Error> {
        let keys = link.keys();
        let host = chat.me().map(|me| me.name.clone()).unwrap_or_default();
        let new = NewGuestLink {
            id: keys.id,
            key: keys.door.bytes(),
            card: Card { title: title.into(), host }.seal(&keys.room),
            relay: link.relay.clone(),
            until,
        };
        self.0.session.keep_guest_link(chat.id, &new).await
    }

    /// Nobody can ask to join with the link of a chat any more. Guests who are in a call stay in it.
    pub async fn turn_off(&self, chat: Uuid) -> Result<(), Error> {
        let view = self.chat(chat).ok_or(Error::Protocol)?;
        let Some(link) = view.link.as_ref() else { return Ok(()) };
        if let Ok(link) = Link::read(&link.link) {
            match self.0.session.revoke_guest_link(chat, link.keys().id).await {
                // The hub forgot it already.
                Err(error) if error.is_not_found() => {}
                result => result?,
            }
        }
        self.0.client.change(chat, Wish::Link(None)).map_err(|_| Error::Protocol)
    }

    /// Tells the hub that a guest may come in or not. It takes the word of the devices in the call for who gets the key.
    pub async fn decide(&self, guest: Uuid, is_in: bool) {
        let Some(known) = lock(&self.0.known).get(&guest).cloned() else { return };
        let decision = if is_in { Decision::Admit } else { Decision::Deny };
        for turn in 1..=TRIES {
            match self.0.session.decide_guest(known.chat, known.at_hub, decision).await {
                // They are gone already.
                Ok(()) | Err(Error::Refused(_)) => return,
                Err(error) => tracing::warn!(%error, "the hub does not hear what happens to a guest"),
            }
            tokio::time::sleep(PAUSE * turn).await;
        }
    }

    pub(crate) fn tell(&self, what: ToGuest, answer: Answer) {
        _ = self.0.says.send((what, answer));
    }

    /// Tells guests what they need, for as long as this device is signed in.
    pub(crate) async fn talk(self, mut to_say: UnboundedReceiver<(ToGuest, Answer)>) {
        while let Some((what, answer)) = to_say.recv().await {
            let told = self.tell_one(&what).await;
            if let Err(error) = &told {
                tracing::warn!(%error, "a guest does not hear who is in the call");
                tokio::time::sleep(PAUSE).await;
            }
            answer(told.is_ok());
        }
    }

    async fn tell_one(&self, what: &ToGuest) -> Result<(), Error> {
        let ToGuest { chat, guest, epoch, key, people } = what;
        // Whoever has left in the meantime does not have to know anything.
        let Some(known) = lock(&self.0.known).get(guest).cloned() else { return Ok(()) };
        let Some(view) = self.chat(*chat) else { return Ok(()) };
        let name = |account: Uuid| {
            let member = view.members.iter().find(|member| member.address.mark() == account);
            member.map(|member| member.name.clone()).unwrap_or_default()
        };
        let people = people.iter().map(|person| Person {
            part: person.part.to_vec().into(),
            name: person.guest.clone().unwrap_or_else(|| name(person.account)),
            who: person.account,
            is_guest: person.guest.is_some(),
            gives: gives(person.giving),
        });
        // Somebody else would call the chat by the name of the one who invited them.
        let title = if view.kind == ChatKind::Group { view.title.clone() } else { String::new() };
        let room = Room { title, epoch: *epoch as u8, key: key.to_vec().into(), people: people.collect() };
        let sealed = room.seal(&known.visitor, &known.keys.room, known.at_hub);
        let sealed = sealed.map_err(|error| {
            tracing::warn!(%error, "a guest sent a key that is none");
            Error::Protocol
        })?;
        match self.0.session.tell_guest(*chat, known.at_hub, &sealed).await {
            Err(Error::Refused(_)) => Ok(()),
            result => result,
        }
    }

    /// Follows who knocks, for as long as this device is signed in.
    pub(crate) async fn follow(self, caller: Caller) {
        let mut view = self.0.client.view();
        let mut told: HashMap<Uuid, Vec<Guest>> = HashMap::new();
        let mut links = HashMap::new();
        loop {
            match self.0.session.guests().await {
                Ok(guests) => {
                    let now = self.open(guests);
                    let gone: Vec<Uuid> = told.keys().filter(|chat| !now.contains_key(*chat)).copied().collect();
                    let gone = gone.into_iter().map(|chat| (chat, Vec::new()));
                    for (chat, guests) in now.into_iter().chain(gone).collect::<Vec<_>>() {
                        if told.get(&chat) != Some(&guests) {
                            caller.guests(chat, guests.clone());
                        }
                        if guests.is_empty() {
                            told.remove(&chat)
                        } else {
                            told.insert(chat, guests)
                        };
                    }
                }
                Err(error) if error.is_signed_out() => return,
                // It says so once it is back.
                Err(error) => tracing::debug!(%error, "the hub does not say who knocks"),
            }
            // Without the link, nobody knows who a guest is, so another link is worth another look.
            loop {
                tokio::select! {
                    () = self.0.look.notified() => break,
                    changed = view.changed() => if changed.is_err() { return },
                }
                let chats = view.borrow_and_update().chats.clone();
                let now = chats.iter().filter_map(|chat| Some((chat.id, chat.link.as_ref()?.link.clone())));
                let now: HashMap<Uuid, String> = now.collect();
                if now != links {
                    links = now;
                    break;
                }
            }
        }
    }

    /// Opens what guests say about themselves.
    fn open(&self, guests: Vec<AtHub>) -> HashMap<Uuid, Vec<Guest>> {
        let view = self.0.client.view().borrow().clone();
        let mut all_keys = lock(&self.0.keys);
        for link in view.chats.iter().filter_map(|chat| chat.link.as_ref()) {
            if let Ok(link) = Link::read(&link.link) {
                let keys = link.keys();
                all_keys.entry(keys.id).or_insert_with(|| Arc::new(keys));
            }
        }
        let (mut known, mut waiting) = (HashMap::new(), Vec::new());
        let mut by_chat: HashMap<Uuid, Vec<Guest>> = HashMap::new();
        for AtHub { id, chat, link, visitor, stage, .. } in guests {
            // The hub hears of a link before the chat does, and then there is another look.
            let Some(keys) = all_keys.get(&link).cloned() else { continue };
            let Ok(visitor) = Visitor::open(&keys.room, id, &visitor) else {
                tracing::warn!("somebody without the link knocks, or the hub made them up");
                continue;
            };
            let name: String = visitor.name.trim().chars().take(60).collect();
            let guest = Guest {
                id: visitor.mark(id),
                name: if name.is_empty() { "Guest".into() } else { name },
                part: visitor.part.as_ref().and_then(|part: &Bytes| part.0.as_slice().try_into().ok()),
                giving: giving(visitor.gives),
                // What every browser can open. Otherwise a single guest could keep everybody from seeing anything.
                opens: vec![Coding::H264],
                is_admitted: stage == GuestStage::Admitted,
            };
            if stage == GuestStage::Waiting {
                waiting.push(Waiting { chat, guest: guest.id, name: guest.name.clone() });
            }
            known.insert(guest.id, Known { chat, at_hub: id, visitor, keys });
            by_chat.entry(chat).or_default().push(guest);
        }
        *lock(&self.0.known) = known;
        self.0.waiting.send_if_modified(|before| {
            let is_new = *before != waiting;
            *before = waiting;
            is_new
        });
        by_chat
    }
}
