//! Password sign-in with OPAQUE (RFC 9807).
//!
//! The app blinds the password before anything leaves the device. The hub keeps a record it cannot turn back into the
//! password. Both sides also prove to each other that they know the matching halves, over a context that contains the
//! hub's identity key and the device's key. A machine in the middle has another identity key, so sign-in fails there.

use argon2::{Algorithm, Argon2, Params, Version};
use hub_protocol::{HubKey, normalize_password};
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, ClientRegistration, ClientRegistrationFinishParameters,
    CredentialFinalization, CredentialRequest, CredentialResponse, Identifiers, RegistrationRequest,
    RegistrationResponse, RegistrationUpload, Ristretto255, ServerLogin, ServerLoginParameters, ServerRegistration,
    ServerSetup, TripleDh,
};
use rand::rngs::OsRng;
use zeroize::Zeroizing;

use crate::device::DevicePublicKey;

struct Suite;

impl CipherSuite for Suite {
    type OprfCs = Ristretto255;
    type KeyExchange = TripleDh<Ristretto255, sha2::Sha512>;
    type Ksf = Argon2<'static>;
}

/// A secret only the holder of the password can compute. It never leaves the device.
pub type ExportKey = Zeroizing<Vec<u8>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PasswordError {
    /// The password is wrong, or the other side is not the hub it claims to be.
    #[error("wrong password")]
    WrongPassword,
    #[error("malformed sign-in message")]
    Malformed,
}

/// Cost of guessing one password: 64 MiB of memory and three passes, the second recommendation of RFC 9106.
fn stretching() -> Argon2<'static> {
    let params = Params::new(64 * 1024, 3, 4, None).expect("the parameters are valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

fn context(hub: &HubKey, device: &DevicePublicKey) -> Vec<u8> {
    [b"private home hub sign-in v1".as_slice(), &hub.0, &device.thumbprint()].concat()
}

/// The app's side of choosing a password.
pub struct Registration {
    password: Zeroizing<String>,
    state: ClientRegistration<Suite>,
}

pub struct RegistrationResult {
    pub upload: Vec<u8>,
    pub export_key: ExportKey,
}

impl Registration {
    pub fn start(password: &str) -> Result<(Self, Vec<u8>), PasswordError> {
        let password = normalize_password(password);
        let start = ClientRegistration::start(&mut OsRng, password.as_bytes()).map_err(|_| PasswordError::Malformed)?;
        Ok((Self { password, state: start.state }, start.message.serialize().to_vec()))
    }

    /// Deliberately slow. Call it away from the user interface.
    pub fn finish(self, response: &[u8]) -> Result<RegistrationResult, PasswordError> {
        let response = RegistrationResponse::deserialize(response).map_err(|_| PasswordError::Malformed)?;
        let ksf = stretching();
        let result = self
            .state
            .finish(
                &mut OsRng,
                self.password.as_bytes(),
                response,
                ClientRegistrationFinishParameters::new(Identifiers::default(), Some(&ksf)),
            )
            .map_err(|_| PasswordError::Malformed)?;
        Ok(RegistrationResult {
            upload: result.message.serialize().to_vec(),
            export_key: Zeroizing::new(result.export_key.to_vec()),
        })
    }
}

/// The app's side of signing in.
pub struct Login {
    password: Zeroizing<String>,
    state: ClientLogin<Suite>,
}

pub struct LoginResult {
    pub finalization: Vec<u8>,
    pub export_key: ExportKey,
}

impl Login {
    pub fn start(password: &str) -> Result<(Self, Vec<u8>), PasswordError> {
        let password = normalize_password(password);
        let start = ClientLogin::start(&mut OsRng, password.as_bytes()).map_err(|_| PasswordError::Malformed)?;
        Ok((Self { password, state: start.state }, start.message.serialize().to_vec()))
    }

    /// Deliberately slow. Call it away from the user interface.
    ///
    /// `hub` must be the key the connection was actually secured with. That is what exposes an impostor.
    pub fn finish(self, response: &[u8], hub: &HubKey, device: &DevicePublicKey) -> Result<LoginResult, PasswordError> {
        let response = CredentialResponse::deserialize(response).map_err(|_| PasswordError::Malformed)?;
        let ksf = stretching();
        let context = context(hub, device);
        let result = self
            .state
            .finish(
                &mut OsRng,
                self.password.as_bytes(),
                response,
                ClientLoginFinishParameters::new(Some(&context), Identifiers::default(), Some(&ksf)),
            )
            .map_err(|_| PasswordError::WrongPassword)?;
        Ok(LoginResult {
            finalization: result.message.serialize().to_vec(),
            export_key: Zeroizing::new(result.export_key.to_vec()),
        })
    }
}

/// The hub's side. Holds the hub's secret half of every password record, so losing it means every user has to choose
/// a new password.
pub struct PasswordServer {
    setup: ServerSetup<Suite>,
    hub: HubKey,
}

/// What the hub remembers between the two steps of a sign-in.
pub struct PendingLogin {
    state: ServerLogin<Suite>,
    context: Vec<u8>,
}

impl PasswordServer {
    /// Creates the secret for a new hub, to be stored and passed to [`PasswordServer::new`].
    pub fn generate_secret() -> Zeroizing<Vec<u8>> {
        Zeroizing::new(ServerSetup::<Suite>::new(&mut OsRng).serialize().to_vec())
    }

    pub fn new(secret: &[u8], hub: HubKey) -> Result<Self, PasswordError> {
        let setup = ServerSetup::deserialize(secret).map_err(|_| PasswordError::Malformed)?;
        Ok(Self { setup, hub })
    }

    /// `account` must stay the same for the lifetime of the account. Use its id, never the username.
    pub fn register(&self, request: &[u8], account: &[u8]) -> Result<Vec<u8>, PasswordError> {
        let request = RegistrationRequest::deserialize(request).map_err(|_| PasswordError::Malformed)?;
        let start = ServerRegistration::start(&self.setup, request, account).map_err(|_| PasswordError::Malformed)?;
        Ok(start.message.serialize().to_vec())
    }

    /// Turns the app's last registration message into the record to store.
    pub fn record(&self, upload: &[u8]) -> Result<Vec<u8>, PasswordError> {
        let upload = RegistrationUpload::<Suite>::deserialize(upload).map_err(|_| PasswordError::Malformed)?;
        Ok(ServerRegistration::finish(upload).serialize().to_vec())
    }

    /// Without a `record` this produces a convincing answer that can never succeed, so an outsider cannot find out
    /// which accounts exist. `account` should then be derived from the username that was asked for.
    pub fn login(
        &self,
        request: &[u8],
        account: &[u8],
        record: Option<&[u8]>,
        device: &DevicePublicKey,
    ) -> Result<(PendingLogin, Vec<u8>), PasswordError> {
        let request = CredentialRequest::deserialize(request).map_err(|_| PasswordError::Malformed)?;
        let record = record.map(ServerRegistration::deserialize).transpose().map_err(|_| PasswordError::Malformed)?;
        let context = context(&self.hub, device);
        let start = ServerLogin::start(
            &mut OsRng,
            &self.setup,
            record,
            request,
            account,
            ServerLoginParameters { context: Some(&context), identifiers: Identifiers::default() },
        )
        .map_err(|_| PasswordError::Malformed)?;
        let response = start.message.serialize().to_vec();
        Ok((PendingLogin { state: start.state, context }, response))
    }
}

impl PendingLogin {
    /// Succeeds only if the app knew the password.
    pub fn finish(self, finalization: &[u8]) -> Result<(), PasswordError> {
        let finalization = CredentialFinalization::deserialize(finalization).map_err(|_| PasswordError::Malformed)?;
        let parameters = ServerLoginParameters { context: Some(&self.context), identifiers: Identifiers::default() };
        self.state.finish(finalization, parameters).map_err(|_| PasswordError::WrongPassword)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceKey;

    const HUB: HubKey = HubKey([1; 32]);

    fn hub() -> (PasswordServer, Vec<u8>, ExportKey) {
        let hub = PasswordServer::new(&PasswordServer::generate_secret(), HUB).unwrap();
        let (app, request) = Registration::start("correct horse").unwrap();
        let result = app.finish(&hub.register(&request, b"emil").unwrap()).unwrap();
        let record = hub.record(&result.upload).unwrap();
        (hub, record, result.export_key)
    }

    #[test]
    fn the_right_password_signs_in_and_yields_the_same_export_key() {
        let (hub, record, export_key) = hub();
        let device = DeviceKey::generate().public_key();
        let (app, request) = Login::start("correct horse").unwrap();
        let (pending, response) = hub.login(&request, b"emil", Some(&record), &device).unwrap();
        let result = app.finish(&response, &HUB, &device).unwrap();
        assert_eq!(result.export_key, export_key);
        assert_eq!(pending.finish(&result.finalization), Ok(()));
    }

    #[test]
    fn a_wrong_password_an_unknown_user_and_an_impostor_all_look_the_same() {
        let (hub, record, _) = hub();
        let device = DeviceKey::generate().public_key();
        let attempt = |password: &str, record: Option<&[u8]>, seen_hub: HubKey| {
            let (app, request) = Login::start(password).unwrap();
            let (_, response) = hub.login(&request, b"emil", record, &device).unwrap();
            app.finish(&response, &seen_hub, &device).err()
        };
        assert_eq!(attempt("wrong horse", Some(&record), HUB), Some(PasswordError::WrongPassword));
        assert_eq!(attempt("correct horse", None, HUB), Some(PasswordError::WrongPassword));
        assert_eq!(attempt("correct horse", Some(&record), HubKey([2; 32])), Some(PasswordError::WrongPassword));
    }
}
