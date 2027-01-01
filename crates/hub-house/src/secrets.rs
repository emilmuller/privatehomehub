//! The keys of the networks. Whoever has them controls every device of the home, so they are in a safe that only opens for
//! the user who runs the smart home, on this computer.

use std::{
    path::Path,
    sync::mpsc::{RecvTimeoutError, channel},
    time::Duration,
};

use data_encoding::BASE64;
use hub_blobs::Key;
use hub_matter::Keys;
use hub_protocol::house::Wifi;
use hub_safe::Safe;
use hub_thread::Saved;
use zeroize::Zeroizing;

const MATTER: &str = "matter/keys";
const THREAD: &str = "thread/network";
const REMEMBERED: &str = "thread/remembered";
const WIFI: &str = "wifi/network";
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

    pub fn keep_matter(&self, keys: &Keys) -> anyhow::Result<()> {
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

    /// What this node was in the Thread network, and how far it has counted.
    pub fn remembered(&self) -> anyhow::Result<Saved> {
        let text = self.0.get(REMEMBERED)?;
        Ok(text.map(|text| serde_json::from_str(&text)).transpose()?.unwrap_or_default())
    }

    /// Joins the Thread network as somebody new. After a restore, this node would count from where it was in the backup,
    /// and the others ignore that. The old hub may also still be there under the same address.
    pub fn join_anew(&self) -> anyhow::Result<()> {
        if let Some(dataset) = self.remembered()?.dataset() {
            self.0.put(THREAD, &Zeroizing::new(BASE64.encode(dataset)))?;
        }
        Ok(self.0.remove(REMEMBERED)?)
    }

    /// Writes that down whenever it changes, on a thread of its own: the radio can't wait for a disk.
    pub fn remember(&self) -> hub_thread::Keep {
        let (says, said) = channel::<Saved>();
        let safe = self.0.clone();
        std::thread::spawn(move || {
            while let Ok(mut newest) = said.recv() {
                let is_over = loop {
                    match said.recv_timeout(TOGETHER) {
                        Ok(newer) => newest = newer,
                        Err(end) => break end == RecvTimeoutError::Disconnected,
                    }
                };
                let text = serde_json::to_string(&newest).map(Zeroizing::new);
                let kept = text.map_err(anyhow::Error::from).and_then(|text| Ok(safe.put(REMEMBERED, &text)?));
                if let Err(error) = kept {
                    tracing::error!(%error, "Nothing is remembered of the Thread network");
                }
                if is_over {
                    return;
                }
            }
        });
        Box::new(move |saved| drop(says.send(saved.clone())))
    }
}
