//! The keys of the networks. Whoever has them controls every device of the home, so they are in a safe that only opens for
//! the user who runs the smart home, on this computer.

use std::{
    path::Path,
    sync::mpsc::{RecvTimeoutError, Sender, channel},
    time::Duration,
};

use data_encoding::BASE64;
use hub_blobs::Key;
use hub_matter::{Keys, Memory, bridge};
use hub_protocol::house::Wifi;
use hub_safe::Safe;
use hub_thread::Saved;
use uuid::Uuid;
use zeroize::Zeroizing;

const MATTER: &str = "matter/keys";
const SESSIONS: &str = "matter/sessions";
/// Only there while no smart home runs.
const CONNECTIONS: &str = "matter/connections";
const THREAD: &str = "thread/network";
const REMEMBERED: &str = "thread/remembered";
const WIFI: &str = "wifi/network";
/// What the hub is for other apps.
const BRIDGE: &str = "matter/bridge";
/// The node writes several things in a row, and each takes a moment.
const TOGETHER: Duration = Duration::from_millis(250);

#[derive(Clone)]
pub struct Secrets(Safe);

impl Secrets {
    pub fn open(folder: &Path) -> anyhow::Result<Self> {
        // The safe takes the recovery key for the case that it comes out of a backup. The hub has done that already.
        Ok(Self(Safe::open(folder.join("safe"), &Key::generate()?)?))
    }

    /// Those of the Matter network, if there is one.
    pub fn matter(&self) -> anyhow::Result<Option<Keys>> {
        Ok(self.0.get(MATTER)?.map(|text| Keys::from_text(&text)).transpose()?)
    }

    /// The devices of another network remember nothing of this one.
    pub fn keep_matter(&self, keys: &Keys) -> anyhow::Result<()> {
        if self.matter().ok().flatten().is_none_or(|known| known != *keys) {
            self.0.remove(SESSIONS)?;
            self.0.remove(CONNECTIONS)?;
        }
        Ok(self.0.put(MATTER, &keys.to_text())?)
    }

    /// The dataset of the Thread network, if there is one.
    pub fn thread(&self) -> anyhow::Result<Option<Zeroizing<Vec<u8>>>> {
        let text = self.0.get(THREAD)?;
        Ok(text.map(|text| BASE64.decode(text.as_bytes())).transpose()?.map(Zeroizing::new))
    }

    /// Another network makes everything that was remembered of the last one useless.
    pub fn keep_thread(&self, dataset: &[u8]) -> anyhow::Result<()> {
        if self.thread()?.is_none_or(|known| known.as_slice() != dataset) {
            self.0.remove(REMEMBERED)?;
        }
        Ok(self.0.put(THREAD, &Zeroizing::new(BASE64.encode(dataset)))?)
    }

    /// The Wi-Fi network that the last new device was brought into.
    pub fn wifi(&self) -> anyhow::Result<Option<Wifi>> {
        Ok(self.0.get(WIFI)?.map(|text| serde_json::from_str(&text)).transpose()?)
    }

    pub fn keep_wifi(&self, wifi: &Wifi) -> anyhow::Result<()> {
        Ok(self.0.put(WIFI, &Zeroizing::new(serde_json::to_string(wifi)?))?)
    }

    /// What other apps know the hub by. It is made when somebody wants to use it in one for the first time.
    pub fn bridge(&self) -> anyhow::Result<bridge::Kept> {
        if let Some(text) = self.0.get(BRIDGE)? {
            return Ok(serde_json::from_str(&text)?);
        }
        let new = bridge::Kept::default();
        self.0.put(BRIDGE, &Zeroizing::new(serde_json::to_string(&new)?))?;
        Ok(new)
    }

    /// Writes that down whenever it changes.
    pub fn keep_bridge(&self) -> impl Fn(&bridge::Kept) + Send + 'static {
        let says = self.keep_writing(BRIDGE, |kept: &bridge::Kept| Ok(Zeroizing::new(serde_json::to_string(kept)?)));
        move |kept| drop(says.send(kept.clone()))
    }

    fn place_of_player(id: Uuid) -> String {
        format!("players/{id}")
    }

    /// What a TV gave this home when somebody allowed it there.
    pub fn player(&self, id: Uuid) -> anyhow::Result<Option<hub_tv::Secret>> {
        Ok(self.0.get(&Self::place_of_player(id))?.map(|text| hub_tv::Secret::new(text.as_str())))
    }

    pub fn keep_player(&self, id: Uuid, secret: Option<&hub_tv::Secret>) -> anyhow::Result<()> {
        let place = Self::place_of_player(id);
        match secret {
            Some(secret) => self.0.put(&place, secret.reveal())?,
            None => self.0.remove(&place)?,
        }
        Ok(())
    }

    /// What this node was in the Thread network, and how far it has counted.
    pub fn remembered(&self) -> anyhow::Result<Saved> {
        let text = self.0.get(REMEMBERED)?;
        Ok(text.map(|text| serde_json::from_str(&text)).transpose()?.unwrap_or_default())
    }

    /// Joins the Thread network as somebody new. After a restore, this node would count from where it was in the backup,
    /// and the others ignore that. The old hub may also still be there under the same address. What the devices remember
    /// is newer than the backup as well.
    pub fn join_anew(&self) -> anyhow::Result<()> {
        if let Some(dataset) = self.remembered()?.dataset() {
            self.0.put(THREAD, &Zeroizing::new(BASE64.encode(dataset)))?;
        }
        self.0.remove(SESSIONS)?;
        Ok(self.0.remove(REMEMBERED)?)
    }

    /// Writes that down whenever it changes.
    pub fn remember(&self) -> hub_thread::Keep {
        let to_text = |saved: &Saved| Ok(Zeroizing::new(serde_json::to_string(saved)?));
        let says = self.keep_writing(REMEMBERED, to_text);
        Box::new(move |saved| drop(says.send(saved.clone())))
    }

    /// What the home and its devices have agreed on, so that none of them has to prove again who it is after a restart.
    pub fn sessions(&self) -> Memory {
        let text = self.0.get(SESSIONS).inspect_err(|error| tracing::warn!(%error, "No device is remembered"));
        let known = text.ok().flatten().and_then(|text| BASE64.decode(text.as_bytes()).ok()).unwrap_or_default();
        let to_text = |all: &Zeroizing<Vec<u8>>| Ok(Zeroizing::new(BASE64.encode(all)));
        let says = self.keep_writing(SESSIONS, to_text);
        let connections = self.connections().unwrap_or_else(|error| {
            tracing::warn!(%error, "Every device has to connect again");
            Zeroizing::default()
        });
        Memory { known: known.into(), connections, keep: Box::new(move |all| drop(says.send(all))) }
    }

    /// Nobody may go on with the same connections twice, so they are gone before anybody does.
    fn connections(&self) -> anyhow::Result<Zeroizing<Vec<u8>>> {
        let Some(text) = self.0.get(CONNECTIONS)? else { return Ok(Zeroizing::default()) };
        self.0.remove(CONNECTIONS)?;
        Ok(BASE64.decode(text.as_bytes())?.into())
    }

    /// Lets the next start go on with the connections to the devices, as if there had been no break.
    pub fn keep_connections(&self, connections: &[u8]) -> anyhow::Result<()> {
        Ok(self.0.put(CONNECTIONS, &Zeroizing::new(BASE64.encode(connections)))?)
    }

    /// Writes down the newest of what comes, on a thread of its own: whoever says it can't wait for a disk.
    fn keep_writing<T: Send + 'static>(
        &self,
        place: &'static str,
        to_text: impl Fn(&T) -> anyhow::Result<Zeroizing<String>> + Send + 'static,
    ) -> Sender<T> {
        let (says, said) = channel::<T>();
        let safe = self.0.clone();
        std::thread::spawn(move || {
            while let Ok(mut newest) = said.recv() {
                let is_over = loop {
                    match said.recv_timeout(TOGETHER) {
                        Ok(newer) => newest = newer,
                        Err(end) => break end == RecvTimeoutError::Disconnected,
                    }
                };
                if let Err(error) = to_text(&newest).and_then(|text| Ok(safe.put(place, &text)?)) {
                    tracing::error!(%error, "Can't save {place}");
                }
                if is_over {
                    return;
                }
            }
        });
        says
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_belong_to_the_keys() {
        let folder = tempfile::tempdir().unwrap();
        let secrets = Secrets::open(folder.path()).unwrap();
        let keys = Keys::new().unwrap();
        secrets.keep_matter(&keys).unwrap();
        let Memory { known, connections, keep } = secrets.sessions();
        assert!(known.is_empty() && connections.is_empty());
        keep(vec![1, 2].into());
        keep(vec![1, 2, 3].into());
        let is_kept = |wanted: &[u8]| {
            (0..100).any(|_| {
                std::thread::sleep(Duration::from_millis(50));
                **secrets.sessions().known == *wanted
            })
        };
        assert!(is_kept(&[1, 2, 3]));
        secrets.keep_matter(&keys).unwrap();
        assert!(is_kept(&[1, 2, 3]));
        secrets.keep_matter(&Keys::new().unwrap()).unwrap();
        assert!(secrets.sessions().known.is_empty());
    }

    #[test]
    fn connections_go_on_once() {
        let folder = tempfile::tempdir().unwrap();
        let secrets = Secrets::open(folder.path()).unwrap();
        secrets.keep_matter(&Keys::new().unwrap()).unwrap();
        secrets.keep_connections(&[1, 2]).unwrap();
        let again = Secrets::open(folder.path()).unwrap();
        assert_eq!(**again.sessions().connections, [1, 2]);
        assert!(again.sessions().connections.is_empty());
        assert!(Secrets::open(folder.path()).unwrap().sessions().connections.is_empty());
        secrets.keep_connections(&[1, 2]).unwrap();
        secrets.keep_matter(&Keys::new().unwrap()).unwrap();
        assert!(secrets.sessions().connections.is_empty(), "those of other keys");
    }
}
