//! Passkeys of Windows. It shows the windows for Windows Hello, for the code that a phone scans and for security keys.
#![allow(unsafe_code)]

use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    slice,
};

use windows::{
    Win32::{
        Foundation::{HWND, NTE_NOT_FOUND},
        Networking::WindowsWebServices::*,
    },
    core::{BOOL, HSTRING, PCWSTR, w},
};

use crate::{Answer, Ask, Authenticator, Created, Error, Kept, KeptBy, New, Secret, Verifies};

const PUBLIC_KEY: PCWSTR = w!("public-key");
/// How long somebody may look for their phone.
const PATIENCE: u32 = 4 * 60 * 1000;
/// From this version on Windows Hello works out secrets.
const HELLO_HAS_SECRETS: u32 = 8;

pub struct WindowsPasskeys {
    window: isize,
    version: u32,
}

impl WindowsPasskeys {
    pub fn new(window: isize) -> Option<Self> {
        let version = unsafe { WebAuthNGetApiVersionNumber() };
        // Before that nothing works out secrets here.
        (version >= 4).then_some(Self { window, version })
    }

    fn window(&self) -> HWND {
        HWND(self.window as *mut c_void)
    }
}

/// The options as they are from version 8 on, which the `windows` crate does not know yet.
#[repr(C)]
struct NewOptions {
    before: WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS,
    secret_for: *const WEBAUTHN_HMAC_SECRET_SALT,
    hint_count: u32,
    hints: *const PCWSTR,
    third_party_payment: BOOL,
}

/// The same for what comes back, from version 7 of it on.
#[repr(C)]
struct NewCredential {
    before: WEBAUTHN_CREDENTIAL_ATTESTATION,
    secret: *const WEBAUTHN_HMAC_SECRET_SALT,
}

impl Authenticator for WindowsPasskeys {
    fn create(&self, new: &New<'_>) -> Result<Created, Error> {
        let (rp_id, rp_name) = (HSTRING::from(new.rp_id), HSTRING::from(new.rp_name));
        let (username, name) = (HSTRING::from(new.username), HSTRING::from(new.name));
        let rp = WEBAUTHN_RP_ENTITY_INFORMATION {
            dwVersion: WEBAUTHN_RP_ENTITY_INFORMATION_CURRENT_VERSION,
            pwszId: PCWSTR(rp_id.as_ptr()),
            pwszName: PCWSTR(rp_name.as_ptr()),
            pwszIcon: PCWSTR::null(),
        };
        let user = WEBAUTHN_USER_ENTITY_INFORMATION {
            dwVersion: WEBAUTHN_USER_ENTITY_INFORMATION_CURRENT_VERSION,
            cbId: length(new.user),
            pbId: new.user.as_ptr().cast_mut(),
            pwszName: PCWSTR(username.as_ptr()),
            pwszIcon: PCWSTR::null(),
            pwszDisplayName: PCWSTR(name.as_ptr()),
        };
        let kind = |algorithm| WEBAUTHN_COSE_CREDENTIAL_PARAMETER {
            dwVersion: WEBAUTHN_COSE_CREDENTIAL_PARAMETER_CURRENT_VERSION,
            pwszCredentialType: PUBLIC_KEY,
            lAlg: algorithm,
        };
        // Those that the hub can check, the ones that everything knows first.
        let mut kinds = [
            kind(WEBAUTHN_COSE_ALGORITHM_ECDSA_P256_WITH_SHA256),
            kind(WEBAUTHN_COSE_ALGORITHM_ECDSA_P384_WITH_SHA384),
            kind(WEBAUTHN_COSE_ALGORITHM_RSASSA_PKCS1_V1_5_WITH_SHA256),
        ];
        let kinds = WEBAUTHN_COSE_CREDENTIAL_PARAMETERS {
            cCredentialParameters: kinds.len() as u32,
            pCredentialParameters: kinds.as_mut_ptr(),
        };
        let client_data = client_data(new.client_data);
        let mut wants_secret = BOOL::from(true);
        let mut extension = WEBAUTHN_EXTENSION {
            pwszExtensionIdentifier: w!("hmac-secret"),
            cbExtension: size_of::<BOOL>() as u32,
            pvExtension: (&raw mut wants_secret).cast(),
        };
        let mut known = Credentials::new(new.known);
        let mut known = known.list();
        let secret_for = question(new.secret_for);
        let options = NewOptions {
            before: WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
                dwVersion: match self.version {
                    ..6 => 5,
                    6 => 6,
                    7 => 7,
                    _ => 8,
                },
                dwTimeoutMilliseconds: PATIENCE,
                Extensions: WEBAUTHN_EXTENSIONS { cExtensions: 1, pExtensions: &raw mut extension },
                // Nobody should end up with one that lets them in but keeps their things locked.
                dwAuthenticatorAttachment: if self.version >= HELLO_HAS_SECRETS {
                    WEBAUTHN_AUTHENTICATOR_ATTACHMENT_ANY
                } else {
                    WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM
                },
                bRequireResidentKey: true.into(),
                dwUserVerificationRequirement: WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
                dwAttestationConveyancePreference: WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
                pExcludeCredentialList: &raw mut known,
                bEnablePrf: true.into(),
                ..Default::default()
            },
            secret_for: &raw const secret_for,
            hint_count: 0,
            hints: null(),
            third_party_payment: false.into(),
        };
        let created = unsafe {
            WebAuthNAuthenticatorMakeCredential(
                self.window(),
                &raw const rp,
                &raw const user,
                &raw const kinds,
                &raw const client_data,
                Some((&raw const options).cast()),
            )
        }
        .map_err(|error| refusal(&error))?;
        // Everything is copied before it is given back.
        let answer = unsafe {
            let it = &*created;
            let has_secret = it.dwVersion < WEBAUTHN_CREDENTIAL_ATTESTATION_VERSION_5 || it.bPrfEnabled.as_bool();
            let kept_by = match it.dwUsedTransport {
                WEBAUTHN_CTAP_TRANSPORT_INTERNAL => KeptBy::ThisComputer,
                WEBAUTHN_CTAP_TRANSPORT_HYBRID => KeptBy::Phone,
                _ => KeptBy::SecurityKey,
            };
            let secret = (it.dwVersion >= 7).then(|| secret((*created.cast::<NewCredential>()).secret)).flatten();
            let answer = Created {
                credential_id: bytes(it.pbCredentialId, it.cbCredentialId),
                attestation: bytes(it.pbAttestationObject, it.cbAttestationObject),
                kept_by,
                secret,
            };
            tracing::info!(version = self.version, ?kept_by, has_secret, "A new passkey");
            WebAuthNFreeCredentialAttestation(Some(created));
            if has_secret {
                return Ok(answer);
            }
            answer
        };
        // It would only be in the way.
        if answer.kept_by == KeptBy::ThisComputer {
            self.forget(&answer.credential_id);
        }
        Err(Error::NoSecret)
    }

    fn kept(&self, rp_id: &str) -> Option<Vec<Kept>> {
        let rp_id = HSTRING::from(rp_id);
        let options = WEBAUTHN_GET_CREDENTIALS_OPTIONS {
            dwVersion: WEBAUTHN_GET_CREDENTIALS_OPTIONS_CURRENT_VERSION,
            pwszRpId: PCWSTR(rp_id.as_ptr()),
            bBrowserInPrivateMode: false.into(),
        };
        let list = match unsafe { WebAuthNGetPlatformCredentialList(&raw const options) } {
            Ok(list) => list,
            Err(error) if error.code() == NTE_NOT_FOUND => return Some(Vec::new()),
            Err(error) => {
                tracing::warn!("Windows doesn't say which passkeys it has: {error}");
                return None;
            }
        };
        // Everything is copied before it is given back.
        unsafe {
            let all = &*list;
            let all = (0..all.cCredentialDetails as usize).map(|at| &**all.ppCredentialDetails.add(at));
            let kept = all.map(|one| Kept {
                credential_id: bytes(one.pbCredentialID, one.cbCredentialID),
                user: one.pUserInformation.as_ref().map_or_else(Vec::new, |user| bytes(user.pbId, user.cbId)),
            });
            let kept = kept.collect();
            WebAuthNFreePlatformCredentialList(list);
            Some(kept)
        }
    }

    fn forget(&self, credential_id: &[u8]) {
        // It says no to those that are somewhere else.
        _ = unsafe { WebAuthNDeletePlatformCredential(credential_id) };
    }

    fn ask(&self, ask: &Ask<'_>) -> Result<Answer, Error> {
        let rp_id = HSTRING::from(ask.rp_id);
        let client_data = client_data(ask.client_data);
        let mut only = Credentials::new(ask.only);
        let mut only = only.list();
        let mut secret_for = question(ask.secret_for.unwrap_or_default());
        let mut secrets = WEBAUTHN_HMAC_SECRET_SALT_VALUES {
            pGlobalHmacSalt: &raw mut secret_for,
            cCredWithHmacSecretSaltList: 0,
            pCredWithHmacSecretSaltList: null_mut(),
        };
        let options = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
            dwVersion: if self.version >= 7 { 7 } else { 6 },
            dwTimeoutMilliseconds: PATIENCE,
            dwAuthenticatorAttachment: if ask.is_elsewhere {
                WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM
            } else {
                WEBAUTHN_AUTHENTICATOR_ATTACHMENT_ANY
            },
            dwUserVerificationRequirement: match ask.verifies {
                Verifies::Required => WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
                Verifies::Preferred => WEBAUTHN_USER_VERIFICATION_REQUIREMENT_PREFERRED,
                Verifies::Discouraged => WEBAUTHN_USER_VERIFICATION_REQUIREMENT_DISCOURAGED,
            },
            pAllowCredentialList: if ask.only.is_empty() { null_mut() } else { &raw mut only },
            pHmacSecretSaltValues: if ask.secret_for.is_some() { &raw mut secrets } else { null_mut() },
            ..Default::default()
        };
        let assertion = unsafe {
            WebAuthNAuthenticatorGetAssertion(self.window(), &rp_id, &raw const client_data, Some(&raw const options))
        }
        .map_err(|error| refusal(&error))?;
        // Everything is copied before it is given back.
        unsafe {
            let it = &*assertion;
            let user = bytes(it.pbUserId, it.cbUserId);
            let answer = Answer {
                credential_id: bytes(it.Credential.pbId, it.Credential.cbId),
                user: (!user.is_empty()).then_some(user),
                authenticator_data: bytes(it.pbAuthenticatorData, it.cbAuthenticatorData),
                signature: bytes(it.pbSignature, it.cbSignature),
                secret: (it.dwVersion >= 3).then(|| secret(it.pHmacSecret)).flatten(),
            };
            WebAuthNFreeAssertion(assertion);
            Ok(answer)
        }
    }
}

fn length(bytes: &[u8]) -> u32 {
    bytes.len().try_into().expect("nothing here is that long")
}

/// Windows works out the hash itself.
fn client_data(json: &[u8]) -> WEBAUTHN_CLIENT_DATA {
    WEBAUTHN_CLIENT_DATA {
        dwVersion: WEBAUTHN_CLIENT_DATA_CURRENT_VERSION,
        cbClientDataJSON: length(json),
        pbClientDataJSON: json.as_ptr().cast_mut(),
        pwszHashAlgId: WEBAUTHN_HASH_ALGORITHM_SHA_256,
    }
}

fn question(secret_for: &[u8]) -> WEBAUTHN_HMAC_SECRET_SALT {
    WEBAUTHN_HMAC_SECRET_SALT {
        cbFirst: length(secret_for),
        pbFirst: secret_for.as_ptr().cast_mut(),
        cbSecond: 0,
        pbSecond: null_mut(),
    }
}

/// Passkeys that somebody has, in a shape that Windows can point to.
struct Credentials {
    all: Vec<WEBAUTHN_CREDENTIAL_EX>,
    pointers: Vec<*mut WEBAUTHN_CREDENTIAL_EX>,
}

impl Credentials {
    fn new(ids: &[Vec<u8>]) -> Self {
        let one = |id: &Vec<u8>| WEBAUTHN_CREDENTIAL_EX {
            dwVersion: WEBAUTHN_CREDENTIAL_EX_CURRENT_VERSION,
            cbId: length(id),
            pbId: id.as_ptr().cast_mut(),
            pwszCredentialType: PUBLIC_KEY,
            // Any way to get at it.
            dwTransports: 0,
        };
        Self { all: ids.iter().map(one).collect(), pointers: Vec::new() }
    }

    fn list(&mut self) -> WEBAUTHN_CREDENTIAL_LIST {
        self.pointers = self.all.iter_mut().map(|one| &raw mut *one).collect();
        WEBAUTHN_CREDENTIAL_LIST { cCredentials: self.pointers.len() as u32, ppCredentials: self.pointers.as_mut_ptr() }
    }
}

/// # Safety
/// `data` has to point to that many bytes, unless it is null.
unsafe fn bytes(data: *const u8, length: u32) -> Vec<u8> {
    if data.is_null() { Vec::new() } else { unsafe { slice::from_raw_parts(data, length as usize) }.to_vec() }
}

/// # Safety
/// `secret` has to come from Windows, unless it is null.
unsafe fn secret(secret: *const WEBAUTHN_HMAC_SECRET_SALT) -> Option<Secret> {
    let secret = unsafe { secret.as_ref() }?;
    Some(unsafe { bytes(secret.pbFirst, secret.cbFirst) }).filter(|bytes| !bytes.is_empty()).map(Secret::new)
}

/// In the words of the standard, which Windows knows as well.
fn refusal(error: &windows::core::Error) -> Error {
    let name = unsafe { WebAuthNGetErrorName(error.code()).to_string() }.unwrap_or_default();
    tracing::info!("No passkey: {name}, {error}");
    match name.as_str() {
        "NotAllowedError" | "AbortError" => Error::Cancelled,
        "InvalidStateError" => Error::AlreadyThere,
        "ConstraintError" | "NotSupportedError" => Error::NoSecret,
        _ => Error::Failed(error.message()),
    }
}
