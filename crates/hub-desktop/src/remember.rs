//! What the app remembers between runs. Secrets go in the credential store of the system: Credential Manager on
//! Windows, Keychain on macOS and the Secret Service on Linux. The rest is a small file.

use std::path::PathBuf;

use gpui_kit::{App, Task};
use hub_client::{KnownHub, SavedSession, Session};
use serde::{Deserialize, Serialize};

const CREDENTIAL: &str = "PrivateHomeHub";

pub fn saved_session(cx: &App) -> Task<Option<SavedSession>> {
    let read = cx.read_credentials(CREDENTIAL);
    cx.background_executor().spawn(async move {
        match read.await {
            Ok(Some((_, secret))) => serde_json::from_slice(&secret).ok(),
            Ok(None) => None,
            Err(error) => {
                tracing::warn!("The credential store cannot be read: {error:#}");
                None
            }
        }
    })
}

/// Without a credential store the user has to sign in at the next start. Better that than secrets in a file.
pub fn save_session(session: &Session, cx: &App) -> Task<()> {
    let saved = session.save();
    let secret = serde_json::to_vec(&saved).expect("a session can always be written as JSON");
    let write = cx.write_credentials(CREDENTIAL, saved.username(), &secret);
    cx.background_executor().spawn(async move {
        if let Err(error) = write.await {
            tracing::warn!("The credential store cannot be used: {error:#}");
        }
    })
}

pub fn forget_session(cx: &App) -> Task<()> {
    let delete = cx.delete_credentials(CREDENTIAL);
    cx.background_executor().spawn(async move {
        if let Err(error) = delete.await {
            tracing::warn!("The credential store cannot be changed: {error:#}");
        }
    })
}

/// The hub somebody signed in to last on this device, and as whom.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastHub {
    pub hub: KnownHub,
    pub username: String,
}

impl LastHub {
    pub fn load() -> Option<Self> {
        serde_json::from_slice(&std::fs::read(Self::file()?).ok()?).ok()
    }

    pub fn save(&self) {
        let write = || {
            let file = Self::file().ok_or_else(|| std::io::Error::other("this user has no folder for app data"))?;
            std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
            std::fs::write(file, serde_json::to_vec_pretty(self)?)
        };
        if let Err(error) = write() {
            tracing::warn!(%error, "the address of the hub could not be saved");
        }
    }

    fn file() -> Option<PathBuf> {
        let folder = match std::env::var_os("HOMEHUB_APP_DATA") {
            Some(folder) => folder.into(),
            None => dirs::data_local_dir()?.join("PrivateHomeHub").join("app"),
        };
        Some(folder.join("last-hub.json"))
    }
}
