//! The address that leads to the hub from the internet, for browsers, guests of a meeting, and apps that somebody else
//! made. There are three ways to get one, and none of them needs a certain company: straight to the hub through the router
//! at home, with Tailscale, or with whatever else leads an address of somebody's own there.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable, Pixels, SharedString, Window, div, px};
use hub_app::{Account, AskHub, Loaded, failure};
use hub_client::protocol::{
    AWAY,
    web_address::{AddressFrom, AddressState, WebAddressSetup},
};
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Copyable, Field, FormGroup, FormOption, Icon, Notice, StyledText, Tone,
    close_dialog, dialog_buttons, dialog_content_above, expect_height, open_dialog, row, row_icon, smooth,
};

use crate::device::device;

/// Where an address can come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Direct,
    Tailscale,
    Own,
}

impl Way {
    const ALL: [Self; 3] = [Self::Direct, Self::Tailscale, Self::Own];

    fn of(from: &AddressFrom) -> Self {
        match from {
            AddressFrom::Direct { .. } => Self::Direct,
            AddressFrom::Tailscale { .. } => Self::Tailscale,
            AddressFrom::Own { .. } => Self::Own,
        }
    }

    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Direct => (
                "Port forwarding",
                "Visitors connect directly to your hub through your router. You don't need an account or a domain, but \
                 your home's public IP address is visible.",
            ),
            Self::Tailscale => (
                "Tailscale",
                "A free address that stays the same, without changing your router. You need a Tailscale account.",
            ),
            Self::Own => (
                "Tunnel or reverse proxy",
                "For Cloudflare Tunnel, ngrok, Caddy, nginx or anything similar. Use your own domain or an address that the \
                 service gives you.",
            ),
        }
    }
}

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
        (AddressState::Forward { .. } | AddressState::Firewall | AddressState::Point { .. }, None) => {
            ("There's one more step before your home can be reached.".into(), "Continue", false)
        }
        (
            AddressState::Fails { .. }
            | AddressState::Broken { .. }
            | AddressState::Forward { .. }
            | AddressState::Firewall
            | AddressState::Point { .. }
            | AddressState::NoPublicAddress
            | AddressState::SharedAddress,
            _,
        ) => ("Your home can't be reached at its web address.".into(), "Details", true),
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

pub fn plain(address: &str) -> &str {
    address.trim_start_matches("https://")
}

struct SettingUp {
    setup: Loaded<WebAddressSetup>,
    /// Chooses another one although there is one.
    changes: bool,
    /// What somebody picked in this window.
    way: Option<Way>,
    name: Entity<InputState>,
    host: Entity<InputState>,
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
        let host = cx.new(|cx| InputState::new(window, cx).placeholder("home.example.com"));
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("https://home.example.com"));
        for field in [&name, &host, &address] {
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
        Self { setup: Loaded::Loading, changes: false, way: None, name, host, address, is_busy: false, trouble: None }
    }

    /// What the hub is asked for.
    fn wish(&self, cx: &App) -> Option<AddressFrom> {
        let typed = |field: &Entity<InputState>| {
            let typed = field.read(cx).value().trim().to_owned();
            (!typed.is_empty()).then_some(typed)
        };
        match self.way() {
            // The hub finds out which one the home has.
            Way::Direct => Some(AddressFrom::Direct { host: typed(&self.host) }),
            Way::Tailscale => typed(&self.name).map(|name| AddressFrom::Tailscale { name }),
            Way::Own => typed(&self.address).map(|address| AddressFrom::Own { address }),
        }
    }

    fn way(&self) -> Way {
        let now = || self.setup.ready().and_then(|setup| setup.from.as_ref()).map(Way::of);
        self.way.or_else(now).unwrap_or(Way::Direct)
    }

    /// Somebody has changed something elsewhere, and the hub looks again right away.
    fn look(&mut self, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        (self.is_busy, self.trouble) = (true, None);
        let session = Account::session(cx);
        let ask = async move {
            session.look_at_web_address().await?;
            session.web_address().await
        };
        cx.ask(ask, |this, answer, cx| {
            this.is_busy = false;
            match answer {
                Ok(setup) => this.setup = Loaded::Ready(setup),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Only this computer can do that, and it asks for an administrator. Then the hub looks again.
    fn let_in(&mut self, cx: &mut Context<Self>) {
        let Some(here) = &device().hub_here else { return };
        (self.is_busy, self.trouble) = (true, None);
        let change = cx.background_spawn(async move { (here.let_in)() });
        cx.spawn(async move |this, cx| {
            let works = change.await;
            this.update(cx, |this, cx| {
                this.is_busy = false;
                match works {
                    true => this.look(cx),
                    false => this.trouble = Some("Couldn't change Windows Firewall. Try again.".into()),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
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
        let way = self.way();
        let options = Way::ALL.into_iter().filter(|way| *way != Way::Tailscale || setup.has_tailscale).map(|one| {
            let (title, text) = one.words();
            FormOption::new(title, title).text(text).chosen(one == way).on_click(cx.listener(move |this, _, _, cx| {
                (this.way, this.trouble) = (Some(one), None);
                cx.notify();
            }))
        });
        let content = match way {
            Way::Direct => vec![
                Field::new(&self.host, "Domain (optional)").into_any_element(),
                small(match &setup.public {
                    Some(public) => format!(
                        "Without a domain, your address is https://{public}. Links you've sent stop working when your \
                         internet provider gives you another IP address."
                    ),
                    None => "Without a domain, your address is your home's public IP address. Links you've sent stop \
                             working when your internet provider gives you another one."
                        .into(),
                }),
                small(
                    "Your hub gets a free certificate from Let's Encrypt, which adds the address to a public list."
                        .into(),
                ),
            ],
            Way::Tailscale => vec![
                Field::new(&self.name, "Name").into_any_element(),
                small(format!(
                    "Your address will look like {}.tail1234.ts.net. Anyone can look it up in a public list, so choose a name \
                     that doesn't say who you are or where you live.",
                    self.name.read(cx).value().trim()
                )),
                small("Tailscale passes on the encrypted connection and can't read what's in it.".into()),
            ],
            Way::Own => {
                let at_home = setup.listens_at_home.first().map(|there| {
                    Copyable::new("listens-at-home", "Target, if it runs on another device at home", there.clone())
                });
                let targets = Card::new()
                    .flush()
                    .child(Copyable::new(
                        "listens-at",
                        "Target, if it runs on your hub's computer",
                        setup.listens_at.clone(),
                    ))
                    .children(at_home);
                vec![
                    words("Set up the tunnel or proxy so that it sends visitors to your hub:".into()),
                    targets.into_any_element(),
                    Field::new(&self.address, "Address of the tunnel or proxy").into_any_element(),
                    small(
                        "Your hub makes the certificate for other devices at home, so turn off certificate verification for \
                         that target. A provider that decrypts the connection, such as Cloudflare, could change the page \
                         that people sign in on."
                            .into(),
                    ),
                ]
            }
        };
        std::iter::once(FormGroup::new().children(options).into_any_element()).chain(content).collect()
    }

    /// How far the hub is with the one that somebody chose.
    fn progress(&self, setup: &WebAddressSetup, cx: &Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let words = |words: String| div().text_body(&style).child(words).into_any_element();
        let small = |words: String| div().text_caption(&style).child(words).into_any_element();
        let page = |id, label, url: &String| {
            let url = url.clone();
            let open = Button::new(id, label).primary().on_click(move |_, _, cx| cx.open_url(&url));
            div().flex().child(open).into_any_element()
        };
        let address = setup.address.clone().map(|address| {
            Card::new().flush().child(Copyable::new("web-address", "Web address", address)).into_any_element()
        });
        let way = setup.from.as_ref().map_or(Way::Own, Way::of);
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
            AddressState::Forward { to, port, said } => {
                let rule = Card::new()
                    .flush()
                    .child(Copyable::new("forward-from", "External port (TCP)", "443"))
                    .child(Copyable::new("forward-to", "Internal IP address", to.clone()))
                    .child(Copyable::new("forward-port", "Internal port", port.to_string()));
                let said = said.as_ref().map(|said| small(format!("Details: {said}")));
                let words = words(
                    "Your router doesn't let visitors through yet. Open your router's settings, find “Port forwarding”, and \
                     add this rule. Then select “Check now”."
                        .into(),
                );
                [words, rule.into_any_element()].into_iter().chain(said).collect()
            }
            AddressState::Firewall => {
                let hub = Account::session(cx).hub().key();
                let is_here = device().hub_here.as_ref().is_some_and(|here| (here.starts)(hub).is_some());
                let notice = Notice::new(Tone::Caution, "Windows Firewall blocks visitors on the computer with your hub.");
                let next = if is_here {
                    let allow = Button::new("allow-in-firewall", "Allow in Windows Firewall")
                        .primary()
                        .busy(self.is_busy)
                        .on_click(cx.listener(|this, _, _, cx| this.let_in(cx)));
                    div().flex().child(allow).into_any_element()
                } else {
                    words(
                        "Open Private Home Hub on that computer. There, go to Settings > Your home > Web address, and select \
                         “Allow in Windows Firewall”."
                            .into(),
                    )
                };
                vec![notice.into_any_element(), next]
            }
            AddressState::Point { to } => {
                let host = match &setup.from {
                    Some(AddressFrom::Direct { host: Some(host) }) => host.clone(),
                    _ => String::new(),
                };
                let to = to.clone().unwrap_or_else(|| "Your home's public IP address".into());
                let record = Card::new()
                    .flush()
                    .child(Copyable::new("record-type", "Type", "A"))
                    .child(Copyable::new("record-name", "Name", host.clone()))
                    .child(Copyable::new("record-value", "Value", to));
                vec![
                    words(format!(
                        "{host} doesn't point to your home yet. Add this DNS record where you registered the domain. It can \
                         take an hour until it works."
                    )),
                    record.into_any_element(),
                ]
            }
            AddressState::NoPublicAddress => vec![
                Notice::new(Tone::Caution, "Your hub couldn't find your home's public IP address.").into_any_element(),
                words("Turn on Remote access and try again, or select “Change” and enter the address or a domain.".into()),
            ],
            AddressState::SharedAddress => vec![
                Notice::new(Tone::Caution, "Your router doesn't have a public IP address.").into_any_element(),
                words(
                    "Your internet provider probably shares one between several homes, so visitors can't connect directly to \
                     your hub. Select “Change” and use Tailscale or a tunnel, or ask your provider for a public IP address. \
                     If you have two routers, set the one from your provider to bridge mode."
                        .into(),
                ),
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
                    Some(AddressFrom::Direct { .. }) if *leads_elsewhere => {
                        "Check that your router forwards port 443 to the computer with your hub.".into()
                    }
                    _ => "Check that the computer with your hub is connected to the internet.".into(),
                };
                let notice = Notice::new(Tone::Caution, trouble).into_any_element();
                address.into_iter().chain([notice, words(check)]).collect()
            }
            AddressState::Broken { error } => {
                let what = match way {
                    Way::Tailscale => "Tailscale isn't working.",
                    _ => "Your hub couldn't set up the address.",
                };
                vec![Notice::new(Tone::Caution, what).into_any_element(), small(format!("Details: {error}"))]
            }
            AddressState::Checking => address
                .into_iter()
                .chain([words("Checking the address. It can take up to 10 minutes until a new address works.".into())])
                .collect(),
            _ if way == Way::Direct => {
                vec![words("Setting up port forwarding on your router and getting a certificate. This takes about a minute.".into())]
            }
            _ => vec![words("Connecting to Tailscale…".into())],
        }
    }
}

impl Render for SettingUp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let setup = self.setup.ready().cloned();
        // Some hubs only answer browsers on their own computer.
        let without = setup.as_ref().is_none_or(|setup| !setup.listens_at_home.is_empty());
        let about = format!(
            "With a web address, you can send anyone a link to an album, a file or a meeting, and people in your home can \
             sign in with a browser from anywhere.{}",
            if without { " On your home network, browsers work without one." } else { "" }
        );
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
            let waits = matches!(
                setup.as_ref().map(|setup| &setup.state),
                Some(
                    AddressState::Forward { .. }
                        | AddressState::Firewall
                        | AddressState::Point { .. }
                        | AddressState::NoPublicAddress
                        | AddressState::SharedAddress
                        | AddressState::Fails { .. }
                )
            );
            // Tailscale says by itself when it works again.
            let is_direct = setup.as_ref().is_some_and(|setup| matches!(setup.from, Some(AddressFrom::Direct { .. })));
            let is_broken = matches!(setup.as_ref().map(|setup| &setup.state), Some(AddressState::Broken { .. }));
            let waits = waits || is_direct && is_broken;
            let look = Button::new("look-again", "Check now")
                .primary()
                .busy(self.is_busy)
                .on_click(cx.listener(|this, _, _, cx| this.look(cx)));
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .when(setup.is_some(), |this| this.child(remove).child(change))
                .child(div().flex_1())
                .child(close("Close"))
                .when(waits, |this| this.child(look))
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
