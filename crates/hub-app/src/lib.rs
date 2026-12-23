//! What every part of the desktop app shares. A new feature, such as the calendar, is a crate that builds on this
//! one and on `hub-ui`, and gives the app a page to show.
//!
//! - [`online`] runs a call to the hub and brings the answer back to the user interface.
//! - [`Loaded`] is something that comes from the hub and may still be on its way. [`Loaded::follow`] keeps it up to date
//!   when somebody else changes it.
//! - [`keep`] holds on to something while people go to other places in the app.
//! - [`Account`] is who is signed in.
//! - [`HubIs`] says whether the hub answers.
//! - [`HomeLocation`] is where the family lives, and [`HomeWeather`] what it is like outside.
//! - [`Section`] is a place to go in the app. Every feature exports one, and [`set_badge`] says that something new is
//!   there.
//! - [`nudge`] gets somebody's attention, also when they are busy with something else.
//! - [`open`] shows a file in the program somebody likes to use for it.
//! - [`words`] says things the way the whole app says them.

mod facts;
mod kept;
mod loaded;
mod news;
mod nudge;
mod online;
pub mod open;
mod section;
pub mod words;

pub use facts::{HomeLocation, HomeWeather};
pub use kept::{keep, let_go};
pub use loaded::Loaded;
pub use news::{HubIs, on_any_change, on_change};
pub use nudge::{Nudge, nudge, nudges, take_back};
pub use online::{Online, follow, online};
pub use section::{Badges, Destination, Goal, Section, go_to, go_to_screen, go_to_screen_called, set_badge};

use gpui_kit::{App, BorrowAppContext, Global, SharedString, Window};
use hub_client::{
    Error, Session,
    protocol::{Me, TEST_HOME_PORT},
};

/// Who is signed in, for as long as the main part of the app is open.
#[derive(Clone)]
pub struct Account {
    pub session: Session,
    pub me: Me,
}

impl Global for Account {}

impl Account {
    pub fn session(cx: &App) -> Session {
        cx.global::<Self>().session.clone()
    }
}

/// Set when the hub turns out not to accept this device any more. The app watches it and goes back to signing in.
#[derive(Default)]
pub struct SignedOut(pub bool);

impl Global for SignedOut {}

/// Words for what went wrong, after telling the app if it means that the user is signed out.
pub fn failure(error: &Error, cx: &mut App) -> SharedString {
    if error.is_signed_out() {
        cx.update_global::<SignedOut, _>(|signed_out, _| signed_out.0 = true);
    }
    words::explain(error)
}

/// The window of the app, which comes to the front when somebody follows a [`nudge`].
pub fn set_window(window: &Window, cx: &mut App) {
    cx.set_global(nudge::AppWindow(Some(window.window_handle())));
}

pub fn init(cx: &mut App) {
    cx.set_global(Online::start());
    cx.set_global(SignedOut::default());
    cx.set_global(Destination::default());
    cx.set_global(HomeLocation::default());
    cx.set_global(HomeWeather::default());
    cx.set_global(nudge::AppWindow(None));
    news::init(cx);
}

/// Who to sign in at the start, to try things out: `HOMEHUB_SIGN_IN=bob:123` is Bob in the test home on this computer,
/// and `bob:123@192.168.1.20` is somebody elsewhere. Such an app keeps its files apart from the real one. Not in the app
/// that people get.
pub struct TestAccount {
    pub username: String,
    pub password: String,
    pub hub: String,
}

pub fn test_account() -> Option<TestAccount> {
    let who = std::env::var("HOMEHUB_SIGN_IN").ok().filter(|_| cfg!(debug_assertions))?;
    let (username, rest) = who.split_once(':')?;
    let test_home = format!("127.0.0.1:{TEST_HOME_PORT}");
    let (password, hub) = rest.split_once('@').unwrap_or((rest, &test_home));
    Some(TestAccount { username: username.into(), password: password.into(), hub: hub.into() })
}

/// Where the app keeps its own files.
pub fn folder() -> Option<std::path::PathBuf> {
    match std::env::var_os("HOMEHUB_APP_DATA") {
        Some(folder) => Some(folder.into()),
        None => {
            let name = if test_account().is_some() { "test-app" } else { "app" };
            Some(dirs::data_local_dir()?.join("PrivateHomeHub").join(name))
        }
    }
}
