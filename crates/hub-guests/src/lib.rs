//! People without an account who join a meeting with a link, on the hub.
//!
//! A guest opens a page in their browser. The hub offers it itself, at the address that leads to it from the internet,
//! and the page connects to where it came from. What the two tell each other is sealed with a key from the link
//! (`hub-meet`), so whoever leads people from the internet to the hub understands nothing. Sound and pictures do not go
//! that way: once somebody in the chat has let the guest in, the browser and the hub connect directly.
//!
//! - [`Guests`] is what the rest of the hub sees.
//! - `sessions` decides what happens, `door` is the connection to a browser, and `page` offers the page.
//! - `page/` is the page itself.

mod door;
mod page;
mod sessions;

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{Router, routing::any};
use hub_line::Part;
use hub_protocol::{
    Bytes,
    meet::{Decision, Guest},
};
use hub_relay::{Calls, Going, JoiningGuest, RelayError};
use hub_web::visitors::Visitors;
use jiff::Timestamp;
use parking_lot::Mutex;
use tokio::{
    net::lookup_host,
    sync::{Notify, mpsc::UnboundedSender},
    task::JoinSet,
    time::sleep,
};
use uuid::Uuid;

pub use page::PATH;
use sessions::{Act, Now, Sessions};
pub use sessions::{Link, Works};

/// Two that are not run by the same company. They only ever learn that somebody asks, not what for.
pub const SERVERS: [&str; 2] = ["stun.cloudflare.com:3478", "stun.l.google.com:19302"];

/// How often to look whether a guest has heard everything.
const LOOK: Duration = Duration::from_millis(300);
/// How many pages can be open at once. Everybody who comes to a big party may be on the same network.
const PAGES: usize = 500;
const PAGES_FROM_ONE_PLACE: usize = 60;

pub struct Setup {
    /// Servers that say how a device looks from outside, as `host:port`.
    pub servers: Vec<String>,
    pub calls: Calls,
    /// Hears of every chat with a change among its guests.
    pub changed: UnboundedSender<Uuid>,
}

/// Cheap to clone. The connections end with the last one.
#[derive(Clone)]
pub struct Guests(Arc<Inner>);

struct Inner {
    setup: Setup,
    sessions: Mutex<Sessions>,
    /// The browsers that are connected, by their keys.
    doors: Mutex<HashMap<[u8; 32], door::Says>>,
    visitors: Visitors,
    /// Somebody came, so there is something to look after.
    came: Notify,
    work: Mutex<JoinSet<()>>,
}

fn now() -> Now {
    Now { instant: Instant::now(), clock: Timestamp::now().as_second() }
}

impl Guests {
    pub fn start(setup: Setup) -> Self {
        let servers = setup.servers.iter().map(|server| format!("stun:{server}")).collect();
        let this = Self(Arc::new(Inner {
            setup,
            sessions: Mutex::new(Sessions::new(servers)),
            doors: Mutex::default(),
            visitors: Visitors::new(PAGES, PAGES_FROM_ONE_PLACE),
            came: Notify::new(),
            work: Mutex::default(),
        }));
        let inner = Arc::downgrade(&this.0);
        this.0.work.lock().spawn(async move {
            while let Some(inner) = inner.upgrade() {
                if inner.sessions.lock().is_empty() {
                    // Not forever, because a link may begin to work or stop. Nobody is there who waits for it.
                    _ = tokio::time::timeout(Duration::from_secs(60), inner.came.notified()).await;
                } else {
                    Inner::act(&inner, |sessions| sessions.tick(now()));
                    drop(inner);
                    sleep(LOOK).await;
                }
            }
        });
        this
    }

    /// The page, and where it connects. All of it is open to everybody.
    pub fn router(&self) -> Router {
        page::router().route(&format!("{PATH}way"), any(door::come)).with_state(self.clone())
    }

    /// All links there are. Those that do not work any more should stay for a while, so that whoever opens one learns
    /// that.
    pub fn keep(&self, links: Vec<Link>) {
        Inner::act(&self.0, |sessions| sessions.keep(now(), links));
    }

    /// The guests of a chat who ask to join or were let in.
    pub fn of(&self, chat: Uuid) -> Vec<Guest> {
        self.0.sessions.lock().of(chat)
    }

    /// The chats with guests.
    pub fn chats(&self) -> Vec<Uuid> {
        self.0.sessions.lock().chats()
    }

    /// Returns whether there is such a guest.
    pub fn decide(&self, chat: Uuid, guest: Uuid, decision: Decision) -> bool {
        self.act_if(|sessions| sessions.decide(now(), chat, guest, decision))
    }

    /// Gives a guest something that only they can open. Returns whether they are there and were let in.
    pub fn tell(&self, chat: Uuid, guest: Uuid, room: Bytes) -> bool {
        self.act_if(|sessions| sessions.tell(now(), chat, guest, room))
    }

    fn act_if(&self, what: impl FnOnce(&mut Sessions) -> Option<Vec<Act>>) -> bool {
        let mut is_there = false;
        Inner::act(&self.0, |sessions| {
            let acts = what(sessions);
            is_there = acts.is_some();
            acts.unwrap_or_default()
        });
        is_there
    }

    /// To be called whenever somebody came into a call or left it.
    pub fn look_at_calls(&self, going: &[Going]) {
        Inner::act(&self.0, |sessions| sessions.look_at_calls(now(), going));
    }
}

impl Inner {
    fn arrived(this: &Arc<Self>, browser: [u8; 32], packet: &[u8]) {
        Self::act(this, |sessions| sessions.arrived(now(), browser, packet));
        this.came.notify_one();
    }

    fn act(this: &Arc<Self>, what: impl FnOnce(&mut Sessions) -> Vec<Act>) {
        let acts = what(&mut this.sessions.lock());
        Self::carry_out(this, acts);
    }

    fn carry_out(this: &Arc<Self>, acts: Vec<Act>) {
        for act in acts {
            match act {
                Act::Send { to, packet } => {
                    if let Some(door) = this.doors.lock().get(&to) {
                        door.send_replace(Some(packet));
                    }
                }
                Act::Changed { chat } => _ = this.setup.changed.send(chat),
                Act::Join { chat, guest, part, offer } => {
                    let this = this.clone();
                    tokio::spawn(async move {
                        let answer = this.join(chat, guest, part, offer).await;
                        let acts = this.sessions.lock().joined(now(), guest, part, answer);
                        Self::carry_out(&this, acts);
                    });
                }
                Act::Leave { chat, guest } => this.setup.calls.leave_guest(chat, guest),
            }
        }
    }

    async fn join(&self, chat: Uuid, guest: Uuid, part: Part, offer: serde_json::Value) -> Result<String, RelayError> {
        let offer = serde_json::from_value(offer).map_err(|error| RelayError::Terms(error.to_string()))?;
        let mut servers: Vec<SocketAddr> = Vec::new();
        for server in &self.setup.servers {
            // The system remembers the answer.
            servers.extend(lookup_host(server).await.into_iter().flatten().find(SocketAddr::is_ipv4));
        }
        self.setup.calls.join_guest(JoiningGuest { chat, guest, part, offer, servers }).await
    }
}
