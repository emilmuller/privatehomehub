//! Setting up a hub that starts from a memory card, in a computer that nobody can sign in to, such as a Home Assistant
//! Green. The app recognizes the new hub by a secret that it puts onto the card, see `hub_client::protocol::prepared`.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Task, Window, div, px};
use hub_app::{folder, follow};
use hub_client::{Hub, here::Prepared, protocol::HubLink};
use hub_setup::{CardIs, prepare_card};
use hub_ui::{
    ActiveStyle, Button, FormGroup, FormOption, Icon, Link, Notice, StyledText, Tone, high, motion::Appears,
    progress_ring, smooth,
};

use super::{
    Step, Welcome,
    make::{IMAGER, meet_new, numbered},
    view::{GAP, column, heading},
};

/// A card that the app waits for. `None` while there is none in this computer.
pub type Found = Option<CardIs>;

/// The first start takes about five minutes, ten if the card installs the hub in the Green, and longer with a slow
/// connection.
const PATIENCE: Duration = Duration::from_secs(15 * 60);

fn prepared() -> Option<Prepared> {
    Some(Prepared::of(&folder()?))
}

/// The secret of the hub that this app has prepared, if it waits for one.
pub fn secret() -> Option<String> {
    prepared()?.secret()
}

impl Welcome {
    /// Prepares the card as soon as it is in this computer.
    pub(super) fn look_for_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            let secret = prepared().ok_or(std::io::ErrorKind::NotFound.into()).and_then(|prepared| prepared.make());
            loop {
                let secret = secret.as_ref().map(Clone::clone).map_err(ToString::to_string);
                let Ok(replaces) = this.read_with(cx, |this, _| this.replaces) else { return };
                let look = cx.background_executor().spawn(async move {
                    secret.and_then(|secret| prepare_card(&secret, replaces).map_err(|error| error.to_string()))
                });
                let found = look.await;
                let shown = this.update_in(cx, |this, _, cx| {
                    // Somebody has changed their mind in the meantime, so the card has to be written again.
                    if this.replaces != replaces {
                        return;
                    }
                    let Step::Card(before) = &mut this.step else { return };
                    let (now, trouble) = match found {
                        // It is ready, so somebody has taken it out to put it into the other computer.
                        Ok(None) if *before == Some(CardIs::Ready) => return,
                        Ok(now) => (now, None),
                        Err(error) => (None, Some(error)),
                    };
                    let has_changed = *before != now || this.trouble.is_some() != trouble.is_some();
                    *before = now;
                    if !has_changed {
                        return;
                    }
                    this.trouble = None;
                    if let Some(error) = trouble {
                        tracing::warn!(%error, "the card could not be prepared");
                        this.stumble("Couldn't write to the card. Insert it again.", Some(error), cx);
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        })
    }

    fn replace(&mut self, replaces: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.replaces != replaces {
            self.replaces = replaces;
            // The card says something else until it has been written again.
            self.step = Step::Card(None);
            self.looks_for_card = Some(self.look_for_card(window, cx));
            cx.notify();
        }
    }

    /// Goes on with the new hub as soon as it is on the network.
    pub(super) fn look_for_prepared(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        self.has_looked = false;
        let mut around = follow(cx, hub_client::nearby());
        cx.spawn_in(window, async move |this, cx| {
            let Some(secret) = secret() else { return };
            let found = async {
                while let Some(hub) = around.recv().await {
                    if let Some(link) = hub.prepared_link(&secret) {
                        return Some(link);
                    }
                }
                None
            };
            let patience = async {
                cx.background_executor().timer(PATIENCE).await;
                let _ = this.update(&mut cx.clone(), |this, cx| {
                    this.has_looked = true;
                    cx.notify();
                });
            };
            let mut found = std::pin::pin!(found);
            let found = match futures::future::select(&mut found, std::pin::pin!(patience)).await {
                futures::future::Either::Left((found, _)) => found,
                futures::future::Either::Right(_) => found.await,
            };
            let Some(link) = found else { return };
            // Going on replaces this very task, so that must not happen from inside it.
            let _ = this.update_in(cx, |_, window, cx| {
                cx.defer_in(window, |this, window, cx| {
                    if matches!(this.step, Step::Arrives) {
                        this.meet_prepared(link, window, cx);
                    }
                });
            });
        })
    }

    /// The link of this hub if this app has prepared it.
    pub(super) fn link_of_prepared(&self, hub: &Hub) -> Option<HubLink> {
        hub.prepared_link(self.prepared.as_deref()?)
    }

    pub(super) fn meet_prepared(&mut self, link: HubLink, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        self.meet(meet_new(link), window, cx);
        cx.notify();
    }

    /// The hub of this link has an owner now.
    pub(super) fn forget_prepared(&mut self, link: &HubLink) {
        if self.prepared.as_ref() == Some(&link.secret)
            && let Some(prepared) = prepared()
        {
            prepared.forget();
            self.prepared = None;
        }
    }

    pub(super) fn card(&self, found: Found, cx: &mut Context<Self>) -> Div {
        let text = "You need a microSD card. Choose what happens to Home Assistant on the Green.";
        let ways = [
            (
                false,
                "Keep Home Assistant",
                "The hub runs from the card. When you remove the card, Home Assistant starts again.",
            ),
            (
                true,
                "Replace Home Assistant",
                "The card installs the hub on the Green, where it is faster and lasts longer. Home Assistant and \
                 everything else on the Green is deleted.",
            ),
        ];
        let ways = ways.map(|(replaces, title, text)| {
            FormOption::new(title, title)
                .text(text)
                .chosen(self.replaces == replaces)
                .on_click(cx.listener(move |this, _, window, cx| this.replace(replaces, window, cx)))
        });
        let backup = self.replaces.then(|| {
            Notice::new(Tone::Caution, "Download a Home Assistant backup first").text(
                "Your hub can import your devices and automations from it. In Home Assistant, go to Settings > System > \
                 Backups, and download the backup and its encryption key to this computer.",
            )
        });
        let steps = [
            "Download the file for the card.",
            match self.replaces {
                true => "Insert the card into this computer. It needs at least 8 GB.",
                false => "Insert the card into this computer. It needs at least 16 GB.",
            },
            "Write the file to the card with Raspberry Pi Imager (free). Choose “Use custom” as the operating system. \
             Everything on the card is deleted.",
            "If Raspberry Pi Imager ejects the card, insert it again, so that the app can prepare it for your hub.",
        ];
        let is_ready = found == Some(CardIs::Ready);
        let state = match found {
            Some(CardIs::Used) => Notice::new(Tone::Caution, "This card was already used")
                .text("To set up another hub, write the file to the card again.")
                .into_any_element(),
            Some(CardIs::Ready) => state(Icon::Check, "The card is ready", cx).into_any_element(),
            None => waiting("card", "Waiting for the card…", cx).into_any_element(),
        };
        let next = cx.listener(|this, _, window, cx| this.go_to(Step::Arrives, window, cx));
        let links = div().flex().flex_wrap().gap(px(16.)).children(
            hub_release::card().map(|card| Link::new("file", "Download file", move |_, _, cx| cx.open_url(&card))),
        );
        column()
            .child(heading("Install on a Home Assistant Green", text, cx))
            .child(self.notice(cx))
            .child(FormGroup::new().children(ways))
            .child(smooth("backup").in_gap(GAP).children(backup))
            .child(numbered(steps, cx))
            .child(links.child(Link::new("imager", "Download Raspberry Pi Imager", |_, _, cx| cx.open_url(IMAGER))))
            .child(state)
            .child(Button::new("next", "Continue").primary().large().wide().disabled(!is_ready).on_click(next))
    }

    pub(super) fn arrives(&self, cx: &mut Context<Self>) -> Div {
        let text = if self.replaces {
            "Your hub appears here automatically after about 10 minutes. First it replaces Home Assistant on the Green, then \
             it downloads its database. When it appears, you can remove the card."
        } else {
            "Your hub appears here automatically. The first start takes about five minutes, because the hub downloads \
             its database."
        };
        let steps = [
            "Shut down Home Assistant, and disconnect the Green from power.",
            "Push the card into the Green until it clicks.",
            "Connect the Green to your router with a cable, then to power.",
        ];
        let words = if self.has_looked {
            "No hub found yet. Check that the Green and this computer are on the same network, and that the Green has \
             internet access."
        } else {
            "Searching your network…"
        };
        column()
            .child(heading("Start the Green", text, cx))
            .child(self.notice(cx))
            .child(numbered(steps, cx))
            .child(waiting("hub", words, cx))
    }
}

fn waiting(id: &'static str, words: &'static str, cx: &Context<Welcome>) -> Div {
    line(words, cx, progress_ring(id, px(18.), cx).into_any_element())
}

fn state(icon: Icon, words: &'static str, cx: &Context<Welcome>) -> impl IntoElement + use<> {
    let icon = icon.size(px(18.)).text_color(cx.style().colors.accent_text).into_any_element();
    line(words, cx, icon).appears("ready")
}

fn line(words: &'static str, cx: &Context<Welcome>, front: gpui_kit::AnyElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(high(24.))
        .text_body(&cx.style())
        .child(front)
        .child(div().flex_1().min_w_0().child(words))
}
