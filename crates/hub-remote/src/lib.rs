//! The remote control of a TV or a speaker for any phone at home. Somebody scans a code in the app, and the phone opens the
//! remote control in its browser, without an account and without an app.
//!
//! Each device has at most one code, whoever made it. Everybody in the home can see that there is one and turn it off. It
//! ends in a secret that the hub works out from the id of the code and a key of its own. So the hub can show it again, and
//! the file with the codes opens nothing.
//!
//! - `page/` is the page, plain files that are a part of the hub. It is the same for every device and says nothing about
//!   the home.
//! - [`door`] hands it out on a port of its own, which is only open while there is a code, and only for devices at home.
//!   Whoever comes through it can use the one device that their code is for, like with the remote control that came with it.
//! - [`seal`] protects what the page and the hub say to each other.

mod door;
mod routes;
pub mod seal;

use std::{
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use data_encoding::BASE64URL_NOPAD;
use hub_home::{Doer, Entry, Journal};
use hub_live::{Changed, Live, To};
use hub_plugins::{Plugins, PluginsError};
use hub_primitives::derive;
use hub_protocol::house::{Device, DeviceKind, HOUSE, PHONE_REMOTES, PhoneRemote};
use hub_web::visitors::Visitors;
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::{net::TcpListener, sync::watch, task::AbortHandle};
use uuid::Uuid;
use zeroize::Zeroizing;

pub use crate::routes::router;

const SALT: &[u8] = b"private home hub, a phone as a remote control, version 1";
/// In front of the secret.
const VERSION: u8 = 1;
const FILE: &str = "remotes.json";
/// The first one that is free, and then always the same, because people put the page on their home screen. Several hubs
/// can run on one computer.
const PORTS: std::ops::Range<u16> = 7450..7470;
/// How exactly people see when a code was used.
const USED: SignedDuration = SignedDuration::from_mins(1);
const TRIES_AGAIN: Duration = Duration::from_secs(60);
/// A family has a few phones, and each page needs one connection.
const TALKS: usize = 64;
const TALKS_OF_ONE_PHONE: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    /// Words for people.
    #[error("{0}")]
    Refused(&'static str),
    #[error(transparent)]
    Plugins(#[from] PluginsError),
    #[error("phones can't be let in: {0}")]
    Door(#[from] std::io::Error),
}

type Result<T, E = RemoteError> = std::result::Result<T, E>;

/// The codes that there are. Cheap to clone.
#[derive(Clone)]
pub struct Remotes(Arc<Inner>);

struct Inner {
    plugins: Plugins,
    live: Live,
    journal: Journal,
    file: PathBuf,
    secret: Zeroizing<[u8; 32]>,
    kept: Mutex<Kept>,
    /// Another one whenever there is a code more or less.
    changed: watch::Sender<()>,
    visitors: Visitors,
    door: tokio::sync::Mutex<Option<Door>>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    port: Option<u16>,
    codes: Vec<Code>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Code {
    id: Uuid,
    device: Uuid,
    since: Timestamp,
    #[serde(default)]
    used_at: Option<Timestamp>,
}

struct Door {
    port: u16,
    serves: AbortHandle,
}

impl Drop for Door {
    fn drop(&mut self) {
        self.serves.abort();
    }
}

/// Whether there is something on it that a phone can do.
fn is_for(device: &Device) -> bool {
    device.kind == DeviceKind::Media && door::MAY.iter().any(|command| device.can(command))
}

impl Remotes {
    /// Keeps the codes in the `folder`. `secret` is what the secrets in them are worked out from.
    pub fn open(
        folder: PathBuf,
        secret: [u8; 32],
        plugins: Plugins,
        live: Live,
        journal: Journal,
    ) -> std::io::Result<Self> {
        std::fs::create_dir_all(&folder)?;
        let file = folder.join(FILE);
        let kept = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|error| {
                tracing::error!(%error, "The codes for phones can't be read");
                Kept::default()
            }),
            Err(_) => Kept::default(),
        };
        Ok(Self(Arc::new(Inner {
            plugins,
            live,
            journal,
            file,
            secret: Zeroizing::new(secret),
            kept: Mutex::new(kept),
            changed: watch::Sender::new(()),
            visitors: Visitors::new(TALKS, TALKS_OF_ONE_PHONE),
            door: tokio::sync::Mutex::default(),
        })))
    }

    fn key(&self, code: Uuid) -> Zeroizing<[u8; 32]> {
        derive(SALT, &self.0.secret[..], &[b"key ", &code.as_bytes()[..]].concat())
    }

    fn of_device(&self, device: Uuid) -> Option<Code> {
        self.0.kept.lock().codes.iter().find(|code| code.device == device).cloned()
    }

    fn code(&self, id: Uuid) -> Option<Code> {
        self.0.kept.lock().codes.iter().find(|code| code.id == id).cloned()
    }

    fn show(&self, code: &Code, port: u16) -> Result<PhoneRemote> {
        // Whoever develops without a network can still try it on the same computer.
        let alone = cfg!(debug_assertions).then_some(Ipv4Addr::LOCALHOST);
        let here = hub_entrance::here().into_iter().next().or(alone);
        let here = here.ok_or(RemoteError::Refused("The hub isn't connected to your home network"))?;
        let secret = BASE64URL_NOPAD.encode(&[&[VERSION], &self.key(code.id)[..]].concat());
        let address = format!("http://{}/{}#{secret}", SocketAddr::from((here, port)), code.id.simple());
        Ok(PhoneRemote { address, since: code.since, used_at: code.used_at })
    }

    /// The code of a device, if it has one.
    pub async fn get(&self, device: Uuid) -> Result<Option<PhoneRemote>> {
        let Some(code) = self.of_device(device) else { return Ok(None) };
        let port = self.let_in().await?;
        self.show(&code, port).map(Some)
    }

    /// Makes one. If the device has one already, that one stays.
    pub async fn make(&self, device: Uuid) -> Result<PhoneRemote> {
        let about = self.0.plugins.device(device).await?;
        if !is_for(&about) {
            return Err(RemoteError::Refused("Only a TV or a speaker has a remote control for phones"));
        }
        let port = self.let_in().await?;
        let (mut code, mut is_new) =
            (Code { id: Uuid::new_v4(), device, since: Timestamp::now(), used_at: None }, false);
        // Nothing is made that can't be shown.
        let shown = self.show(&code, port)?;
        self.change(|kept| match kept.codes.iter().find(|code| code.device == device) {
            Some(before) => code = before.clone(),
            None => {
                kept.codes.push(code.clone());
                is_new = true;
            }
        });
        if !is_new {
            return self.show(&code, port);
        }
        self.tell(format!("phone-remote:{device}:on"), format!("Turned on the phone remote for {}", about.name)).await;
        Ok(shown)
    }

    /// The page stops at once on every phone that has it.
    pub async fn end(&self, device: Uuid) {
        let mut is_gone = false;
        self.change(|kept| {
            let before = kept.codes.len();
            kept.codes.retain(|code| code.device != device);
            is_gone = kept.codes.len() < before;
        });
        if !is_gone {
            return;
        }
        if let Ok(about) = self.0.plugins.device(device).await {
            let said = format!("Turned off the phone remote for {}", about.name);
            self.tell(format!("phone-remote:{device}:off"), said).await;
        }
    }

    async fn tell(&self, key: String, title: String) {
        self.0.journal.write(None, Entry::hub(key, title).by(Doer::now().as_ref())).await;
    }

    fn used(&self, id: Uuid) {
        let now = Timestamp::now();
        let is_known = |code: &Code| code.used_at.is_some_and(|at| now.duration_since(at).abs() < USED);
        if self.code(id).is_some_and(|code| !is_known(&code)) {
            self.change(|kept| {
                if let Some(code) = kept.codes.iter_mut().find(|code| code.id == id) {
                    code.used_at = Some(now);
                }
            });
        }
    }

    fn change(&self, change: impl FnOnce(&mut Kept)) {
        let ids = |kept: &Kept| kept.codes.iter().map(|code| code.id).collect::<Vec<_>>();
        let (text, is_other) = {
            let mut kept = self.0.kept.lock();
            let before = ids(&kept);
            change(&mut kept);
            (serde_json::to_vec(&*kept), before != ids(&kept))
        };
        let new = self.0.file.with_extension("new");
        let written = text.map_err(std::io::Error::from).and_then(|text| std::fs::write(&new, text));
        if let Err(error) = written.and_then(|()| std::fs::rename(&new, &self.0.file)) {
            tracing::error!(%error, "The codes for phones can't be saved");
        }
        if is_other {
            self.0.changed.send_replace(());
        }
        self.0.live.tell(To::Everyone, PHONE_REMOTES);
    }

    /// Opens the door for phones, if it isn't open yet, and returns its port.
    async fn let_in(&self) -> std::io::Result<u16> {
        let mut door = self.0.door.lock().await;
        if let Some(door) = door.as_ref().filter(|door| !door.serves.is_finished()) {
            return Ok(door.port);
        }
        let known = self.0.kept.lock().port;
        let mut listener = Err(std::io::ErrorKind::AddrInUse.into());
        for port in known.into_iter().chain(PORTS) {
            listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await;
            if listener.is_ok() {
                break;
            }
        }
        let listener = listener?;
        let port = listener.local_addr()?.port();
        if known != Some(port) {
            self.change(|kept| kept.port = Some(port));
        }
        let routes = door::router(self.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let serves = axum::serve(listener, routes);
        let serves = tokio::spawn(async move {
            if let Err(error) = serves.await {
                tracing::error!(%error, "Phones can't get to the hub any more");
            }
        });
        *door = Some(Door { port, serves: serves.abort_handle() });
        Ok(port)
    }

    /// Forgets the codes of devices that are gone, and keeps the door open as long as there is a code. Never ends.
    pub async fn keep_up(self) {
        let mut news = self.0.live.listen_for_all();
        let mut changed = self.0.changed.subscribe();
        loop {
            changed.mark_unchanged();
            self.forget_old().await;
            if self.0.kept.lock().codes.is_empty() {
                // One that somebody makes right now opens it first.
                let mut door = self.0.door.lock().await;
                if self.0.kept.lock().codes.is_empty() {
                    *door = None;
                }
            } else if let Err(error) = self.let_in().await {
                tracing::error!(%error, "Phones can't be let in");
                tokio::time::sleep(TRIES_AGAIN).await;
                continue;
            }
            let fewer = async {
                while let Some(new) = news.next().await {
                    let has_codes = !self.0.kept.lock().codes.is_empty();
                    let concerns = match &new {
                        Changed::Topics(topics) => topics.contains(HOUSE) && !topics.measured().contains(HOUSE),
                        Changed::Everything => true,
                    };
                    if has_codes && concerns {
                        return;
                    }
                }
                std::future::pending().await
            };
            tokio::select! {
                () = fewer => {}
                _ = changed.changed() => {}
            }
        }
    }

    async fn forget_old(&self) {
        let all = self.0.kept.lock().codes.clone();
        if all.is_empty() {
            return;
        }
        let Ok(devices) = self.0.plugins.devices().await else { return };
        let is_gone = |code: &Code| !devices.iter().any(|device| device.id == code.device);
        if all.iter().any(is_gone) {
            self.change(|kept| kept.codes.retain(|code| !is_gone(code)));
        }
    }
}
