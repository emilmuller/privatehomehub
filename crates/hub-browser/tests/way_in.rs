//! Somebody signs in to a made-up health service through a made-up bank, and approves it on a made-up phone. The next time
//! the hub does the steps for them. Skipped where there is no browser.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use futures::future::BoxFuture;
use hub_browser::{
    Browsers, Does, Held, Helps, Internet, Keep, Press, Profile, Progress, Reach, ThisComputer, View, WayIn,
};
use parking_lot::Mutex;
use uuid::Uuid;

const HERE: Reach = Reach { this_computer: ThisComputer::Everything, internet: Internet::Only(Vec::new()) };

/// Everything stands where a test can press it.
const STYLE: &str = "<!doctype html><style>* { margin: 0 } .a, .b, .c { position: absolute; left: 20px; width: 200px; \
                     height: 30px; box-sizing: border-box } .a { top: 20px } .b { top: 70px } .c { top: 120px } \
                     iframe { position: absolute; left: 100px; top: 100px; width: 400px; height: 300px; border: 0 }</style>";

const BANK: &str = r#"<div id="all"></div><script>
const show = html => { all.innerHTML = html; };
const wait = async () => {
    show('<p>Approve in your app</p>');
    while (await (await fetch('/approved')).text() !== 'yes') await new Promise(done => setTimeout(done, 100));
    parent.postMessage('approved', '*');
};
const first = () => {
    show('<label class="a">Number <input id="who"></label><button class="b">Next</button>');
    document.querySelector('button').onclick = async () => {
        if (who.value !== '01017012345') return show('Wrong number: ' + who.value);
        if (await (await fetch('/wants-password')).text() !== 'yes') return wait();
        show('<input class="a" id="word" type="password" aria-label="Your word"><button class="b">Next</button>');
        document.querySelector('button').onclick = () => word.value === 'tea' ? wait() : first();
    };
};
first();
</script>"#;

#[derive(Clone, Default)]
struct Pretend {
    port: u16,
    is_approved: Arc<AtomicBool>,
    wants_password: Arc<AtomicBool>,
    is_signed_in: Arc<AtomicBool>,
}

fn yes(is: &AtomicBool) -> &'static str {
    if is.load(Ordering::Relaxed) { "yes" } else { "no" }
}

async fn pretend() -> (String, Pretend) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let pretend = Pretend { port, ..Pretend::default() };
    let start = async |State(its): State<Pretend>, headers: HeaderMap| -> Response {
        let host = headers[header::HOST].to_str().unwrap().split('.').next().unwrap().to_owned();
        let port = its.port;
        let html = match host.as_str() {
            "health" if its.is_signed_in.load(Ordering::Relaxed) => {
                "<h1>Your letters</h1><a class=a href=/letter>New</a>".into()
            }
            "health" => {
                let has_cookies = headers.get(header::COOKIE).is_some();
                let cookies =
                    "<button class=c onclick=\"document.cookie = 'fine=1; Max-Age=9999'; this.remove()\">Fine</button>";
                format!(
                    "<h1>Health</h1><a class=b href='http://id.localhost:{port}/'>Log in</a>{}",
                    if has_cookies { "" } else { cookies }
                )
            }
            "id" => "<a class=a href=/letter>By letter</a><a class=b href=/bank>By bank</a>".into(),
            _ => BANK.into(),
        };
        Html(format!("{STYLE}{html}")).into_response()
    };
    let bank = async |State(its): State<Pretend>| {
        let port = its.port;
        Html(format!(
            "{STYLE}<iframe src='http://bank.localhost:{port}/'></iframe><script>onmessage = () => \
             location.href = 'http://health.localhost:{port}/in';</script>"
        ))
    };
    let app = Router::new()
        .route("/", get(start))
        .route("/letter", get(async || Html(format!("{STYLE}<p>A letter</p><button class=a>Order</button>"))))
        .route("/bank", get(bank))
        .route("/approved", get(async |State(its): State<Pretend>| yes(&its.is_approved)))
        .route("/wants-password", get(async |State(its): State<Pretend>| yes(&its.wants_password)))
        .route(
            "/in",
            get(async |State(its): State<Pretend>| {
                its.is_signed_in.store(true, Ordering::Relaxed);
                Redirect::to("/")
            }),
        )
        .with_state(pretend.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://health.localhost:{port}/"), pretend)
}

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

/// The hands of a person.
struct Person(View);

impl Person {
    async fn press(&self, at: (f32, f32)) {
        for press in [Press::Down, Press::Up] {
            self.0.press(press, at, 1);
        }
        tokio::time::sleep(Duration::from_millis(900)).await;
    }

    fn types(&self, text: &str) {
        for letter in text.chars().map(String::from) {
            for press in [Press::Down, Press::Up] {
                self.0.key(&letter, Some(&letter), Held::default(), press);
            }
        }
    }

    async fn enters(&self) {
        for press in [Press::Down, Press::Up] {
            self.0.key("Enter", Some("\r").filter(|_| press == Press::Down), Held::default(), press);
        }
        tokio::time::sleep(Duration::from_millis(900)).await;
    }

    /// Waits until it is that far, and says what it was before that.
    async fn sees(&self, wanted: Progress) -> Vec<Progress> {
        let mut now = self.0.sign_in();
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

const FIRST: (f32, f32) = (60., 35.);
const SECOND: (f32, f32) = (60., 85.);
const THIRD: (f32, f32) = (60., 135.);
/// Where the frame of the bank is on the page.
const FRAME: (f32, f32) = (100., 100.);

fn in_frame(at: (f32, f32)) -> (f32, f32) {
    (at.0 + FRAME.0, at.1 + FRAME.1)
}

#[tokio::test]
async fn the_hub_does_the_steps_of_a_sign_in_the_next_time() {
    if !Browsers::is_there() {
        return;
    }
    let place = tempfile::tempdir().unwrap();
    let (address, pretend) = pretend().await;
    let profile = Profile {
        id: Uuid::now_v7(),
        sites: vec![hub_sites::site(&address).unwrap()],
        key: [3; 32].into(),
        keep: Arc::new(Shelf::default()),
    };
    let browsers = Browsers::new(place.path().join("browser"), HERE);
    let begin = async |known: Option<WayIn>| {
        let me = Uuid::now_v7();
        let tab = browsers.kept(me, &profile).await.unwrap();
        tab.lock().await.go_to(&address).await.unwrap();
        tab.lock().await.set_private(true);
        browsers.lead_in(me, known, Helps::Along).await.unwrap();
        tokio::time::sleep(Duration::from_millis(900)).await;
        let person = Person(tab.lock().await.view());
        (me, tab, person)
    };
    let again = |is_approved, wants_password| {
        pretend.is_signed_in.store(false, Ordering::Relaxed);
        pretend.is_approved.store(is_approved, Ordering::Relaxed);
        pretend.wants_password.store(wants_password, Ordering::Relaxed);
    };

    // The first time they do everything themselves, with a detour and a password that is wrong at first.
    again(true, true);
    let (me, tab, person) = begin(None).await;
    person.press(THIRD).await;
    person.press(SECOND).await;
    person.press(FIRST).await;
    person.press(FIRST).await;
    person.0.back();
    tokio::time::sleep(Duration::from_millis(900)).await;
    person.press(SECOND).await;
    for word in ["coffee", "tea"] {
        person.press(in_frame((100., 35.))).await;
        person.types("01017012345");
        person.press(in_frame(SECOND)).await;
        person.press(in_frame((100., 35.))).await;
        person.types(word);
        person.press(in_frame(SECOND)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(pretend.is_signed_in.load(Ordering::Relaxed));
    person.press(FIRST).await;
    let way = tab.lock().await.way_in().await.unwrap();
    let steps: Vec<_> = way.steps.iter().map(|turn| (turn.name.as_str(), &turn.does)).collect();
    let number = Does::Fill("01017012345".into());
    assert_eq!(
        steps,
        [
            ("Fine", &Does::Press),
            ("Log in", &Does::Press),
            ("By bank", &Does::Press),
            ("Number", &number),
            ("Next", &Does::Press),
            ("Your word", &Does::Theirs),
            ("Next", &Does::Press),
        ]
    );
    assert!(!serde_json::to_string(&way).unwrap().contains("coffee"));
    assert_eq!(way.through(&profile.sites).len(), 2);
    drop(tab);
    browsers.close(me).await;

    // The next time they only enter the password and approve.
    again(false, true);
    let (me, tab, person) = begin(Some(way)).await;
    let before = person.sees(Progress::Theirs).await;
    assert!(before.iter().all(|before| *before == Progress::Goes), "{before:?}");
    person.press(in_frame((100., 35.))).await;
    person.types("tea");
    person.enters().await;
    person.press(in_frame(SECOND)).await;
    person.sees(Progress::Waits).await;
    pretend.is_approved.store(true, Ordering::Relaxed);
    person.sees(Progress::Done).await;
    let way = tab.lock().await.way_in().await.unwrap();
    drop(tab);
    browsers.close(me).await;

    // And if the bank asks for no password, they do nothing at all on the page.
    again(false, false);
    let (me, tab, person) = begin(Some(way.clone())).await;
    let before = person.sees(Progress::Waits).await;
    assert!(!before.contains(&Progress::Theirs), "{before:?}");
    pretend.is_approved.store(true, Ordering::Relaxed);
    person.sees(Progress::Done).await;
    // What it knew about the password is not forgotten.
    assert_eq!(tab.lock().await.way_in().await.unwrap(), way);
    drop(tab);
    browsers.close(me).await;
    browsers.stop().await;
}
