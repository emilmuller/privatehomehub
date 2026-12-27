//! Getting back into an account with a recovery code, and helping others with that. See [`hub_protocol::recovery`].
//!
//! The code never leaves the devices of the people who have it. The hub only hears what follows from it.

use hub_crypto::{
    account::AccountKey,
    device::DeviceKey,
    recovery::{Recovery as Opens, Share},
};
use hub_messenger::{open_as, seal_for};
use hub_protocol::{
    HubKey, HubLink, LinkDetails, Proof,
    chats::{Address, Contact},
    recovery::{
        ChooseRecoveryContact, Confirm, Confirmed, GiveRecoveryCode, NewRecoveryCode, Recovery, RecoveryCodeMade, RecoveryContact,
        RecoveryDetails,
    },
};
use jiff::Timestamp;
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Hub, ItIsMe, SavedSession, Session, SignUp, hub::Registering};

/// What is in the envelope for a contact.
const SHARE: &str = "private home hub recovery share for a contact v1";

/// A code that was just made. Nobody can see it again later.
#[derive(Clone)]
pub struct NewCode {
    pub code: String,
    /// The same to open or to scan, also from elsewhere.
    pub link: String,
    /// When it works, if it does not yet.
    pub opens_at: Option<Timestamp>,
}

impl NewCode {
    fn of(code: String, made: RecoveryCodeMade) -> Result<Self, Error> {
        let link: HubLink = made.link.parse().map_err(|_| Error::Protocol)?;
        let link = HubLink { recovery_code: Some(code.clone()), ..link }.to_string();
        Ok(Self { code, link, opens_at: made.opens_at })
    }
}

/// Works out what follows from a code, which takes a good part of a second on purpose.
async fn slowly<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Error> {
    hub_tasks::spawn_blocking(work).await.map_err(|_| Error::Protocol)
}

async fn opens(code: &str, hub: HubKey) -> Result<Opens, Error> {
    let code = code.to_owned();
    slowly(move || Opens::of(&code, &hub)).await?.map_err(|_| Error::NotARecoveryCode)
}

impl Session {
    pub async fn recovery(&self) -> Result<Recovery, Error> {
        self.get("/recovery").await
    }

    /// Makes a code for this person to keep. If they have not [confirmed](Self::confirm) that it is them, it takes a
    /// while until it works.
    pub async fn new_recovery_code(&self) -> Result<NewCode, Error> {
        let hub = self.hub().key();
        let (code, opens) = slowly(move || Opens::new(&hub)).await?;
        let new = NewRecoveryCode {
            proof: opens.proof().into(),
            wrapped_account_key: opens.lock(self.account_key()).into(),
        };
        NewCode::of(code, self.post("/recovery/code", &new).await?)
    }

    /// Trusts somebody with helping this person back in. Whether these are really their keys can be checked with the
    /// safety number in a chat with them, because they are the same.
    pub async fn choose_recovery_contact(&self, person: Uuid, days: u16) -> Result<(), Error> {
        let contacts: Vec<Contact> = self.get("/chats/contacts").await?;
        let them = contacts.into_iter().find(|contact| contact.person == Some(person));
        let them = &them.and_then(|contact| contact.identity).ok_or(Error::NeverInApp)?;
        let share = Share::generate();
        let me = self.me().await?.person.id;
        let chosen = ChooseRecoveryContact {
            days,
            sealed_share: seal_for(them, SHARE, me, share.as_bytes()).map_err(|_| Error::Protocol)?,
            wrapped_account_key: share.lock(self.account_key()).into(),
        };
        let path = format!("/recovery/contacts/{person}");
        self.send(Method::PUT, &path, |request| request.json(&chosen)).await.map(drop)
    }

    /// Ends it, whichever of the two this is.
    pub async fn remove_recovery_contact(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/recovery/contacts/{person}"), |request| request).await.map(drop)
    }

    /// Makes a code for somebody who has chosen this person as a contact.
    pub async fn give_recovery_code(&self, whom: &RecoveryContact) -> Result<NewCode, Error> {
        let sealed = whom.sealed_share.as_ref().ok_or(Error::Protocol)?;
        let hub = self.hub().key();
        let me = Address { home: hub, account: self.me().await?.user_id };
        let share = open_as(me, self.account_key(), SHARE, whom.person, sealed).map_err(|error| {
            tracing::error!("What this contact keeps for somebody does not open: {error}");
            Error::Protocol
        })?;
        let share = Share::from_bytes(&share).map_err(|_| Error::Protocol)?;
        let (code, opens) = slowly(move || Opens::new_to_tell(&hub)).await?;
        let given = GiveRecoveryCode { proof: opens.proof().into(), wrapped_share: opens.lock_share(&share).into() };
        NewCode::of(code, self.post(&format!("/recovery/for/{}", whom.person), &given).await?)
    }

    /// Ends a code that somebody else could have asked for.
    pub async fn deny_recovery(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/recovery/requests/{id}"), |request| request).await.map(drop)
    }

    /// Whether they have [confirmed](Self::confirm) a moment ago that it is them, or have just signed in.
    pub async fn is_confirmed(&self) -> Result<bool, Error> {
        let Confirmed { is_confirmed } = self.get("/auth/confirm").await?;
        Ok(is_confirmed)
    }

    /// Shows the hub that it is still them. That counts for some minutes, on this device.
    pub async fn confirm(&self, by: ItIsMe) -> Result<(), Error> {
        let confirm = Confirm { proof: self.proof(by).await? };
        let sent = self.send(Method::POST, "/auth/confirm", |request| request.json(&confirm)).await;
        sent.map(drop).map_err(Error::about_code)
    }

    pub(crate) async fn proof(&self, by: ItIsMe) -> Result<Proof, Error> {
        Ok(match by {
            ItIsMe::Password(password) => {
                let device_key = self.line().device_key();
                Proof::Password(self.hub().prove_password(self.username(), &password, device_key).await?)
            }
            ItIsMe::Passkey(keeper) => Proof::Passkey(self.show_passkey(keeper).await?),
            ItIsMe::RecoveryCode(code) => {
                Proof::RecoveryCode { proof: opens(&code, self.hub().key()).await?.proof().into() }
            }
        })
    }
}

impl Hub {
    /// The link that a typed recovery code stands for. The hub may not know it.
    pub async fn link_of_code(&self, code: &str) -> Result<HubLink, Error> {
        let secret = opens(code, self.key()).await?.proof().into();
        let known = self.known();
        Ok(HubLink {
            addresses: known.addresses,
            hub_key: known.key,
            secret,
            place: None,
            recovery_code: Some(code.trim().into()),
        })
    }

    /// The same with what the hub says about it.
    pub async fn open_code(&self, code: &str) -> Result<(HubLink, LinkDetails), Error> {
        let link = self.link_of_code(code).await?;
        let details = self.inspect(&link).await.map_err(Error::about_code)?;
        Ok((link, details))
    }

    /// Chooses a new password with a recovery code that works. Everything else that opens the account goes on, unless
    /// the other devices are to be signed out. `saved` is what this device has kept of this person, so that the hub knows
    /// it is the same device.
    pub async fn get_back_in(
        &self,
        link: &HubLink,
        password: String,
        sign_out_others: bool,
        saved: Option<&SavedSession>,
    ) -> Result<Session, Error> {
        let details = self.inspect(link).await?;
        let recovery = details.recovery.ok_or(Error::NotARecoveryCode)?;
        let code = link.recovery_code.as_deref().ok_or(Error::NotARecoveryCode)?;
        // Before anything changes, so that nobody chooses a password for an account that then does not open.
        let account_key = account_key(&opens(code, self.key()).await?, &recovery)?;
        let username = details.username.unwrap_or_default();
        let saved = saved.filter(|saved| saved.hub_key() == self.key() && saved.username() == username);
        let device_key = saved.map_or_else(|| Ok(DeviceKey::generate()), SavedSession::device_key)?;
        let with = Registering {
            device_key,
            // A PIN opens the account key that it was chosen with.
            code: saved.and_then(SavedSession::code).filter(|_| account_key.is_some()).cloned(),
            account_key,
            sign_out_others,
        };
        let name = details.person_name.unwrap_or_default();
        let session = self.register(link, SignUp { username, name, password, hub_name: None }, with).await?;
        if let Some(saved) = saved {
            session.uses_passkey_of(saved);
        }
        Ok(session)
    }
}

/// What the hub gave for a code, opened with it. A code from the computer of the hub opens nothing, so the person starts
/// with a new account key.
fn account_key(opens: &Opens, details: &RecoveryDetails) -> Result<Option<AccountKey>, Error> {
    let Some(locked) = &details.wrapped_account_key else { return Ok(None) };
    let key = match &details.wrapped_share {
        Some(share) => opens.unlock_share(&share.0).and_then(|share| share.unlock(&locked.0)),
        None => opens.unlock(&locked.0),
    };
    key.map(Some).map_err(|_| Error::Protocol)
}
