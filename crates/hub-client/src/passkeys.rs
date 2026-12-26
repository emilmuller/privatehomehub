//! Signing in with Windows Hello, a phone or a security key. See [`hub_protocol::passkeys`] for how that works with a
//! hub at home.

use std::sync::Arc;

use hub_crypto::{account::AccountKey, away::AwayKey, device::DeviceKey, passkey::export_key};
use hub_passkey::{Ask, Authenticator, Error as Trouble, KeptBy, New, Verifies};
use hub_protocol::{
    Bytes, HubKey, SignedIn,
    ai::browser::{self, PasskeyAsk},
    passkeys::{
        NewPasskeyFinish, NewPasskeyStarted, Passkey, PasskeyAnswer, PasskeyLoginFinish, PasskeyLoginStarted, RP_ID,
        RP_NAME, RenamePasskey, SECRET_FOR, Whose, origin,
    },
};
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{Error, Hub, SavedSession, Session, hub::this_device, phone::device_name};

impl Session {
    /// Those that this person can sign in with.
    pub async fn passkeys(&self) -> Result<Vec<Passkey>, Error> {
        self.get("/passkeys").await
    }

    /// Makes one that gets in from now on, on any device. The system asks the person for it.
    pub async fn add_passkey(&self, keeper: Arc<dyn Authenticator>) -> Result<Passkey, Error> {
        let hub = self.hub().key();
        let started: NewPasskeyStarted = self.post("/passkeys", &()).await?;
        let client_data = client_data("webauthn.create", &started.challenge, &hub);
        let signed = client_data.clone();
        let (created, secret) = with_person(move || {
            let known: Vec<Vec<u8>> = started.known.into_iter().map(|id| id.0).collect();
            let mut created = keeper.create(&New {
                rp_id: RP_ID,
                rp_name: RP_NAME,
                user: &started.user.0,
                username: &started.username,
                name: &started.name,
                client_data: &signed,
                known: &known,
                secret_for: SECRET_FOR,
            })?;
            let secret = match created.secret.take() {
                Some(secret) => secret,
                // The hub is not asked here, so it does not matter what gets signed.
                None => {
                    let only = [created.credential_id.clone()];
                    let ask = Ask {
                        rp_id: RP_ID,
                        client_data: &signed,
                        only: &only,
                        is_elsewhere: false,
                        secret_for: Some(SECRET_FOR),
                        verifies: Verifies::Required,
                    };
                    keeper.ask(&ask)?.secret.ok_or(Trouble::NoSecret)?
                }
            };
            Ok((created, secret))
        })
        .await?;
        let finish = NewPasskeyFinish {
            id: started.id,
            name: name(created.kept_by),
            credential_id: created.credential_id.into(),
            client_data: client_data.into(),
            attestation: created.attestation.into(),
            wrapped_account_key: self.account_key().wrap(&export_key(&secret, &hub)).into(),
        };
        let passkey: Passkey = self.post("/passkeys/finish", &finish).await?;
        self.uses_passkey(&passkey.credential_id);
        Ok(passkey)
    }

    /// Asks for one of theirs, to show that it is still them.
    pub(crate) async fn show_passkey(&self, keeper: Arc<dyn Authenticator>) -> Result<PasskeyLoginFinish, Error> {
        let theirs = self.passkeys().await?;
        if theirs.is_empty() {
            return Err(Error::NoPasskeyHere);
        }
        // The one they use here, so that they don't have to pick.
        let only: Vec<Vec<u8>> = match self.passkey_here() {
            Some(here) if theirs.iter().any(|one| one.credential_id == here) => vec![here.0],
            _ => theirs.into_iter().map(|one| one.credential_id.0).collect(),
        };
        let person = self.me().await?.person.id;
        let started: PasskeyLoginStarted = self.post("/auth/passkey/start", &()).await?;
        let client_data = client_data("webauthn.get", &started.challenge, &self.hub().key());
        let signed = client_data.clone();
        let answer = with_person(move || {
            keeper.ask(&Ask {
                rp_id: RP_ID,
                client_data: &signed,
                only: &only,
                is_elsewhere: false,
                secret_for: None,
                verifies: Verifies::Required,
            })
        })
        .await?;
        let device_key = self.line().device_key();
        let answer = PasskeyAnswer {
            credential_id: answer.credential_id.into(),
            person,
            client_data: client_data.into(),
            authenticator_data: answer.authenticator_data.into(),
            signature: answer.signature.into(),
            device: this_device(device_key, &AwayKey::of_device(device_key)),
        };
        Ok(PasskeyLoginFinish { login_id: started.login_id, answer })
    }

    pub async fn rename_passkey(&self, id: Uuid, name: &str) -> Result<(), Error> {
        let rename = RenamePasskey { name: name.into() };
        self.send(Method::PATCH, &format!("/passkeys/{id}"), |request| request.json(&rename)).await.map(drop)
    }

    /// It does not get in any more. If it is on this computer, `keeper` takes it away there too. A phone or a security
    /// key does not hear of it.
    pub async fn remove_passkey(&self, passkey: &Passkey, keeper: Option<Arc<dyn Authenticator>>) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/passkeys/{}", passkey.id), |request| request).await?;
        if self.passkey_here().as_ref() == Some(&passkey.credential_id) {
            self.forget_passkey_here();
        }
        if let Some(keeper) = keeper {
            let id = passkey.credential_id.0.clone();
            with_person(move || Ok(keeper.forget(&id))).await?;
        }
        Ok(())
    }
}

impl Hub {
    /// Signs in whoever a passkey belongs to.
    ///
    /// `known` is what this device has kept of the people who used it with this hub before, so that the hub knows it is
    /// the same device. With `who`, only a passkey of theirs is asked for, as far as this device knows which those are:
    /// all homes share a name among passkeys, so the ones for another home would be offered as well, and look the same.
    /// Otherwise the person picks one, and says with it who they are.
    pub async fn sign_in_with_passkey(
        &self,
        keeper: Arc<dyn Authenticator>,
        known: &[(Uuid, SavedSession)],
        who: Option<Uuid>,
    ) -> Result<Session, Error> {
        let saved_of = |person: Uuid| known.iter().find(|(id, _)| *id == person).map(|(_, saved)| saved);
        let used: Vec<Vec<u8>> =
            who.and_then(saved_of).and_then(SavedSession::passkey).map(|id| id.0.clone()).into_iter().collect();
        let started: PasskeyLoginStarted = self.post("/auth/passkey/start", &()).await?;
        let client_data = client_data("webauthn.get", &started.challenge, &self.key());
        let signed = client_data.clone();
        let answer = with_person(move || {
            let ask = Ask {
                rp_id: RP_ID,
                client_data: &signed,
                only: &used,
                is_elsewhere: false,
                secret_for: Some(SECRET_FOR),
                verifies: Verifies::Required,
            };
            let kept = who.filter(|_| used.is_empty()).and_then(|who| Some((who, keeper.kept(RP_ID)?)));
            let Some((who, kept)) = kept else { return keeper.ask(&ask).map(Some) };
            let is_elsewhere = !kept.is_empty();
            let theirs = kept.into_iter().filter(|one| Whose::read(&one.user).is_some_and(|whose| whose.person == who));
            let theirs: Vec<Vec<u8>> = theirs.map(|one| one.credential_id).collect();
            match keeper.ask(&Ask { only: &theirs, is_elsewhere: is_elsewhere && theirs.is_empty(), ..ask }) {
                Err(Trouble::Cancelled) if theirs.is_empty() => Ok(None),
                answer => answer.map(Some),
            }
        })
        .await?
        .ok_or(Error::NoPasskeyHere)?;
        let whose = answer.user.and_then(|user| Whose::read(&user)).map(|whose| whose.person);
        let person = whose.or(who).ok_or(Error::NoPasskey)?;
        let secret = answer.secret.ok_or(Trouble::NoSecret)?;

        let saved = saved_of(person);
        let device_key = saved.map_or_else(|| Ok(DeviceKey::generate()), SavedSession::device_key)?;
        let credential_id = Bytes(answer.credential_id);
        let finish = PasskeyLoginFinish {
            login_id: started.login_id,
            answer: PasskeyAnswer {
                credential_id: credential_id.clone(),
                person,
                client_data: client_data.into(),
                authenticator_data: answer.authenticator_data.into(),
                signature: answer.signature.into(),
                device: this_device(&device_key, &AwayKey::of_device(&device_key)),
            },
        };
        let signed_in: SignedIn = self.post("/auth/passkey/finish", &finish).await?;
        let account_key = AccountKey::unwrap(&signed_in.wrapped_account_key.0, &export_key(&secret, &self.key()))
            .map_err(|_| Error::NoPasskey)?;
        let code = saved.and_then(|saved| saved.code().cloned());
        let session = self.come_in(signed_in, device_key, account_key, code).await?;
        session.uses_passkey(&credential_id);
        Ok(session)
    }
}

/// Asks the person for their passkey of a website that is open in the browser of their hub.
pub async fn passkey_for_website(
    keeper: Arc<dyn Authenticator>,
    ask: PasskeyAsk,
) -> Result<browser::PasskeyAnswer, Error> {
    if !is_of_its_website(&ask) {
        return Err(Trouble::Failed("this isn't a passkey of the website that is open".into()).into());
    }
    let answer = with_person(move || {
        let only: Vec<Vec<u8>> = ask.only.into_iter().map(|id| id.0).collect();
        keeper.ask(&Ask {
            rp_id: &ask.rp_id,
            client_data: ask.client_data.as_bytes(),
            only: &only,
            is_elsewhere: false,
            secret_for: None,
            verifies: match ask.verifies {
                browser::Verifies::Required => Verifies::Required,
                browser::Verifies::Preferred => Verifies::Preferred,
                browser::Verifies::Discouraged => Verifies::Discouraged,
            },
        })
    })
    .await?;
    Ok(browser::PasskeyAnswer {
        credential_id: answer.credential_id.into(),
        user: answer.user.map(Into::into),
        authenticator_data: answer.authenticator_data.into(),
        signature: answer.signature.into(),
    })
}

/// Whether the website that wants to know who they are is the one that the passkey is for, and only wants to know that.
/// The passkeys that open the hub itself never go to a website.
fn is_of_its_website(ask: &PasskeyAsk) -> bool {
    #[derive(Deserialize)]
    struct Signed<'a> {
        r#type: &'a str,
        origin: &'a str,
    }
    let Ok(Signed { r#type, origin }) = serde_json::from_str(&ask.client_data) else { return false };
    let Some((scheme, host)) = origin.split_once("://") else { return false };
    let host = host.split(':').next().unwrap_or_default();
    let is_here = host == "localhost" || host.ends_with(".localhost");
    r#type == "webauthn.get"
        && (scheme == "https" || is_here)
        && host.strip_suffix(ask.rp_id.as_str()).is_some_and(|before| before.is_empty() || before.ends_with('.'))
        && !ask.rp_id.is_empty()
        && ask.rp_id != RP_ID
}

/// What a browser would write for the website that asks.
fn client_data(kind: &str, challenge: &Bytes, hub: &HubKey) -> Vec<u8> {
    let data = json!({ "type": kind, "challenge": challenge, "origin": origin(hub), "crossOrigin": false });
    data.to_string().into_bytes()
}

/// People take their time, so this gets a thread of its own.
async fn with_person<T: Send + 'static>(ask: impl FnOnce() -> Result<T, Trouble> + Send + 'static) -> Result<T, Error> {
    Ok(hub_tasks::spawn_blocking(ask).await.map_err(|_| Error::Protocol)??)
}

/// Until somebody finds a better one.
fn name(kept_by: KeptBy) -> String {
    match kept_by {
        KeptBy::ThisComputer if cfg!(windows) => format!("Windows Hello on {}", device_name()),
        KeptBy::ThisComputer => device_name(),
        KeptBy::Phone => "Phone".into(),
        KeptBy::SecurityKey => "Security key".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_website_never_gets_a_passkey_of_another_one_or_of_the_hub() {
        let is_fine = |kind: &str, rp_id: &str, origin: &str| {
            let client_data = json!({ "type": kind, "challenge": "abc", "origin": origin, "crossOrigin": false });
            is_of_its_website(&PasskeyAsk {
                id: 1,
                rp_id: rp_id.into(),
                client_data: client_data.to_string(),
                only: vec![],
                verifies: browser::Verifies::default(),
            })
        };
        let get = "webauthn.get";
        assert!(is_fine(get, "example.com", "https://login.example.com"));
        assert!(is_fine(get, "example.com", "https://example.com:8443"));
        assert!(!is_fine(get, "example.com", "https://notexample.com"));
        assert!(!is_fine(get, "example.com", "http://example.com"));
        assert!(!is_fine(get, "", "https://example.com"));
        assert!(!is_fine(get, RP_ID, &format!("https://{RP_ID}")));
        assert!(!is_fine("webauthn.create", "example.com", "https://example.com"));
    }
}
