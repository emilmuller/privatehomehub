//! Passkeys for whoever signs in on a page of the hub. The browser runs where nobody is, so what the page wants goes to the
//! app in front of the person, which asks the system there: Windows Hello, a phone or a security key.
//!
//! Whoever keeps passkeys believes what the app says about the website. So nothing of that comes from the page: the browser
//! tells where it is from, and it only gets passkeys of its own website, as in any browser.

use std::sync::atomic::{AtomicU64, Ordering};

use hub_protocol::{
    Bytes,
    ai::browser::{PasskeyAnswer, PasskeyAsk, Verifies},
};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::cdp::Connection;

/// What the page asks with.
pub(crate) const ASKS: &str = "__hubPasskeyAsks";

/// What to run in every page before anything else does. Without a person who can be asked, pages hear that there are no
/// passkeys here.
pub(crate) fn script(is_on: bool) -> String {
    format!("{}({is_on})", include_str!("passkeys.js").trim_end())
}

/// A page that waits for a passkey.
#[derive(Debug, Clone)]
pub(crate) struct Waiting {
    pub ask: PasskeyAsk,
    session: String,
    /// The world of the page itself, and what it calls this question.
    context: Value,
    number: u64,
}

#[derive(Deserialize)]
struct Asked {
    id: u64,
    challenge: Bytes,
    rp_id: String,
    #[serde(default)]
    verifies: Verifies,
    #[serde(default)]
    only: Vec<Bytes>,
}

/// `origin` is what the browser says about the page.
pub(crate) fn read(payload: &str, origin: &str, session: &str, context: &Value) -> Option<Waiting> {
    let asked: Asked = serde_json::from_str(payload).ok()?;
    let rp_id = rp_id(&asked.rp_id, origin)?;
    let client_data =
        json!({ "type": "webauthn.get", "challenge": asked.challenge, "origin": origin, "crossOrigin": false });
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let ask = PasskeyAsk {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        rp_id,
        client_data: client_data.to_string(),
        only: asked.only,
        verifies: asked.verifies,
    };
    Some(Waiting { ask, session: session.into(), context: context.clone(), number: asked.id })
}

/// Which passkeys a page may ask for: those of its host, or of the website that the host belongs to.
fn rp_id(wanted: &str, origin: &str) -> Option<String> {
    let origin = Url::parse(origin).ok()?;
    let host = origin.host_str()?;
    if origin.scheme() != "https" && host != "localhost" && !host.ends_with(".localhost") {
        return None;
    }
    let is_part = |wanted: &str| {
        host.strip_suffix(wanted).is_some_and(|before| before.ends_with('.'))
            && hub_sites::site(&format!("https://{wanted}")) == hub_sites::site(&format!("https://{host}"))
    };
    match wanted {
        "" => Some(host.into()),
        wanted if wanted == host || is_part(wanted) => Some(wanted.into()),
        _ => None,
    }
}

impl Waiting {
    /// Without an answer, the page hears that they don't want to.
    pub fn answer(&self, connection: &Connection, answer: Option<&PasskeyAnswer>) {
        let answer = answer.map(|answer| {
            json!({
                "client_data": self.ask.client_data, "credential_id": answer.credential_id, "user": answer.user,
                "authenticator_data": answer.authenticator_data, "signature": answer.signature,
            })
        });
        let answer = answer.unwrap_or(Value::Null);
        let run =
            json!({ "expression": format!("__hubPasskey({}, {answer})", self.number), "contextId": self.context });
        connection.tell(Some(&self.session), "Runtime.evaluate", run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_only_gets_passkeys_of_its_own_website() {
        let fine = [
            ("", "https://login.example.com", "login.example.com"),
            ("example.com", "https://login.example.com", "example.com"),
            ("example.co.uk", "https://a.b.example.co.uk", "example.co.uk"),
        ];
        for (wanted, origin, is) in fine {
            assert_eq!(rp_id(wanted, origin).as_deref(), Some(is));
        }
        let wrong = [
            ("other.example", "https://login.example.com"),
            ("com", "https://example.com"),
            ("co.uk", "https://example.co.uk"),
            ("ample.com", "https://example.com"),
            ("login.example.com", "https://example.com"),
            ("example.com", "http://example.com"),
            ("", "null"),
        ];
        for (wanted, origin) in wrong {
            assert_eq!(rp_id(wanted, origin), None, "{wanted} at {origin}");
        }
    }
}
