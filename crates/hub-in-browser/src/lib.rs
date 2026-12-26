//! The app as a page, for a computer without the app. `page` has everything around it.
//!
//! The computer may be somebody else's. Until somebody has signed in, the page knows nothing about any home. After that,
//! everything it knows is in its memory only, and signing out loads the page anew.
#![cfg(target_family = "wasm")]

mod back;
mod device;
mod idle;
mod inside;
mod sign_in;

use std::{borrow::Cow, cell::RefCell, rc::Rc, sync::Arc};

use futures::{StreamExt, stream};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Application, ApplicationHandle, Context, Entity, Subscription, Window, div,
    web::{CanvasFontFallback, WebBackendPreference, WebPlatform},
};
use hub_client::{Phone, Reach, Relays, Session};
use hub_ui::{ActiveStyle, Style, ground};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use tracing_subscriber::{filter::LevelFilter, prelude::*};
use wasm_bindgen::prelude::*;

use crate::{inside::Inside, sign_in::SignIn};

/// What the page has found out about where it is.
struct Here {
    /// How far the clock of this computer is behind the right time.
    behind: SignedDuration,
    /// Where homes and other devices look for this page.
    reach: Reach,
}

impl Here {
    fn now(&self) -> Timestamp {
        Timestamp::now().saturating_add(self.behind).unwrap_or(Timestamp::MAX)
    }
}

/// What is in the only window there is.
struct Whole {
    shows: Shows,
    _follows: Vec<Subscription>,
}

enum Shows {
    SignIn(Entity<SignIn>),
    Inside(Entity<Inside>),
}

impl Whole {
    fn new(here: Rc<Here>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sign_in = cx.new(|_| SignIn::new(here));
        let signed_in = cx.subscribe_in(&sign_in, window, |this, _, session: &Session, window, cx| {
            this.shows = Shows::Inside(cx.new(|cx| Inside::new(session.clone(), window, cx)));
            cx.notify();
        });
        let follows = Style::follow_system(window, cx).into_iter().chain([signed_in]).collect();
        Self { shows: Shows::SignIn(sign_in), _follows: follows }
    }
}

impl Render for Whole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let whole = div().size_full().relative().font_family(cx.style().text_font.clone()).child(ground());
        match &self.shows {
            Shows::SignIn(sign_in) => whole.child(sign_in.clone()),
            Shows::Inside(inside) => whole.child(inside.clone()),
        }
    }
}

fn open(here: Rc<Here>, cx: &mut App) {
    hub_ui::init(cx);
    hub_app::init(cx);
    device::init(cx);
    let opening =
        gpui_kit::open_window(hub_ui::window_options(), cx, |window, cx| cx.new(|cx| Whole::new(here, window, cx)));
    cx.spawn(async move |_| opening.await.map(drop)).detach_and_log_err(cx);
}

thread_local! {
    static APP: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
}

/// Starts the app. `name` is what people call this browser, such as `Chrome on Windows`, and `behind` how many
/// milliseconds the clock of this computer is behind the right time. `relays` are only there for a home with its own.
#[wasm_bindgen]
pub fn run(name: String, behind: f64, relays: Vec<String>) {
    console_error_panic_hook::set_once();
    let log = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .without_time()
        .with_writer(tracing_web::MakeWebConsoleWriter::new());
    tracing_subscriber::registry().with(log.with_filter(LevelFilter::WARN)).init();
    let zone = || TimeZone::system().iana_name().unwrap_or("UTC").to_owned();
    Phone { name, zone: Arc::new(zone), looks_around: Arc::new(|| stream::empty().boxed()) }.is_this();
    let relays = if relays.is_empty() { Relays::Public } else { Relays::Own(relays) };
    let here = Here {
        behind: SignedDuration::from_millis(behind as i64),
        reach: Reach::Internet { relays: relays.into(), port: 0 },
    };

    gpui_kit::platform::web_init();
    let platform = WebPlatform::new_with_backend_and_font_fallback(
        false,
        WebBackendPreference::Auto,
        CanvasFontFallback::EmojiAndCjk,
    );
    let app = Application::with_platform(Rc::new(platform)).with_assets(hub_ui::Assets);
    let handle = app.run_embedded(|cx| {
        let plex = include_bytes!("../fonts/IBMPlexSans-Regular.ttf").as_slice();
        if let Err(error) = cx.text_system().add_fonts(vec![Cow::Borrowed(plex)]) {
            tracing::error!(%error, "the font cannot be used");
        }
        open(Rc::new(here), cx);
    });
    APP.with(|app| app.replace(Some(handle)));
}
