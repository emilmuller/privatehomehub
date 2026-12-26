//! Signing in on a page, on a computer that may be somebody else's.
//!
//! The page starts without knowing anything: not which home somebody wants to get to, and not who they are. Whoever looks
//! at it learns nothing either. Everything it gets to know stays in its memory and is gone with it.
//!
//! There are two ways in: a passkey, which says itself which hub it is for, and an [`Approval`] on another device.

use hub_approval::{Asked, Waiting};
use hub_crypto::{account::AccountKey, away::AwayKey, device::DeviceKey};
use hub_protocol::NewDevice;
use hub_reach::Reach;

use crate::{Error, Hub, Session, hub::this_device, road::Whereabouts};

/// What this page is to a hub, if it gets in.
struct Page {
    device_key: DeviceKey,
    away_key: AwayKey,
}

impl Page {
    fn new() -> Self {
        let device_key = DeviceKey::generate();
        Self { away_key: AwayKey::of_device(&device_key), device_key }
    }

    fn device(&self) -> NewDevice {
        this_device(&self.device_key, &self.away_key)
    }
}

/// A page that shows a code, which somebody types into the app on a device where they are signed in.
pub struct Approval {
    page: Page,
    waiting: Waiting,
}

impl Approval {
    /// `reach` says where the app looks for this page.
    pub async fn start(reach: &Reach) -> Result<Self, Error> {
        Ok(Self { page: Page::new(), waiting: Waiting::start(reach).await? })
    }

    /// Good for [`hub_approval::GOOD_FOR`].
    pub fn code(&self) -> &str {
        self.waiting.code()
    }

    /// Waits until somebody has typed the code.
    pub async fn asked(self) -> Result<Deciding, Error> {
        let Self { page, waiting } = self;
        Ok(Deciding { asked: waiting.asked(&page.device()).await?, page })
    }
}

/// Somebody looks at the app and decides whether to let this page in.
pub struct Deciding {
    page: Page,
    asked: Asked,
}

impl Deciding {
    /// The app shows the same two digits.
    pub fn digits(&self) -> &str {
        self.asked.digits()
    }

    /// Nothing if they do not want it.
    pub async fn answer(self) -> Result<Option<Session>, Error> {
        let Some(allowed) = self.asked.answer().await? else { return Ok(None) };
        let account_key = AccountKey::from_bytes(&allowed.account_key.0).map_err(|_| Error::Protocol)?;
        let Page { device_key, away_key } = self.page;
        let whereabouts = Whereabouts { place: Some(allowed.place.clone()), name: Some(away_key), addresses: vec![] };
        let hub = Hub::reach(whereabouts, allowed.hub).await?;
        Ok(Some(Session::new(hub, allowed.signed_in.clone(), device_key, account_key, None)))
    }
}

#[cfg(target_family = "wasm")]
pub use passkey::sign_in_with_passkey;

/// Only a page asks for a passkey without a hub.
#[cfg(target_family = "wasm")]
mod passkey {
    use hub_crypto::passkey::{challenge, export_key};
    use hub_passkey::{Error as Trouble, browser};
    use hub_protocol::{
        Place, SignedIn,
        passkeys::{BrowserLogin, PasskeyAnswer, RP_ID, SECRET_FOR, Whose},
    };
    use jiff::Timestamp;

    use super::*;
    use crate::{
        hub::{read, url},
        road::to_sign_in,
    };

    /// Signs in whoever a passkey belongs to, at the hub that it is for. `now` is the time, as far as the page knows it.
    pub async fn sign_in_with_passkey(now: Timestamp, reach: &Reach) -> Result<Session, Error> {
        let page = Page::new();
        let signed = browser::ask(RP_ID, &challenge(&page.device_key.public_key(), now), SECRET_FOR).await?;
        let answer = signed.answer;
        let whose = answer.user.and_then(|user| Whose::read(&user)).ok_or(Error::NoPasskey)?;
        let secret = answer.secret.ok_or(Trouble::NoSecret)?;

        let place: Place = reach.place_of(whose.hub.ok_or(Error::OlderPasskey)?);
        let (http, learned) = to_sign_in(&page.away_key, place.clone()).await?;
        let login = BrowserLogin {
            at: now,
            answer: PasskeyAnswer {
                credential_id: answer.credential_id.into(),
                person: whose.person,
                client_data: signed.client_data.into(),
                authenticator_data: answer.authenticator_data.into(),
                signature: answer.signature.into(),
                device: page.device(),
            },
        };
        let signed_in: SignedIn = read(http.post(url("hub", "/browser/passkey")).json(&login).send().await?).await?;
        // Nobody else can have locked the key like this, so this is the hub that the passkey was made at.
        let key = learned.get().ok_or(Error::Protocol)?;
        let account_key = AccountKey::unwrap(&signed_in.wrapped_account_key.0, &export_key(&secret, &key))
            .map_err(|_| Error::NotTheHub)?;
        // It has the same name as the way that follows, and a relay knows only one with a name.
        drop(http);
        let whereabouts = Whereabouts { addresses: vec![], place: Some(place), name: Some(page.away_key) };
        let hub = Hub::reach(whereabouts, key).await?;
        Ok(Session::new(hub, signed_in, page.device_key, account_key, None))
    }
}
