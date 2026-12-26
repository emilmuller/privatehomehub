//! Asks the browser for a passkey. It writes itself what gets signed, so it only takes the challenge, and says afterwards
//! what it wrote.

use hub_tasks::here;
use js_sys::{Array, Object, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AuthenticatorAssertionResponse, CredentialRequestOptions, DomException, PublicKeyCredential};
use zeroize::Zeroizing;

use crate::{Answer, Error};

/// How long somebody may look for their phone, in milliseconds.
const PATIENCE: u32 = 5 * 60 * 1000;

pub struct Signed {
    pub answer: Answer,
    /// What was signed, as JSON.
    pub client_data: Vec<u8>,
}

/// The person picks one of all the passkeys they have for `rp_id`. Has to begin with a press of a button.
pub async fn ask(rp_id: &str, challenge: &[u8], secret_for: &[u8]) -> Result<Signed, Error> {
    here(ask_here(rp_id, challenge, secret_for)).await
}

async fn ask_here(rp_id: &str, challenge: &[u8], secret_for: &[u8]) -> Result<Signed, Error> {
    let secrets = object([("eval", object([("first", bytes(secret_for))]))]);
    let asked = object([
        ("rpId", rp_id.into()),
        ("challenge", bytes(challenge)),
        ("userVerification", "required".into()),
        ("timeout", PATIENCE.into()),
        ("allowCredentials", Array::new().into()),
        ("extensions", object([("prf", secrets)])),
    ]);
    let options: CredentialRequestOptions = object([("publicKey", asked)]).unchecked_into();
    let window = web_sys::window().ok_or_else(|| Error::Failed("there is no page".into()))?;
    let asks = window.navigator().credentials().get_with_options(&options).map_err(failed)?;
    let credential: PublicKeyCredential = JsFuture::from(asks).await.map_err(failed)?.dyn_into().map_err(failed)?;
    let response: AuthenticatorAssertionResponse =
        credential.response().dyn_into().map_err(|other| failed(other.into()))?;
    let results = credential.get_client_extension_results();
    let secret = ["prf", "results", "first"]
        .iter()
        .try_fold(results.into(), |inside: JsValue, name| Reflect::get(&inside, &(*name).into()).ok());
    let secret = secret.filter(|secret| !secret.is_undefined());
    Ok(Signed {
        answer: Answer {
            credential_id: Uint8Array::new(&credential.raw_id()).to_vec(),
            user: response.user_handle().map(|user| Uint8Array::new(&user).to_vec()),
            authenticator_data: Uint8Array::new(&response.authenticator_data()).to_vec(),
            signature: Uint8Array::new(&response.signature()).to_vec(),
            secret: secret.map(|secret| Zeroizing::new(Uint8Array::new(&secret).to_vec())),
        },
        client_data: Uint8Array::new(&response.client_data_json()).to_vec(),
    })
}

fn object<const N: usize>(entries: [(&str, JsValue); N]) -> JsValue {
    let object = Object::new();
    for (name, value) in entries {
        // Only something frozen refuses.
        _ = Reflect::set(&object, &name.into(), &value);
    }
    object.into()
}

fn bytes(bytes: &[u8]) -> JsValue {
    Uint8Array::from(bytes).into()
}

fn failed(error: JsValue) -> Error {
    match error.dyn_ref::<DomException>() {
        // They closed the window, let it wait for too long, or have no passkey. The browser does not say which.
        Some(error) if error.name() == "NotAllowedError" => Error::Cancelled,
        Some(error) => Error::Failed(format!("{}: {}", error.name(), error.message())),
        None => Error::Failed(format!("{error:?}")),
    }
}
