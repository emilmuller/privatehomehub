//! The other device of somebody who signs in with a browser, for `hub-in-browser/try`. It does what it reads line by
//! line, and says one line of JSON for each.
//!
//! - `browsers`: lets them in at the home, once. Only an administrator can.
//! - `passkey`: adds one that is kept by whoever reads this. What to make comes as `{"create": …}`, and what has been
//!   made is the next line. If that has no secret, `{"ask": …}` comes as well.
//! - `approve <code>`: finds the browser with this code. The next line is `allow` or `deny`.
//! - `devices`: where they are signed in.
//!
//! `browser <address of the hub> <username> <password>`

use std::{
    io::{Lines, StdinLock, stdin},
    sync::Arc,
};

use data_encoding::BASE64URL_NOPAD;
use hub_client::{
    Hub, Session,
    passkey::{Answer, Ask, Authenticator, Created, Error, Kept, KeptBy, New, Secret},
    protocol::FromAnywhere,
};
use serde_json::{Value, json};

type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn next() -> Option<String> {
    let mut lines: Lines<StdinLock<'_>> = stdin().lines();
    lines.next()?.ok()
}

fn say(what: &Value) {
    println!("{what}");
}

fn text(bytes: &[u8]) -> String {
    BASE64URL_NOPAD.encode(bytes)
}

/// The passkeys of a browser that a script steers.
struct Steered;

impl Steered {
    fn answer(asked: &Value) -> Result<Value, Error> {
        say(asked);
        let answer = next().ok_or(Error::Cancelled)?;
        serde_json::from_str(&answer).map_err(|error| Error::Failed(error.to_string()))
    }
}

fn bytes(answer: &Value, name: &str) -> Option<Vec<u8>> {
    BASE64URL_NOPAD.decode(answer[name].as_str()?.as_bytes()).ok()
}

impl Authenticator for Steered {
    fn create(&self, new: &New<'_>) -> Result<Created, Error> {
        let user = json!({ "id": text(new.user), "name": new.username, "displayName": new.name });
        let rp = json!({ "id": new.rp_id, "name": new.rp_name });
        let made = Self::answer(&json!({ "create": { "rp": rp, "user": user, "secretFor": text(new.secret_for) } }))?;
        let missing = || Error::Failed(format!("not a passkey: {made}"));
        Ok(Created {
            credential_id: bytes(&made, "id").ok_or_else(missing)?,
            attestation: bytes(&made, "attestation").ok_or_else(missing)?,
            kept_by: KeptBy::ThisComputer,
            secret: bytes(&made, "secret").map(Secret::new),
        })
    }

    fn ask(&self, ask: &Ask<'_>) -> Result<Answer, Error> {
        let only: Vec<String> = ask.only.iter().map(|id| text(id)).collect();
        let asked = json!({ "ask": { "rpId": ask.rp_id, "only": only, "secretFor": ask.secret_for.map(text) } });
        let answer = Self::answer(&asked)?;
        // Nobody checks the signature when a passkey is new.
        Ok(Answer {
            credential_id: ask.only.first().cloned().unwrap_or_default(),
            user: None,
            authenticator_data: vec![],
            signature: vec![],
            secret: bytes(&answer, "secret").map(Secret::new),
        })
    }

    fn kept(&self, _: &str) -> Option<Vec<Kept>> {
        None
    }

    fn forget(&self, _: &[u8]) {}
}

async fn act(session: &Session, line: &str) -> Outcome<Value> {
    Ok(match line.split_once(' ').unwrap_or((line, "")) {
        ("browsers", _) => {
            session.set_from_anywhere(FromAnywhere { on: true, browsers: true }).await?;
            json!({ "browsers": true })
        }
        ("passkey", _) => json!({ "passkey": session.add_passkey(Arc::new(Steered)).await?.name }),
        ("approve", code) => {
            let browser = session.find_browser(code).await.map_err(|error| error.explain())?;
            say(&json!({ "name": browser.device().name, "digits": browser.digits() }));
            let allows = next().is_some_and(|answer| answer == "allow");
            match allows {
                true => session.allow_browser(browser).await?,
                false => browser.deny().await?,
            }
            json!({ "allowed": allows })
        }
        ("devices", _) => {
            let devices = session.devices().await?;
            json!(devices.iter().map(|device| json!([device.name, device.kind, device.platform])).collect::<Vec<_>>())
        }
        _ => return Err(format!("what is {line}?").into()),
    })
}

#[tokio::main]
async fn main() -> Outcome {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let arguments: Vec<String> = std::env::args().collect();
    let [_, address, username, password] = arguments.as_slice() else {
        panic!("browser <address of the hub> <username> <password>")
    };
    let session = Hub::find(address).await?.sign_in(username, password).await?;
    // An app that is open knows how to find its hub from elsewhere.
    let _news = session.news();
    while let Some(line) = next() {
        match act(&session, &line).await {
            Ok(answer) => say(&answer),
            Err(error) => say(&json!({ "error": error.to_string() })),
        }
    }
    Ok(session.sign_out().await?)
}
