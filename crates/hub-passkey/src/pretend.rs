//! Passkeys that only exist in this program. The one who has them always agrees.
//!
//! They come from the passkeys of 1Password, so that not everything in a test is our own understanding of the standard.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use aws_lc_rs::digest::{SHA256, digest};
use futures::executor::block_on;
use passkey_authenticator::{
    Authenticator as Software, CredentialStore, DiscoverabilitySupport, StoreInfo, UiHint, UserCheck,
    UserValidationMethod, extensions::HmacSecretConfig,
};
use passkey_crypto::aws_lc_rs::AwsLcRsBackend;
use passkey_types::{
    Passkey,
    ctap2::{
        Aaguid, Ctap2Error, StatusCode,
        extensions::{AuthenticatorPrfInputs, AuthenticatorPrfValues},
        get_assertion, make_credential,
    },
    webauthn::{PublicKeyCredentialDescriptor, PublicKeyCredentialParameters, PublicKeyCredentialType},
};
use zeroize::Zeroizing;

use crate::{Answer, Ask, Authenticator, Created, Error, Kept, KeptBy, New, Secret};

/// Something that keeps passkeys on this computer. Clones keep the same ones.
#[derive(Clone, Default)]
pub struct Pretend {
    pub passkeys: Arc<Mutex<Vec<Passkey>>>,
    /// Only tells a secret when somebody signs in, as many do.
    pub is_slow_to_tell: bool,
    /// Has no secrets at all, like Windows Hello before 2026.
    pub has_no_secrets: bool,
    /// Has one for every website that asks.
    pub has_all: bool,
}

impl Pretend {
    fn passkeys(&self) -> MutexGuard<'_, Vec<Passkey>> {
        self.passkeys.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn software(&self) -> Software<Self, Agrees, AwsLcRsBackend> {
        let software = Software::new(Aaguid::new_empty(), self.clone(), Agrees, AwsLcRsBackend);
        let secrets = HmacSecretConfig::new_with_uv_only();
        match (self.has_no_secrets, self.is_slow_to_tell) {
            (true, _) => software,
            (false, true) => software.hmac_secret(secrets),
            (false, false) => software.hmac_secret(secrets.enable_on_make_credential()),
        }
    }
}

impl Authenticator for Pretend {
    fn create(&self, new: &New<'_>) -> Result<Created, Error> {
        if self.passkeys().iter().any(|one| new.known.iter().any(|known| one.credential_id[..] == known[..])) {
            return Err(Error::AlreadyThere);
        }
        let secret_for = AuthenticatorPrfInputs { eval: Some(salt(new.secret_for)), eval_by_credential: None };
        let request = make_credential::Request {
            client_data_hash: hash(new.client_data),
            rp: make_credential::PublicKeyCredentialRpEntity { id: new.rp_id.into(), name: Some(new.rp_name.into()) },
            user: passkey_types::webauthn::PublicKeyCredentialUserEntity {
                id: new.user.to_vec().into(),
                name: new.username.into(),
                display_name: new.name.into(),
            },
            pub_key_cred_params: PublicKeyCredentialParameters::default_algorithms(),
            exclude_list: named(new.known),
            extensions: Some(make_credential::ExtensionInputs {
                hmac_secret: Some(true),
                prf: Some(secret_for),
                ..Default::default()
            }),
            options: make_credential::Options { rk: true, up: true, uv: true },
            pin_auth: None,
            pin_protocol: None,
        };
        let created = block_on(self.software().make_credential(request)).map_err(refusal)?;
        let secrets = created.unsigned_extension_outputs.as_ref().and_then(|outputs| outputs.prf.as_ref());
        if !secrets.is_some_and(|secrets| secrets.enabled) {
            return Err(Error::NoSecret);
        }
        let secret = secrets.and_then(|secrets| secrets.results.as_ref()).map(secret);
        let credential = created.auth_data.attested_credential_data.as_ref();
        let credential_id = credential.ok_or(Error::Failed("no credential".into()))?.credential_id().to_vec();
        Ok(Created {
            credential_id,
            attestation: created.as_webauthn_bytes().into(),
            kept_by: KeptBy::ThisComputer,
            secret,
        })
    }

    fn kept(&self, rp_id: &str) -> Option<Vec<Kept>> {
        let all = self.passkeys();
        let of_app = all.iter().filter(|one| one.rp_id == rp_id);
        let kept = of_app.map(|one| Kept {
            credential_id: one.credential_id.to_vec(),
            user: one.user_handle.as_ref().map_or_else(Vec::new, |user| user.to_vec()),
        });
        Some(kept.collect())
    }

    fn forget(&self, credential_id: &[u8]) {
        self.passkeys().retain(|one| one.credential_id[..] != *credential_id);
    }

    fn ask(&self, ask: &Ask<'_>) -> Result<Answer, Error> {
        if ask.is_elsewhere {
            return Err(Error::Cancelled);
        }
        if self.has_all && ask.only.is_empty() && !self.passkeys().iter().any(|one| one.rp_id == ask.rp_id) {
            self.create(&New {
                rp_id: ask.rp_id,
                rp_name: ask.rp_id,
                user: b"made up",
                username: "made up",
                name: "Made up",
                client_data: b"{}",
                known: &[],
                secret_for: b"",
            })?;
        }
        let secret_for = ask
            .secret_for
            .map(|secret_for| AuthenticatorPrfInputs { eval: Some(salt(secret_for)), eval_by_credential: None });
        let request = get_assertion::Request {
            rp_id: ask.rp_id.into(),
            client_data_hash: hash(ask.client_data),
            allow_list: named(ask.only),
            extensions: Some(get_assertion::ExtensionInputs { hmac_secret: None, prf: secret_for }),
            options: get_assertion::Options { up: true, uv: true },
            pin_auth: None,
            pin_protocol: None,
        };
        let answer = block_on(self.software().get_assertion(request)).map_err(refusal)?;
        let secrets = answer.unsigned_extension_outputs.and_then(|outputs| outputs.prf);
        Ok(Answer {
            credential_id: answer.credential.ok_or(Error::Failed("no credential".into()))?.id.into(),
            user: answer.user.map(|user| user.id.into()),
            authenticator_data: answer.auth_data.to_vec(),
            signature: answer.signature.into(),
            secret: secrets.map(|secrets| secret(&secrets.results)),
        })
    }
}

fn hash(bytes: &[u8]) -> passkey_types::Bytes {
    digest(&SHA256, bytes).as_ref().to_vec().into()
}

/// What a browser or Windows makes of the question before anything that keeps passkeys sees it.
fn salt(secret_for: &[u8]) -> AuthenticatorPrfValues {
    let salt = digest(&SHA256, &[b"WebAuthn PRF\0", secret_for].concat());
    AuthenticatorPrfValues { first: salt.as_ref().try_into().expect("SHA-256 has 32 bytes"), second: None }
}

fn secret(values: &AuthenticatorPrfValues) -> Secret {
    Zeroizing::new(values.first.to_vec())
}

fn named(ids: &[Vec<u8>]) -> Option<Vec<PublicKeyCredentialDescriptor>> {
    let one = |id: &Vec<u8>| PublicKeyCredentialDescriptor {
        ty: PublicKeyCredentialType::PublicKey,
        id: id.clone().into(),
        transports: None,
    };
    (!ids.is_empty()).then(|| ids.iter().map(one).collect())
}

fn refusal(code: StatusCode) -> Error {
    if code == Ctap2Error::CredentialExcluded.into() {
        Error::AlreadyThere
    } else if code == Ctap2Error::NoCredentials.into() {
        Error::Cancelled
    } else {
        Error::Failed(format!("{code:?}"))
    }
}

#[async_trait]
impl CredentialStore for Pretend {
    type PasskeyItem = Passkey;

    async fn find_credentials(
        &self,
        ids: Option<&[PublicKeyCredentialDescriptor]>,
        rp_id: &str,
        _: Option<&[u8]>,
    ) -> Result<Vec<Passkey>, StatusCode> {
        let is_meant = |one: &&Passkey| {
            one.rp_id == rp_id && ids.is_none_or(|ids| ids.iter().any(|id| id.id == one.credential_id))
        };
        // The newest first, which is the one that gets picked.
        let found: Vec<Passkey> = self.passkeys().iter().rev().filter(is_meant).cloned().collect();
        if found.is_empty() { Err(Ctap2Error::NoCredentials.into()) } else { Ok(found) }
    }

    async fn save_credential(
        &mut self,
        passkey: Passkey,
        _: make_credential::PublicKeyCredentialUserEntity,
        _: make_credential::PublicKeyCredentialRpEntity,
        _: make_credential::Options,
    ) -> Result<(), StatusCode> {
        self.passkeys().push(passkey);
        Ok(())
    }

    async fn update_credential(&mut self, passkey: &Passkey) -> Result<(), StatusCode> {
        let mut all = self.passkeys();
        if let Some(known) = all.iter_mut().find(|known| known.credential_id == passkey.credential_id) {
            *known = passkey.clone();
        }
        Ok(())
    }

    async fn get_info(&self) -> StoreInfo {
        StoreInfo { discoverability: DiscoverabilitySupport::ForcedDiscoverable }
    }
}

struct Agrees;

#[async_trait]
impl UserValidationMethod for Agrees {
    type PasskeyItem = Passkey;

    async fn check_user<'a>(
        &self,
        _: UiHint<'a, Passkey>,
        presence: bool,
        verification: bool,
    ) -> Result<UserCheck, Ctap2Error> {
        Ok(UserCheck { presence, verification })
    }

    fn is_presence_enabled(&self) -> bool {
        true
    }

    fn is_verification_enabled(&self) -> Option<bool> {
        Some(true)
    }
}
