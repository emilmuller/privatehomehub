//! Signing in on a page, on a computer that may be somebody else's.
//!
//! The page comes from the hub and starts without knowing anything about the home, not even its name, and whoever looks at
//! it learns nothing either. Everything it gets to know stays in its memory and is gone with it.
//!
//! [`Hub::of_this_page`] is where somebody signs in, with their password or with an [`Approval`] on another device.

use hub_crypto::{approval, away::AwayKey, device::DeviceKey};
use hub_protocol::in_browser;

use crate::{Error, Hub, Session, hub::this_device};

#[cfg(target_family = "wasm")]
impl Hub {
    /// The one that serves this page.
    pub async fn of_this_page() -> Result<Self, Error> {
        Self::find("").await
    }
}

/// Shows a code, which somebody types into the app on a device where they are signed in.
pub struct Approval {
    hub: Hub,
    device: DeviceKey,
    code: String,
    seals: approval::Approval,
}

impl Approval {
    pub async fn new(hub: Hub) -> Result<Self, Error> {
        let made = hub_tasks::spawn_blocking(approval::Approval::new).await;
        let (code, seals) = made.map_err(|_| Error::Protocol)?;
        Ok(Self { hub, device: DeviceKey::generate(), code, seals })
    }

    /// Good for [`in_browser::APPROVAL_LASTS`].
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Waits until somebody has typed the code. Nothing if they do not want to let this page in.
    pub async fn answer(self) -> Result<Option<Session>, Error> {
        let Self { hub, device, seals, .. } = self;
        let this = this_device(&device, &AwayKey::of_device(&device));
        let ask = in_browser::AskForApproval { id: seals.id().to_vec().into(), device: this };
        loop {
            match hub.post("/auth/approval", &ask).await? {
                in_browser::Approval::Waiting => {}
                in_browser::Approval::Denied => return Ok(None),
                in_browser::Approval::Allowed { signed_in, account_key } => {
                    let key = seals.open(&account_key.0).map_err(|_| Error::Protocol)?;
                    return hub.come_in(*signed_in, device, key, None).await.map(Some);
                }
            }
        }
    }
}
