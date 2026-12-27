//! Which relay the hub and its devices find each other through: a public one, or one that belongs to this home.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, Pixels, SharedString, Window, div, px};
use hub_app::{Account, AskHub, Loaded, failure};
use hub_client::protocol::{NewRelay, RelayInUse};
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Copyable, Field, Icon, Notice, Segmented, StyledText, Tone, close_dialog,
    dialog_buttons, dialog_content_above, expect_height, open_dialog, row, row_icon, smooth,
};

const WHOSE: &[&str] = &["Public", "Your own"];

/// How much more than a line it takes to say what to check when a relay doesn't respond.
const TROUBLE: Pixels = px(56.);

/// What it is now, with the way to change it.
pub fn relay(relay: &RelayInUse, cx: &App) -> impl IntoElement + use<> {
    let words = match relay.host() {
        Some(host) if relay.silent_since.is_some() => {
            format!("Your relay at {host} isn't responding. Devices outside your home may not be able to connect.")
        }
        Some(host) => format!("Connections from outside your home are set up through your own relay at {host}."),
        None => "Connections from outside your home are set up through free public relays, which may be slow or stop \
                 working."
            .into(),
    };
    let now = relay.clone();
    // Whoever starts the hub with an option for it has decided already.
    let change = (!relay.is_fixed).then(|| {
        Button::new("change-relay", "Change").on_click(move |_, window, cx| choose(&now, window, cx)).into_any_element()
    });
    let style = cx.style();
    let color = if relay.silent_since.is_some() { style.colors.critical } else { style.colors.text_secondary };
    row(row_icon(Icon::Link, cx).text_color(color), "Relay", words, change.into_iter().collect(), false, cx)
}

struct Choosing {
    now: RelayInUse,
    own: bool,
    address: Entity<InputState>,
    new: Loaded<NewRelay>,
    is_busy: bool,
    trouble: Option<SharedString>,
}

fn choose(now: &RelayInUse, window: &mut Window, cx: &mut App) {
    let now = now.clone();
    let make = move |window: &mut Window, cx: &mut App| {
        let choosing = cx.new(|cx| Choosing::new(now, window, cx));
        let focus = choosing.read(cx).address.focus_handle(cx);
        Asked::focused(choosing, focus)
    };
    expect_height("Relay", px(720.), cx);
    open_dialog("Relay", px(560.), make, window, cx);
}

impl Choosing {
    fn new(now: RelayInUse, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host = now.host().unwrap_or_default();
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("203.0.113.5").default_value(host));
        cx.subscribe_in(&address, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            _ => cx.notify(),
        })
        .detach();
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.new, async move { session.new_relay().await });
        Self { own: now.address.is_some(), now, address, new: Loaded::Loading, is_busy: false, trouble: None }
    }

    /// What the hub is asked for. Nothing if that would change nothing.
    fn wish(&self, cx: &App) -> Option<Option<String>> {
        let typed = self.address.read(cx).value().trim().to_owned();
        match self.own {
            false => self.now.address.is_some().then_some(None),
            true => (!typed.is_empty() && self.now.host().as_deref() != Some(&typed)).then_some(Some(typed)),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wish) = self.wish(cx).filter(|_| !self.is_busy) else { return };
        (self.is_busy, self.trouble) = (true, None);
        let session = Account::session(cx);
        cx.ask_in(window, async move { session.choose_relay(wish).await }, |this, answer, window, cx| {
            this.is_busy = false;
            match answer {
                Ok(()) => close_dialog(window, cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn public(&self, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let words = "They're run by the makers of iroh, the open source software that connects your devices. They're free, \
                     but meant for testing: they can be slow, and nobody promises that they keep working.";
        div().text_body(&style).child(words)
    }

    /// How to get one, from renting a server to typing its address.
    fn own(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let step = |words: &'static str| div().text_body(&style).child(words);
        let firewall = if self.new.ready().is_some_and(|new| new.downloads) {
            "If the provider has a firewall, it must allow TCP ports 80 and 443 and UDP port 7842. The relay gets updates \
             automatically."
        } else {
            "If the provider has a firewall, it must allow TCP ports 80 and 443 and UDP port 7842."
        };
        let ways = self.new.ready().map(|NewRelay { command, downloads }| {
            let (way, copied, then) = if *downloads {
                (
                    "2. When you create it, paste this into the field for a startup script. Providers also call it “Cloud \
                     config” or “User data”.",
                    Copyable::new("relay-script", "Startup script", format!("#!/bin/sh\n{command}\n")),
                    "3. Wait about two minutes, then enter the IP address of the server.",
                )
            } else {
                (
                    "2. This version of the hub has no relay to download. Build homehub-relay from the source code, copy it \
                     to the server, and run this command there as root.",
                    Copyable::new("relay-command", "Command", command.clone()),
                    "3. Enter the IP address of the server.",
                )
            };
            [step(way).into_any_element(), Card::new().flush().child(copied).into_any_element(), step(then).into_any_element()]
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(step(
                "1. Rent a server with Linux and a public IPv4 address from any provider. The smallest one is enough.",
            ))
            .children(ways.into_iter().flatten())
            .child(Field::new(&self.address, "IP address"))
            .child(div().text_caption(&style).child(firewall))
    }
}

impl Render for Choosing {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let about = "Your hub and your devices find each other through a relay when they aren't on the same network. If \
                     there's no direct way between them, it also passes on the data. The data is end-to-end encrypted. A \
                     relay only sees which devices are connected, and how much they send.";
        let this = cx.weak_entity();
        let whose = Segmented::new("whose-relay", WHOSE, usize::from(self.own), move |index, _, cx| {
            let _ = this.update(cx, |this, cx| {
                (this.own, this.trouble) = (index == 1, None);
                cx.notify();
            });
        });
        let content = if self.own { self.own(cx).into_any_element() } else { self.public(cx).into_any_element() };
        let wish = self.wish(cx);
        let changes = wish.is_some().then(|| {
            let words =
                "Devices that are offline now have to connect once at home before they can connect from elsewhere.";
            div().text_caption(&style).child(words)
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, words));
        let words = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(about))
            .child(div().flex().child(whose))
            .child(content)
            .children(changes);
        let close = |words| Button::new("close", words).on_click(|_, window, cx| close_dialog(window, cx));
        // Whoever has public relays only came to read.
        let buttons = if !self.own && self.now.address.is_none() {
            div().flex().justify_end().child(close("Close")).into_any_element()
        } else {
            let save = Button::new("save-relay", if self.own { "Connect" } else { "Use public relays" })
                .primary()
                .busy(self.is_busy)
                .disabled(wish.is_none())
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
            dialog_buttons(save, close("Cancel"), None, cx).into_any_element()
        };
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
