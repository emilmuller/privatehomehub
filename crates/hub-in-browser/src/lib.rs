//! A trial, see the crate's description. The page has what costs the most in our app: a full week that scrolls, cards,
//! glass in front of it, text fields and emoji. Its events are made up. The sign-in page comes first, and says nothing
//! about the home.

mod page;
mod sign_in;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div};
use hub_ui::{ActiveStyle, Style, ground};

use crate::{page::Page, sign_in::SignIn};

/// What is in the only window there is.
struct Whole {
    sign_in: Entity<SignIn>,
    page: Option<Entity<Page>>,
    _follows: Vec<gpui_kit::Subscription>,
}

impl Render for Whole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let whole = div().size_full().relative().font_family(style.text_font.clone()).child(ground());
        match &self.page {
            Some(page) => whole.child(page.clone()),
            None => whole.child(self.sign_in.clone()),
        }
    }
}

/// Opens the window with the sign-in page.
pub fn open(cx: &mut App) {
    hub_ui::init(cx);
    let opening = gpui_kit::open_window(hub_ui::window_options(), cx, |window, cx| {
        cx.new(|cx| {
            let whole = cx.entity().downgrade();
            let go_on = move |_: SharedString, window: &mut Window, cx: &mut App| {
                let _ = whole.update(cx, |this: &mut Whole, cx| {
                    this.page = Some(cx.new(|cx| Page::new(window, cx)));
                    cx.notify();
                });
            };
            let follows = Style::follow_system(window, cx).into_iter().collect();
            Whole { sign_in: cx.new(|_| SignIn::new(go_on)), page: None, _follows: follows }
        })
    });
    cx.spawn(async move |_| opening.await.map(drop)).detach_and_log_err(cx);
}

#[cfg(target_family = "wasm")]
mod in_browser {
    use std::{borrow::Cow, cell::RefCell, rc::Rc, sync::Arc};

    use gpui_kit::{
        Application, ApplicationHandle,
        web::{CanvasFontFallback, WebBackendPreference, WebPlatform},
    };
    use wasm_bindgen::prelude::*;

    thread_local! {
        static APP: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
    }

    #[wasm_bindgen]
    pub fn run() {
        console_error_panic_hook::set_once();
        let _ = console_log::init_with_level(log::Level::Warn);
        gpui_kit::platform::web_init();
        let platform = WebPlatform::new_with_backend_and_font_fallback(
            false,
            WebBackendPreference::Auto,
            CanvasFontFallback::EmojiAndCjk,
        );
        let app = Application::with_platform(Rc::new(platform)).with_assets(hub_ui::Assets);
        let _: Arc<()> = Arc::default();
        let handle = app.run_embedded(|cx| {
            let plex = include_bytes!("../fonts/IBMPlexSans-Regular.ttf").as_slice();
            let _ = cx.text_system().add_fonts(vec![Cow::Borrowed(plex)]);
            super::open(cx);
        });
        APP.with(|app| app.replace(Some(handle)));
    }
}
