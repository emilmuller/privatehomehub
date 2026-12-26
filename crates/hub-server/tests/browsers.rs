//! Signing in with a browser that the hub has never seen. Here the browser is a program, and so are its passkeys.

mod common;

use std::{io, sync::Arc, time::Duration};

use common::{TestHub, family};
use futures::{FutureExt, future::BoxFuture};
use hub_away::Way;
use hub_client::{
    Session,
    passkey::{Ask, Authenticator, pretend::Pretend},
    protocol::{
        Device, DeviceKind, FromAnywhere, NewDevice, Place, Problem, SignedIn,
        passkeys::{BrowserLogin, PAGE_ORIGIN, PasskeyAnswer, RP_ID, SECRET_FOR, Whose},
    },
};
use hub_crypto::{account::AccountKey, away::AwayKey, device::DeviceKey, passkey};
use hub_http::{Client, Dial, Response, Stream};
use hub_tls::{LearnedKey, Trust, client_config};
use jiff::{Timestamp, ToSpan};
use serde_json::json;
use tokio::net::TcpStream;

/// The hub answers any name, because a page only knows its key.
const ASK: &str = "https://hub/v1/browser/passkey";

struct Along(Way);

impl Dial for Along {
    fn dial(&self) -> BoxFuture<'_, io::Result<Box<dyn Stream>>> {
        async { Ok(Box::new(TcpStream::connect(self.0.address()).await?) as _) }.boxed()
    }
}

/// A page that somebody has open.
struct Page {
    http: Client,
    hub: LearnedKey,
}

impl Page {
    async fn open(place: &Place, key: &DeviceKey) -> Option<Self> {
        let away = AwayKey::of_device(key);
        let way = tokio::time::timeout(Duration::from_secs(5), Way::to_sign_in(away.as_bytes(), place.clone()));
        let hub = LearnedKey::default();
        let tls = client_config(Trust::Learn(hub.clone())).unwrap();
        Some(Self { http: Client::new(Along(way.await.ok()?.ok()?), tls), hub })
    }

    async fn sign_in(&self, login: &BrowserLogin) -> Response {
        self.http.post(ASK).json(login).send().await.unwrap()
    }
}

/// What the page sends once somebody has picked a passkey, and the secret that the passkey told it.
fn login(keeper: &Pretend, key: &DeviceKey, at: Timestamp, origin: &str) -> (BrowserLogin, Vec<u8>) {
    let challenge = data_encoding::BASE64URL_NOPAD.encode(&passkey::challenge(&key.public_key(), at));
    let client_data = json!({ "type": "webauthn.get", "challenge": challenge, "origin": origin, "crossOrigin": false });
    let client_data = client_data.to_string().into_bytes();
    let ask = Ask { rp_id: RP_ID, client_data: &client_data, only: &[], secret_for: SECRET_FOR };
    let answer = keeper.ask(&ask).unwrap();
    let answer_to_hub = PasskeyAnswer {
        credential_id: answer.credential_id.into(),
        person: Whose::read(&answer.user.unwrap()).unwrap().person,
        client_data: client_data.into(),
        authenticator_data: answer.authenticator_data.into(),
        signature: answer.signature.into(),
        device: NewDevice {
            name: "Chrome on Windows".into(),
            platform: "browser".into(),
            public_key: key.public_key().as_bytes().to_vec().into(),
            away: Some(AwayKey::of_device(key).name().to_vec().into()),
        },
    };
    (BrowserLogin { at, answer: answer_to_hub }, answer.secret.unwrap().to_vec())
}

/// Where the hub is found from elsewhere, once it has told that.
async fn place(session: &Session) -> Place {
    let told = async {
        loop {
            session.me().await.unwrap();
            if let Some(place) = serde_json::to_value(session.save()).unwrap().get("place") {
                return serde_json::from_value(place.clone()).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let changes = session.changes();
    tokio::select! {
        place = tokio::time::timeout(Duration::from_secs(10), told) => place.expect("the hub says where it is"),
        () = futures::StreamExt::for_each(changes, |_| async {}) => unreachable!("it goes on"),
    }
}

async fn browsers(session: &Session) -> Vec<Device> {
    let devices = session.devices().await.unwrap();
    devices.into_iter().filter(|device| device.kind == DeviceKind::Browser).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_gets_in_with_a_passkey_and_learns_nothing_before() {
    let hub = TestHub::start_with(|config| config.unlisted = true).await;
    let (emil, anna) = family(&hub).await;
    let keeper = Pretend::default();
    anna.add_passkey(Arc::new(keeper.clone())).await.unwrap();

    // Not as long as the owner does not want it.
    emil.set_from_anywhere(FromAnywhere { on: true, browsers: false }).await.unwrap();
    let place = place(&anna).await;
    let user = keeper.passkeys.lock().unwrap()[0].user_handle.clone().unwrap();
    assert_eq!(Whose::read(&user).unwrap().hub, Some(place.endpoint), "a passkey says where its hub is");
    let key = DeviceKey::generate();
    assert!(Page::open(&place, &key).await.is_none());
    emil.set_from_anywhere(FromAnywhere { on: true, browsers: true }).await.unwrap();
    let page = Page::open(&place, &key).await.unwrap();

    // Nothing else is there, and nothing says whose hub this is.
    for path in ["/", "/v1/hub", "/v1/me", "/v1/people", "/v1/auth/passkey/start", "/v1/browser", "/anything"] {
        let answer = page.http.get(format!("https://hub{path}")).send().await.unwrap();
        assert_eq!(answer.status().as_u16(), 404, "{path}");
        let headers = format!("{:?}", answer.headers()).to_lowercase();
        let told = headers + &answer.text().await.unwrap().to_lowercase();
        for name in ["müller", "emil", "anna"] {
            assert!(!told.contains(name), "{path} says {told}");
        }
    }

    // Whatever is wrong, the answer is the same.
    let now = Timestamp::now();
    let (good, secret) = login(&keeper, &key, now, PAGE_ORIGIN);
    let stranger = BrowserLogin {
        answer: PasskeyAnswer { person: emil.me().await.unwrap().person.id, ..good.answer.clone() },
        ..good.clone()
    };
    let other_time = BrowserLogin { at: now + 1.second(), ..good.clone() };
    let other_device = DeviceKey::generate().public_key().as_bytes().to_vec();
    let other_device = NewDevice { public_key: other_device.into(), ..good.answer.device.clone() };
    let other_device =
        BrowserLogin { answer: PasskeyAnswer { device: other_device, ..good.answer.clone() }, ..good.clone() };
    let (other_page, _) = login(&keeper, &key, now, "https://example.com");
    let mut answers = Vec::new();
    for bad in [stranger, other_time, other_device, other_page] {
        let answer = page.sign_in(&bad).await;
        assert!(answer.status().is_client_error());
        answers.push(answer.json::<Problem>().await.unwrap());
    }
    assert!(answers.iter().all(|answer| *answer == answers[0]), "{answers:?}");
    let (old, _) = login(&keeper, &key, now - 1.hour(), PAGE_ORIGIN);
    assert!(page.sign_in(&old).await.status().is_client_error());
    assert!(browsers(&anna).await.is_empty());

    // The right one gets in, and only the hub that the passkey was made at can give it the key.
    let answer = page.sign_in(&good).await;
    let signed_in: SignedIn = answer.json().await.unwrap();
    assert_eq!(signed_in.me.username, "anna");
    let export = passkey::export_key(&secret, &page.hub.get().unwrap());
    let account = AccountKey::unwrap(&signed_in.wrapped_account_key.0, &export).unwrap();
    assert_eq!(account.as_bytes(), anna.account_key().as_bytes());
    let there = browsers(&anna).await;
    assert_eq!(there.len(), 1);
    assert_eq!(there[0].name, "Chrome on Windows");
    // Whoever has seen that go by cannot use it again.
    assert!(page.sign_in(&good).await.status().is_client_error());

    // Now it is one of the devices that the hub knows.
    let way = Way::open(AwayKey::of_device(&key).as_bytes(), place.clone()).await.unwrap();
    way.check().await.unwrap();
    // That ends when the owner does not want browsers any more.
    emil.set_from_anywhere(FromAnywhere { on: true, browsers: false }).await.unwrap();
    assert!(browsers(&anna).await.is_empty());
    let again =
        tokio::time::timeout(Duration::from_secs(5), Way::open(AwayKey::of_device(&key).as_bytes(), place.clone()));
    assert!(!matches!(again.await, Ok(Ok(_))), "it does not get to the door any more");
    assert!(anna.me().await.is_ok(), "everything else stays as it was");
    hub.running.stop().await.unwrap();
}
