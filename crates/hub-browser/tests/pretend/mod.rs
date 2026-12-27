//! Made-up websites, and the hands of a person who signs in to them.
#![allow(dead_code)]

use std::{
    collections::{HashMap, HashSet},
    io,
    sync::Arc,
    time::Duration,
};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, Uri, header},
    response::Html,
};
use futures::future::BoxFuture;
use hub_browser::{
    Browsers, Held, Helps, Internet, Keep, PasskeyAnswer, Press, Profile, Progress, Reach, Sight, Tab, ThisComputer,
    View, WayIn,
};
use hub_passkey::{Ask, Authenticator, New, Verifies, pretend::Pretend};
use parking_lot::{Mutex, MutexGuard};
use tokio::sync::broadcast::Receiver;
use uuid::Uuid;

const HERE: Reach = Reach { this_computer: ThisComputer::Everything, internet: Internet::Only(Vec::new()) };

const STYLE: &str = "<!doctype html><meta charset=utf-8><style>* { margin: 0 } .line { position: absolute; left: 20px; \
                     height: 30px } .line input:not([type=checkbox]), .line select { position: absolute; left: 300px; \
                     width: 200px } #pad button { width: 30px; padding: 0 } iframe { position: absolute; left: 20px; top: 300px; width: 400px; height: 200px; \
                     border: 0 }</style>";
/// Where a frame begins, see the style.
const FRAME: (f32, f32) = (20., 300.);

/// What somebody wants from a made-up website.
pub struct Asked {
    pub site: String,
    pub path: String,
    pub query: String,
    pub port: u16,
}

#[derive(Default)]
struct State_ {
    is_approved: bool,
    code: String,
    signed_in: HashSet<String>,
    visits: HashMap<String, usize>,
}

#[derive(Clone, Default)]
pub struct World(Arc<Mutex<State_>>);

impl World {
    fn now(&self) -> MutexGuard<'_, State_> {
        self.0.lock()
    }

    pub fn approve(&self, is: bool) {
        self.now().is_approved = is;
    }

    pub fn set_code(&self, code: &str) {
        self.now().code = code.into();
    }

    pub fn code(&self) -> String {
        self.now().code.clone()
    }

    pub fn enter(&self, site: &str) {
        self.now().signed_in.insert(site.into());
    }

    pub fn is_in(&self, site: &str) -> bool {
        self.now().signed_in.contains(site)
    }

    /// How often somebody was there.
    pub fn visits(&self, site: &str) -> usize {
        self.now().visits.get(site).copied().unwrap_or_default()
    }
}

type Page = fn(&Asked, &World) -> Html<String>;

#[derive(Default)]
struct Shelf(Mutex<Option<Vec<u8>>>);

impl Keep for Shelf {
    fn read(&self) -> BoxFuture<'_, io::Result<Option<Vec<u8>>>> {
        Box::pin(async { Ok(self.0.lock().clone()) })
    }

    fn write(&self, encrypted: Vec<u8>) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async {
            *self.0.lock() = Some(encrypted);
            Ok(())
        })
    }
}

/// All made-up websites, and a browser that is kept for one of them.
pub struct Sites {
    pub world: World,
    site: String,
    port: u16,
    browsers: Browsers,
    profile: Profile,
    /// What the person has in front of them, if they have any.
    passkeys: Option<Pretend>,
    _folder: tempfile::TempDir,
}

/// `site` is the one that somebody signs in to.
pub async fn sites(site: &str, page: Page) -> Sites {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let world = World::default();
    let show = async move |State(world): State<World>, headers: HeaderMap, uri: Uri| {
        let host = headers[header::HOST].to_str().unwrap();
        let site = host.split('.').next().unwrap().to_owned();
        let asked = Asked { site, path: uri.path().into(), query: uri.query().unwrap_or_default().into(), port };
        if asked.path == "/approved" {
            return Html(if world.now().is_approved { "yes" } else { "no" }.to_owned());
        }
        if asked.path == "/" {
            *world.now().visits.entry(asked.site.clone()).or_default() += 1;
        }
        let Html(html) = page(&asked, &world);
        Html(format!("{STYLE}{html}"))
    };
    let app = Router::new().fallback(show).with_state(world.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let folder = tempfile::tempdir().unwrap();
    let profile = Profile {
        id: Uuid::now_v7(),
        sites: vec![format!("{site}.localhost")],
        key: [3; 32].into(),
        keep: Arc::new(Shelf::default()),
    };
    let browsers = Browsers::new(folder.path().join("browser"), HERE);
    Sites { world, site: site.into(), port, browsers, profile, passkeys: None, _folder: folder }
}

/// The app of the person, which asks for their passkeys.
async fn give_passkeys(mut sights: Receiver<Sight>, view: View, passkeys: Pretend) {
    while let Ok(sight) = sights.recv().await {
        let Sight::Passkey(ask) = sight else { continue };
        let only: Vec<Vec<u8>> = ask.only.iter().map(|id| id.0.clone()).collect();
        let question = Ask {
            rp_id: &ask.rp_id,
            client_data: ask.client_data.as_bytes(),
            only: &only,
            is_elsewhere: false,
            secret_for: None,
            verifies: Verifies::Preferred,
        };
        let answer = passkeys.ask(&question).ok().map(|answer| PasskeyAnswer {
            credential_id: answer.credential_id.into(),
            user: answer.user.map(Into::into),
            authenticator_data: answer.authenticator_data.into(),
            signature: answer.signature.into(),
        });
        view.give_passkey(ask.id, answer.as_ref());
    }
}

impl Sites {
    /// The person has a passkey for this website.
    pub fn with_passkey(mut self) -> Self {
        let passkeys = Pretend::default();
        let new = New {
            rp_id: &format!("{}.localhost", self.site),
            rp_name: "Made up",
            user: b"bob",
            username: "bob",
            name: "Bob",
            client_data: b"{}",
            known: &[],
            secret_for: b"",
        };
        passkeys.create(&new).unwrap();
        self.passkeys = Some(passkeys);
        self
    }

    pub fn address(&self, path: &str) -> String {
        format!("http://{}.localhost:{}{path}", self.site, self.port)
    }

    pub async fn first(&self) -> Person {
        self.begin(None, Helps::Not).await
    }

    /// The website has signed them out since then.
    pub async fn again(&self, way: &WayIn) -> Person {
        self.world.now().signed_in.clear();
        self.begin(Some(way.clone()), Helps::Along).await
    }

    /// The same without anybody who looks at it.
    pub async fn alone(&self, way: &WayIn) -> Person {
        self.world.now().signed_in.clear();
        self.begin(Some(way.clone()), Helps::Alone).await
    }

    async fn begin(&self, known: Option<WayIn>, helps: Helps) -> Person {
        let me = Uuid::now_v7();
        let tab = self.browsers.kept(me, &self.profile).await.unwrap();
        tab.lock().await.let_passkeys(self.passkeys.is_some()).await.unwrap();
        tab.lock().await.go_to(&self.address("/")).await.unwrap();
        tab.lock().await.set_private(true);
        let view = tab.lock().await.view();
        // Before the hub presses anything, because it can be quick.
        if let Some(passkeys) = self.passkeys.clone() {
            tokio::spawn(give_passkeys(view.sights(), view.clone(), passkeys));
        }
        self.browsers.lead_in(me, known, helps).await.unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        Person { me, tab, view, browsers: self.browsers.clone() }
    }

    /// They are in now. Returns how they did it.
    pub async fn done(&self, person: Person) -> WayIn {
        assert!(self.world.is_in(&self.site), "nobody is signed in to {}", self.site);
        // Nobody says that before they see it.
        let is_there = async {
            while person.tab.lock().await.address().await.unwrap().as_str() != self.address("/") {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), is_there).await.expect("they don't get to their account");
        let way = person.tab.lock().await.way_in().await.unwrap();
        self.browsers.close(person.me).await;
        way
    }
}

/// The hands of a person.
pub struct Person {
    me: Uuid,
    tab: Arc<tokio::sync::Mutex<Tab>>,
    view: View,
    browsers: Browsers,
}

impl Person {
    pub async fn leaves(self) {
        self.browsers.close(self.me).await;
    }

    async fn press_at(&self, at: (f32, f32)) {
        for press in [Press::Down, Press::Up] {
            self.view.press(press, at, 1);
        }
        self.browsers.follow(self.me).await;
        self.settles().await;
    }

    pub async fn settles(&self) {
        tokio::time::sleep(Duration::from_millis(600)).await;
        self.browsers.follow(self.me).await;
    }

    /// Presses what is on a line of the page.
    pub async fn press(&self, line: usize) {
        self.press_at((35., 30. + 50. * line as f32)).await;
    }

    async fn press_field(&self, line: usize) {
        self.press_at((400., 30. + 50. * line as f32)).await;
    }

    pub async fn press_in_frame(&self, line: usize) {
        self.press_at((FRAME.0 + 26., FRAME.1 + 30. + 50. * line as f32)).await;
    }

    /// Presses one of many small buttons on a line.
    pub async fn press_small(&self, line: usize, number: usize) {
        self.press_at((35. + 30. * number as f32, 30. + 50. * line as f32)).await;
    }

    /// Goes to the field on a line and writes there.
    pub async fn write(&self, line: usize, text: &str) {
        self.press_field(line).await;
        for letter in text.chars().map(String::from) {
            for press in [Press::Down, Press::Up] {
                self.view.key(&letter, Some(letter.as_str()).filter(|_| press == Press::Down), Held::default(), press);
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    async fn key(&self, key: &str, text: Option<&str>) {
        for press in [Press::Down, Press::Up] {
            self.view.key(key, text.filter(|_| press == Press::Down), Held::default(), press);
        }
    }

    pub async fn enter(&self) {
        self.key("Enter", Some("\r")).await;
        self.settles().await;
    }

    /// Chooses with the keyboard, because the list itself is a window of the system.
    pub async fn choose(&self, line: usize, down: usize) {
        self.press_field(line).await;
        for _ in 0..down {
            self.key("ArrowDown", None).await;
        }
        self.enter().await;
    }

    pub async fn open(&self, address: &str) {
        self.view.open(address);
        self.settles().await;
    }

    /// Presses what is on a line and is in with that, before the hub gets to look at the page again.
    pub async fn is_in_at_once(self, line: usize) -> WayIn {
        let mut tab = self.tab.lock().await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        for press in [Press::Down, Press::Up] {
            self.view.press(press, (35., 30. + 50. * line as f32), 1);
        }
        tokio::time::sleep(Duration::from_millis(600)).await;
        let way = tab.way_in().await.unwrap();
        drop(tab);
        self.browsers.close(self.me).await;
        way
    }

    /// Waits until it is that far, and says what it was before that.
    pub async fn sees(&self, wanted: Progress) -> Vec<Progress> {
        let mut now = self.view.sign_in();
        let mut before = Vec::new();
        let wait = async {
            loop {
                let is = *now.borrow_and_update();
                if is == wanted {
                    return;
                }
                before.push(is);
                now.changed().await.unwrap();
            }
        };
        let came = tokio::time::timeout(Duration::from_secs(20), wait).await;
        assert!(came.is_ok(), "never {wanted:?}, only {before:?}");
        before
    }
}
