//! The address that leads to the hub from the internet, for browsers, guests of a meeting, and apps that somebody else
//! made. An administrator gets one from Tailscale without leaving the app for longer than it takes to sign in there, or
//! enters one of their own.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable, Pixels, SharedString, Window, div, px};
use hub_app::{Account, AskHub, Loaded, failure};
use hub_client::protocol::{
    AWAY,
    web_address::{AddressFrom, AddressState, WebAddressSetup},
};
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Copyable, Field, Icon, Notice, Segmented, StyledText, Tone, close_dialog,
    dialog_buttons, dialog_content_above, expect_height, open_dialog, row, row_icon, smooth,
};

const WHOSE: &[&str] = &["Tailscale", "Your own"];
/// Says nothing about whose it is.
const NAME: &str = "home";
/// How much more than a line it takes to say what is wrong with an address.
const TROUBLE: Pixels = px(56.);

/// What it is now, with the way to change it.
pub fn web_address(setup: &WebAddressSetup, cx: &App) -> impl IntoElement + use<> {
    let address = setup.address.as_deref().map(plain);
    let (words, action, is_wrong) = match (&setup.state, address) {
        (AddressState::Works, Some(address)) => {
            (format!("Links you share, browsers and connected apps reach your home at {address}."), "Change", false)
        }
        (AddressState::Off, _) => (
            "Needed for links to albums and meetings, signing in with a browser, and connected apps.".into(),
            "Set up",
            false,
        ),
        (AddressState::SignIn { .. } | AddressState::Approve { .. } | AddressState::Allow { .. }, _) => {
            ("Continue at Tailscale to finish the setup.".into(), "Continue", false)
        }
        (AddressState::Fails { .. } | AddressState::Broken { .. }, _) => {
            ("Your home can't be reached at its web address.".into(), "Details", true)
        }
        _ => ("Setting up the address…".into(), "Details", false),
    };
    // Whoever starts the hub with an option for it has decided already.
    let is_fixed = setup.from.is_none() && setup.address.is_some();
    let change = (!is_fixed).then(|| {
        Button::new("change-web-address", action).on_click(|_, window, cx| set_up(window, cx)).into_any_element()
    });
    let style = cx.style();
    let color = if is_wrong { style.colors.critical } else { style.colors.text_secondary };
    row(row_icon(Icon::Globe, cx).text_color(color), "Web address", words, change.into_iter().collect(), false, cx)
}

fn plain(address: &str) -> &str {
    address.trim_start_matches("https://")
}

struct SettingUp {
    setup: Loaded<WebAddressSetup>,
    /// Chooses another one although there is one.
    changes: bool,
    own: bool,
    name: Entity<InputState>,
    address: Entity<InputState>,
    is_busy: bool,
    trouble: Option<SharedString>,
}

pub fn set_up(window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| {
        let setting_up = cx.new(|cx| SettingUp::new(window, cx));
        let focus = setting_up.read(cx).name.focus_handle(cx);
        Asked::focused(setting_up, focus)
    };
    expect_height("Web address", px(560.), cx);
    open_dialog("Web address", px(560.), make, window, cx);
}

impl SettingUp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(NAME));
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("https://home.example.com"));
        for field in [&name, &address] {
            cx.subscribe_in(field, window, |this, _, event, _, cx| match event {
                InputEvent::PressEnter { .. } => this.choose(cx),
                _ => cx.notify(),
            })
            .detach();
        }
        Loaded::follow(
            cx,
            &[AWAY],
            |this: &mut Self| &mut this.setup,
            |session| async move { session.web_address().await },
        );
        Self { setup: Loaded::Loading, changes: false, own: false, name, address, is_busy: false, trouble: None }
    }

    /// What the hub is asked for.
    fn wish(&self, cx: &App) -> Option<AddressFrom> {
        let typed = |field: &Entity<InputState>| {
            let typed = field.read(cx).value().trim().to_owned();
            (!typed.is_empty()).then_some(typed)
        };
        match self.is_own() {
            true => typed(&self.address).map(|address| AddressFrom::Own { address }),
            false => typed(&self.name).map(|name| AddressFrom::Tailscale { name }),
        }
    }

    fn is_own(&self) -> bool {
        self.own || self.setup.ready().is_some_and(|setup| !setup.has_tailscale)
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        if let Some(wish) = self.wish(cx) {
            self.ask(Some(wish), cx);
        }
    }

    fn ask(&mut self, from: Option<AddressFrom>, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        (self.is_busy, self.trouble) = (true, None);
        let session = Account::session(cx);
        let ask = async move {
            session.choose_web_address(from).await?;
            session.web_address().await
        };
        cx.ask(ask, |this, answer, cx| {
            this.is_busy = false;
            match answer {
                Ok(setup) => (this.setup, this.changes) = (Loaded::Ready(setup), false),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Where an address can come from.
    fn choice(&self, setup: &WebAddressSetup, cx: &Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let words = |words: String| div().text_body(&style).child(words).into_any_element();
        let small = |words: String| div().text_caption(&style).child(words).into_any_element();
        let whose = setup.has_tailscale.then(|| {
            let this = cx.weak_entity();
            let whose = Segmented::new("whose-address", WHOSE, usize::from(self.own), move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    (this.own, this.trouble) = (index == 1, None);
                    cx.notify();
                });
            });
            div().flex().child(whose).into_any_element()
        });
        let content = if self.is_own() {
            vec![
                words(format!(
                    "Use a domain that you own. Set up a reverse proxy or a tunnel, such as Cloudflare Tunnel, that sends \
                     visitors to {} on the computer with your hub.",
                    setup.listens_at
                )),
                Field::new(&self.address, "Address").into_any_element(),
                small(
                    "A tunnel provider that decrypts the connection, such as Cloudflare, could change the page that people \
                     sign in on."
                        .into(),
                ),
            ]
        } else {
            vec![
                words(
                    "Tailscale gives your home a free address that stays the same, and passes on the encrypted connection. \
                     It can't read what's in it. You need a Tailscale account, which you can create in the next step."
                        .into(),
                ),
                Field::new(&self.name, "Name").into_any_element(),
                small(format!(
                    "Your address will look like {}.tail1234.ts.net. Anyone can look it up in a public list, so choose a name \
                     that doesn't say who you are or where you live.",
                    self.name.read(cx).value().trim()
                )),
            ]
        };
        whose.into_iter().chain(content).collect()
    }

    /// How far the hub is with the one that somebody chose.
    fn progress(&self, setup: &WebAddressSetup, cx: &Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let words = |words: String| div().text_body(&style).child(words).into_any_element();
        let page = |id, label, url: &String| {
            let url = url.clone();
            let open = Button::new(id, label).primary().on_click(move |_, _, cx| cx.open_url(&url));
            div().flex().child(open).into_any_element()
        };
        let address = setup.address.clone().map(|address| {
            Card::new().flush().child(Copyable::new("web-address", "Web address", address)).into_any_element()
        });
        match &setup.state {
            AddressState::SignIn { url } => vec![
                words("Sign in to Tailscale to connect your hub. This window continues when you're done.".into()),
                page("sign-in-to-tailscale", "Sign in to Tailscale", url),
            ],
            AddressState::Approve { url } => vec![
                words("Your Tailscale network asks for approval of new devices. Approve the hub there.".into()),
                page("approve-at-tailscale", "Open Tailscale", url),
            ],
            AddressState::Allow { url } => vec![
                words("Turn on Tailscale Funnel, so that your hub can be reached from the internet.".into()),
                page("allow-at-tailscale", "Open Tailscale", url),
            ],
            AddressState::Works => {
                let expires = setup.expires.map(|expires| {
                    let day = expires.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%-d %B %Y");
                    words(format!("Tailscale asks you to sign in again by {day}."))
                });
                address
                    .into_iter()
                    .chain([words("Your home can be reached at this address.".into())])
                    .chain(expires)
                    .collect()
            }
            AddressState::Fails { leads_elsewhere } => {
                let trouble = if *leads_elsewhere {
                    "Another server responds at this address."
                } else {
                    "Your hub can't be reached at this address."
                };
                let check = match &setup.from {
                    Some(AddressFrom::Own { .. }) => {
                        format!("Check that the address leads to {} on the computer with your hub.", setup.listens_at)
                    }
                    _ => "Check that the computer with your hub is connected to the internet.".into(),
                };
                let notice = Notice::new(Tone::Caution, trouble).into_any_element();
                address.into_iter().chain([notice, words(check)]).collect()
            }
            AddressState::Broken { error } => {
                vec![Notice::new(Tone::Caution, format!("Tailscale isn't working: {error}")).into_any_element()]
            }
            AddressState::Checking => address
                .into_iter()
                .chain([words("Checking the address. It can take up to 10 minutes until a new address works.".into())])
                .collect(),
            _ => vec![words("Connecting to Tailscale…".into())],
        }
    }
}

impl Render for SettingUp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let about = "With a web address, you can send anyone a link to an album, a file or a meeting, and people in your \
                     home can sign in with a browser. The assistants and calendar programs you connect can use it as well.";
        let setup = self.setup.ready().cloned();
        let is_choosing = self.changes || setup.as_ref().is_some_and(|setup| setup.from.is_none());
        let content = match &setup {
            None => vec![],
            Some(setup) if is_choosing => self.choice(setup, cx),
            Some(setup) => self.progress(setup, cx),
        };
        let words = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(about))
            .children(content);
        let close = |words| Button::new("close", words).on_click(|_, window, cx| close_dialog(window, cx));
        let buttons = if is_choosing {
            let next = Button::new("choose-address", "Continue")
                .primary()
                .busy(self.is_busy)
                .disabled(self.wish(cx).is_none())
                .on_click(cx.listener(|this, _, _, cx| this.choose(cx)));
            dialog_buttons(next, close("Cancel"), None, cx).into_any_element()
        } else {
            let change = Button::new("change", "Change").on_click(cx.listener(|this, _, _, cx| {
                this.changes = true;
                cx.notify();
            }));
            let remove = Button::new("remove-address", "Remove")
                .busy(self.is_busy)
                .on_click(cx.listener(|this, _, _, cx| this.ask(None, cx)));
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .when(setup.is_some(), |this| this.child(remove).child(change))
                .child(div().flex_1())
                .child(close("Close"))
                .into_any_element()
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, words));
        let under = if trouble.is_some() { TROUBLE } else { px(0.) };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(dialog_content_above(under, words, window, cx))
            .child(smooth("trouble").in_gap(px(10.)).children(trouble))
            .child(buttons)
    }
}
