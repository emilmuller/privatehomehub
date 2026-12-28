//! The other device of somebody who signs in with a browser, for `hub-in-browser/try`. It does what it reads line by
//! line, and says one line of JSON for each.
//!
//! - `browsers`: lets them in at the home, once. Only an administrator can.
//! - `approve <code>`: finds the browser with this code. The next line is `allow` or `deny`.
//! - `devices`: where they are signed in.
//! - `address tailscale <name>`, `address direct [domain]`, `address own <address>` and `address off` choose a web address,
//!   and `address` says how far that is. `look` has the hub look again first.
//! - `notices`: what they are told.
//! - `photo <file>`: uploads a photo.
//!
//! `browser <address of the hub> <username> <password>`

use std::io::{Lines, StdinLock, stdin};

use hub_client::{
    Hub, Session,
    protocol::{FromAnywhere, web_address::AddressFrom},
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

async fn act(session: &Session, line: &str) -> Outcome<Value> {
    Ok(match line.split_once(' ').unwrap_or((line, "")) {
        ("browsers", _) => {
            session.set_from_anywhere(FromAnywhere { on: true, browsers: true }).await?;
            json!({ "browsers": true })
        }
        ("approve", code) => {
            let browser = session.find_browser(code).await.map_err(|error| error.explain())?;
            say(&json!({ "name": browser.name() }));
            let allows = next().is_some_and(|answer| answer == "allow");
            match allows {
                true => session.allow_browser(browser).await?,
                false => session.deny_browser(browser).await?,
            }
            json!({ "allowed": allows })
        }
        ("devices", _) => {
            let devices = session.devices().await?;
            json!(devices.iter().map(|device| json!([device.name, device.kind, device.platform])).collect::<Vec<_>>())
        }
        ("address", way) => {
            let (way, what) = way.split_once(' ').unwrap_or((way, ""));
            let from = match way {
                "tailscale" => Some(AddressFrom::Tailscale { name: what.into() }),
                "direct" => Some(AddressFrom::Direct { host: (!what.is_empty()).then(|| what.into()) }),
                "own" => Some(AddressFrom::Own { address: what.into() }),
                _ => None,
            };
            if !way.is_empty() {
                session.choose_web_address(from).await?;
            }
            json!(session.web_address().await?)
        }
        ("look", _) => {
            session.look_at_web_address().await?;
            json!(session.web_address().await?)
        }
        ("access", _) => json!(session.from_anywhere().await?),
        ("notices", _) => json!(session.notices().await?),
        ("photo", file) => json!(session.upload_unsorted(file.as_ref(), |_| {}).await?.name),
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
