//! Signing in with a browser that the hub has never seen. Here the browser is a program.

mod common;

use std::{io, sync::Arc};

use common::{TestHub, connect, family, friends::until, refusal, role};
use futures::{FutureExt, future::BoxFuture};
use hub_client::{
    Error, ItIsMe, Session,
    passkey::pretend::Pretend,
    protocol::{
        Device, DeviceKind, FromAnywhere, HubKey, LoginFinish, LoginStart, LoginStarted, NewDevice, Problem,
        ProblemCode, SignedIn,
        ai::{Answer, NewConversation, WaitsFor},
        in_browser::{Approval, AskForApproval},
        notices::{Does, PressNotice},
        web_address::{AddressFrom, AddressState},
    },
};
use hub_crypto::{
    account::AccountKey,
    approval,
    away::AwayKey,
    device::DeviceKey,
    password::{ExportKey, Login},
};
use hub_http::{Client, Dial, Response, Stream};
use hub_tls::{LearnedKey, Trust};
use hub_web_way::{Elsewhere, Way};
use serde::Serialize;
use serde_json::json;

struct Along(Way);

impl Dial for Along {
    fn dial(&self) -> BoxFuture<'_, io::Result<Box<dyn Stream>>> {
        async { Ok(Box::new(self.0.stream().await.map_err(io::Error::other)?) as _) }.boxed()
    }
}

/// A page that somebody has open.
struct Page {
    http: Client,
    hub: HubKey,
    device: DeviceKey,
    address: String,
}

/// Somebody is signed in on it now.
struct Inside {
    http: Client,
    session: Session,
}

impl Page {
    async fn open(hub: &TestHub) -> Result<Self, hub_web_way::WayError> {
        let (address, learned) = (hub.running.apps_address.to_string(), LearnedKey::default());
        let way = Way::new(Elsewhere(address.clone()), Trust::Learn(learned.clone()), None)?;
        way.check().await?;
        let (http, hub) = (Client::new(Along(way)), learned.get().unwrap());
        Ok(Self { http, hub, device: DeviceKey::generate(), address })
    }

    async fn ask(&self, path: &str, what: &impl Serialize) -> Response {
        self.http.post(format!("https://hub/v1{path}")).json(what).send().await.unwrap()
    }

    fn this(&self) -> NewDevice {
        NewDevice {
            name: "Chrome on Windows".into(),
            platform: "browser".into(),
            public_key: self.device.public_key().as_bytes().to_vec().into(),
            away: Some(AwayKey::of_device(&self.device).name().to_vec().into()),
        }
    }

    /// What the page hears, or what the hub says instead. Nothing if the page finds out itself that the password is wrong.
    async fn log_in(&self, username: &str, password: &str) -> Result<(SignedIn, ExportKey), Option<Problem>> {
        let (login, request) = Login::start(password).unwrap();
        let start = LoginStart { username: username.into(), request: request.into(), device: self.this() };
        let started: LoginStarted = said(self.ask("/auth/login/start", &start).await).await.map_err(Some)?;
        let result = login.finish(&started.response.0, &self.hub, &self.device.public_key()).map_err(|_| None)?;
        let finalization = result.finalization.into();
        let finish = LoginFinish { login_id: started.login_id, finalization, is_strong: Some(true) };
        let signed_in = said(self.ask("/auth/login/finish", &finish).await).await.map_err(Some)?;
        Ok((signed_in, result.export_key))
    }

    async fn sign_in(self, username: &str, password: &str) -> Inside {
        let (signed_in, export_key) = self.log_in(username, password).await.unwrap();
        let account_key = AccountKey::unwrap(&signed_in.wrapped_account_key.0, &export_key).unwrap();
        self.go_in(signed_in, account_key).await
    }

    async fn go_in(self, signed_in: SignedIn, account_key: AccountKey) -> Inside {
        let away = AwayKey::of_device(&self.device);
        let way = Way::new(Elsewhere(self.address), Trust::Only(self.hub), Some(away)).unwrap();
        way.check().await.unwrap();
        let saved = json!({
            "addresses": signed_in.me.addresses,
            "hub_key": self.hub,
            "username": signed_in.me.username,
            "device_key": hub_client::protocol::Bytes(self.device.as_bytes().to_vec()),
            "open": {
                "token": signed_in.token,
                "account_key": hub_client::protocol::Bytes(account_key.as_bytes().to_vec()),
            },
        });
        // The rest of what a page does is the same as in every app, so the shorter way will do.
        let session = Session::restore(serde_json::from_value(saved).unwrap()).await.unwrap();
        Inside { http: Client::new(Along(way)), session }
    }
}

async fn said<T: serde::de::DeserializeOwned>(answer: Response) -> Result<T, Problem> {
    match answer.status().is_success() {
        true => Ok(answer.json().await.unwrap()),
        false => Err(answer.json().await.unwrap()),
    }
}

async fn browsers(session: &Session) -> Vec<Device> {
    let devices = session.devices().await.unwrap();
    devices.into_iter().filter(|device| device.kind == DeviceKind::Browser).collect()
}

async fn hub() -> (TestHub, Session, Session) {
    let hub = TestHub::start_with(|config| config.unlisted = true).await;
    let (emil, anna) = family(&hub).await;
    (hub, emil, anna)
}

const BROWSERS: FromAnywhere = FromAnywhere { on: false, browsers: true };
const NOBODY: FromAnywhere = FromAnywhere { on: false, browsers: false };

#[tokio::test(flavor = "multi_thread")]
async fn somebody_gets_in_with_their_password_and_learns_nothing_before() {
    let (hub, emil, anna) = hub().await;
    let front = async || {
        let answer = reqwest::get(format!("http://{}/", hub.running.apps_address)).await.unwrap();
        answer.text().await.unwrap()
    };
    assert!(front().await.contains("Browser access is off"));
    assert!(Page::open(&hub).await.is_err(), "nobody has turned this on");
    emil.set_from_anywhere(BROWSERS).await.unwrap();
    assert!(front().await.contains("without the web app"), "there is no page in the tests");
    // On the hub's own computer it needs no web address.
    let access = emil.from_anywhere().await.unwrap();
    assert_eq!(access.page, None);
    let here = reqwest::get(access.here.unwrap()).await.unwrap().text().await.unwrap();
    assert!(here.contains("without the web app"));
    let page = Page::open(&hub).await.unwrap();

    // Nothing else is there, and nothing says whose hub this is.
    for path in ["/", "/v1/hub", "/v1/me", "/v1/people", "/v1/auth/passkey/start", "/v1/links/inspect", "/anything"] {
        let answer = page.http.get(format!("https://hub{path}")).send().await.unwrap();
        assert_eq!(answer.status().as_u16(), 404, "{path}");
        let headers = format!("{:?}", answer.headers()).to_lowercase();
        let told = headers + &answer.text().await.unwrap().to_lowercase();
        for name in ["müller", "emil", "anna"] {
            assert!(!told.contains(name), "{path} says {told}");
        }
    }

    // Nobody can tell a name that is there from one that is not. The page finds out itself that a password is wrong.
    for (username, password) in [("anna", "paper clips"), ("somebody", "battery staple")] {
        assert_eq!(page.log_in(username, password).await.err().unwrap(), None, "{username}");
    }
    assert!(browsers(&anna).await.is_empty());

    let inside = page.sign_in("anna", "battery staple").await;
    assert_eq!(inside.session.account_key().as_bytes(), anna.account_key().as_bytes());
    let there = browsers(&anna).await;
    assert_eq!(there.len(), 1);
    assert_eq!(there[0].name, "Chrome on Windows");
    // The way is open to everything now.
    let answer = inside.http.get("https://hub/v1/hub").send().await.unwrap();
    assert!(answer.status().is_success());

    // That ends when nobody wants browsers any more.
    emil.set_from_anywhere(NOBODY).await.unwrap();
    assert!(browsers(&anna).await.is_empty());
    assert!(inside.http.get("https://hub/v1/hub").send().await.is_err());
    assert!(anna.me().await.is_ok(), "everything else stays as it was");
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_on_the_network_at_home_needs_no_web_address() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let web = free.local_addr().unwrap();
    drop(free);
    let site = tempfile::tempdir().unwrap();
    std::fs::write(site.path().join("index.html"), "the web app").unwrap();
    let hub = TestHub::start_with(|config| {
        (config.unlisted, config.web_listen) = (true, web);
        config.site = Some(site.path().to_owned());
    });
    let hub = hub.await;
    let (emil, _) = family(&hub).await;
    // People see a warning about the certificate, because the hub has made it itself.
    let browser = reqwest::Client::builder().danger_accept_invalid_certs(true).build().unwrap();
    let at_home = web.to_string();
    let ask = |name: &str| browser.get(format!("https://{web}/")).header("host", name).send();
    assert!(ask(&at_home).await.is_err(), "nobody has turned this on");

    emil.set_from_anywhere(BROWSERS).await.unwrap();
    assert!(reqwest::get(format!("https://{web}/")).await.is_err(), "nobody else vouches for the certificate");
    assert_eq!(ask(&at_home).await.unwrap().text().await.unwrap(), "the web app");
    // No website can get in by giving its own name the address of the hub.
    assert!(ask("evil.example").await.unwrap().status().is_client_error());
    // A reverse proxy may pass on the name that the visitor asked for.
    let own = AddressFrom::Own { address: "https://home.example.com".into() };
    emil.choose_web_address(Some(own)).await.unwrap();
    let is_there = async || ask("home.example.com").await.unwrap().status().is_success().then_some(());
    until("the name leads to the hub", is_there).await;

    // Nobody else at home gets to this hub, so a router can't send visitors there either.
    emil.choose_web_address(Some(AddressFrom::Direct { host: None })).await.unwrap();
    let setup = until("the hub said why not", async || {
        let setup = emil.web_address().await.unwrap();
        matches!(setup.state, AddressState::Broken { .. }).then_some(setup)
    });
    let setup = setup.await;
    assert!(setup.listens_at_home.is_empty() && setup.address.is_none(), "{setup:?}");

    emil.choose_web_address(None).await.unwrap();
    emil.set_from_anywhere(NOBODY).await.unwrap();
    until("the port closed", async || ask(&at_home).await.err()).await;
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_password_that_is_easy_to_guess_only_works_in_the_app() {
    let (hub, emil, anna) = hub().await;
    emil.set_from_anywhere(BROWSERS).await.unwrap();
    assert_eq!(anna.password_state().await.unwrap().is_strong, Some(true));
    // An app would not take such a password. Somebody may have one all the same.
    let change = async |old: &str, new: &str| anna.change_password(ItIsMe::Password(old.into()), new, false).await;
    change("battery staple", "123").await.unwrap();
    assert_eq!(anna.password_state().await.unwrap().is_strong, Some(false));
    let hears = async || {
        let notices = anna.notices().await.unwrap();
        notices.iter().any(|notice| notice.title == "Change your password to sign in with a browser")
    };
    assert!(hears().await);
    let page = Page::open(&hub).await.unwrap();
    assert_eq!(page.log_in("anna", "123").await.err().unwrap(), None, "it looks like a wrong password");
    let found = hub_client::Hub::find(&hub.running.address.to_string()).await.unwrap();
    assert!(found.sign_in("anna", "123").await.is_ok());

    assert!(matches!(change("1234", "nine quiet harbours").await, Err(Error::WrongPassword)));
    change("123", "nine quiet harbours").await.unwrap();
    assert!(!hears().await);
    let inside = page.sign_in("anna", "nine quiet harbours").await;
    assert_eq!(inside.session.account_key().as_bytes(), anna.account_key().as_bytes());
    assert!(found.sign_in("anna", "123").await.is_err());
    // A browser may be why somebody chooses another one.
    change("nine quiet harbours", "ten quiet harbours").await.unwrap();
    assert!(inside.session.me().await.unwrap_err().is_signed_out());
    assert!(anna.me().await.is_ok());
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn guessing_gets_slower_and_does_not_keep_anybody_out_at_home() {
    let (hub, emil, _anna) = hub().await;
    emil.set_from_anywhere(BROWSERS).await.unwrap();
    let page = Page::open(&hub).await.unwrap();
    let mut tries = 0;
    let refused = loop {
        tries += 1;
        // Another name each time does not help.
        match page.log_in(["anna", "emil", "leo"][tries % 3], "password").await.err().unwrap() {
            None => assert!(tries < 50),
            Some(problem) => break problem,
        }
    };
    assert_eq!(refused.code, ProblemCode::SlowDown);
    let found = hub_client::Hub::find(&hub.running.address.to_string()).await.unwrap();
    assert!(found.sign_in("anna", "battery staple").await.is_ok());
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_gets_in_with_approval_on_another_device_and_not_for_long() {
    let (hub, emil, anna) = hub().await;
    emil.set_from_anywhere(BROWSERS).await.unwrap();
    let nobody_waits = anna.find_browser("abcd-2345").await.err().unwrap();
    assert_eq!(refusal(nobody_waits), ProblemCode::Refused);
    let asks = async |allows: bool| {
        let page = Page::open(&hub).await.unwrap();
        let (code, seals) = approval::Approval::new();
        let ask = AskForApproval { id: seals.id().to_vec().into(), device: page.this() };
        let answers = async {
            // The page asks first, and the app finds it a moment later.
            let browser = loop {
                match anna.find_browser(&code).await {
                    Ok(browser) => break browser,
                    Err(_) => tokio::task::yield_now().await,
                }
            };
            assert_eq!(browser.name(), "Chrome on Windows");
            match allows {
                true => anna.allow_browser(browser).await.unwrap(),
                false => anna.deny_browser(browser).await.unwrap(),
            }
        };
        let (answer, ()) = tokio::join!(page.ask("/auth/approval", &ask), answers);
        match said(answer).await.unwrap() {
            Approval::Allowed { signed_in, account_key } => {
                Some(page.go_in(*signed_in, seals.open(&account_key.0).unwrap()).await.session)
            }
            Approval::Denied => None,
            Approval::Waiting => panic!("nobody has answered"),
        }
    };

    assert!(asks(false).await.is_none());
    assert!(browsers(&anna).await.is_empty());
    let page = asks(true).await.unwrap();
    assert_eq!(page.me().await.unwrap().username, "anna");
    assert_eq!(page.account_key().as_bytes(), anna.account_key().as_bytes());
    assert_eq!(browsers(&anna).await.len(), 1);

    // Nothing that is done there outlives it.
    let passkey = page.add_passkey(Arc::new(Pretend::default())).await;
    assert_eq!(refusal(passkey.unwrap_err()), ProblemCode::NotAllowed);
    let code = page.choose_code("1234").await;
    assert_eq!(refusal(code.unwrap_err()), ProblemCode::NotAllowed);
    let password = page.change_password(ItIsMe::Password("battery staple".into()), "violin gravel sunday", false).await;
    assert_eq!(refusal(password.unwrap_err()), ProblemCode::NotAllowed);
    let connector = page.look_for_connectors("https://example.com/mcp").await;
    assert_eq!(refusal(connector.unwrap_err()), ProblemCode::NotAllowed);

    // Their other devices hear of it, and can end it. Whoever is there can't keep that from them.
    let notices = anna.notices().await.unwrap();
    let new = notices.iter().find(|notice| notice.title == "New sign-in: Chrome on Windows").unwrap();
    let Does::Touch(with) = new.presses[0].does.clone() else { panic!("{new:?}") };
    let on_the_page = [page.notices().await.unwrap(), page.day(true).await.unwrap().notices].concat();
    assert!(on_the_page.iter().all(|notice| notice.id != new.id));
    assert_eq!(refusal(page.wave_off_notice(&new.id).await.unwrap_err()), ProblemCode::NotFound);
    anna.press_notice(&PressNotice { id: new.id.clone(), with: Some(with) }).await.unwrap();
    assert!(page.me().await.is_err());
    assert!(browsers(&anna).await.is_empty());

    // The hub ends it by itself when the page says nothing any more, and after some hours in any case.
    let mut vault = connect(&role(hub.folder.path(), "vault", "hub_vault")).await;
    for passed in ["last_seen_at = now() - interval '11 minutes'", "signed_in_at = now() - interval '13 hours'"] {
        let page = asks(true).await.unwrap();
        assert!(page.me().await.is_ok());
        let change = format!("update devices set {passed} where kind = 'browser'");
        sqlx::query(sqlx::AssertSqlSafe(change)).execute(&mut vault).await.unwrap();
        assert!(page.me().await.unwrap_err().is_signed_out(), "{passed}");
    }
    hub.running.stop().await.unwrap();
}

fn invites_and_hushes(asked: &str) -> &'static str {
    match asked {
        _ if asked.contains("Invite my sister") => {
            r#"call use_sharing {"what":"Inviting your sister's home","action":"homes.invite","input":{"find":[]}}"#
        }
        _ if asked.contains("Hush") => {
            r#"call use_app {"what":"Hiding it","action":"notices.want","input":{"kind":"sign-ins:sign-in","wanted":false}}"#
        }
        _ => "All right",
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_assistant_lets_nobody_in_for_somebody_in_a_browser() {
    let (hub, emil, _) = hub().await;
    emil.set_from_anywhere(BROWSERS).await.unwrap();
    let asked = common::model::model(&emil, invites_and_hushes).await;
    let inside = Page::open(&hub).await.unwrap().sign_in("emil", "correct horse").await;
    let chat = inside.session.ai().start(&NewConversation::default()).await.unwrap().id;
    inside.session.ai().say(chat, "Invite my sister").await.unwrap();
    let call = until("a question", || async {
        let calls = emil.ai().conversation(chat).await.unwrap().calls;
        calls.into_iter().find(|call| matches!(call.waits_for, Some(WaitsFor::Approval { .. })))
    })
    .await;
    assert!(
        matches!(call.waits_for, Some(WaitsFor::Approval { can_always: false, can_repeat: false, .. })),
        "{call:?}"
    );
    let refused = inside.session.ai().answer(call.id, &Answer::AllowOnce).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::NotAllowed);
    assert!(emil.homes().await.unwrap().invitations.is_empty());
    emil.ai().answer(call.id, &Answer::AllowOnce).await.unwrap();
    until("the invitation", || async { emil.homes().await.unwrap().invitations.pop() }).await;

    // Nor does it keep from them who got in.
    inside.session.ai().say(chat, "Hush").await.unwrap();
    until("its answer", || async { asked.lock().last().unwrap().contains("Not found").then_some(()) }).await;
    assert!(emil.notices().await.unwrap().iter().any(|notice| notice.kind == "sign-ins:sign-in"));
    assert!(emil.notice_kinds().await.unwrap().iter().all(|kind| kind.wanted));
    hub.running.stop().await.unwrap();
}
