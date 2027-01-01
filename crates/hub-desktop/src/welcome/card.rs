//! Setting up a hub that starts from a memory card or a USB stick, in a computer that nobody can sign in to, such as a Home
//! Assistant Green. The app recognizes the new hub by a secret that it puts onto it, see `hub_client::protocol::prepared`.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Task, Window, div, px};
use hub_app::{folder, follow, online};
use hub_client::{Hub, here::Prepared, protocol::HubLink};
use hub_setup::{CardFor, CardIs, Error, prepare_card, start_from_stick};
use hub_ui::{
    ActiveStyle, Button, FormGroup, FormOption, Icon, Link, Notice, Segmented, StyledText, Tone, high, motion::Appears,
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
            let mut had_trouble = false;
            loop {
                let secret = secret.as_ref().map(Clone::clone).map_err(ToString::to_string);
                let Ok(purpose) = this.read_with(cx, |this, _| this.card_for) else { return };
                let look = cx.background_executor().spawn(async move {
                    let found =
                        secret.and_then(|secret| prepare_card(&secret, purpose).map_err(|error| error.to_string()));
                    (found, hub_setup::disks())
                });
                let (found, disks) = look.await;
                let shown = this.update_in(cx, |this, _, cx| {
                    if this.write.found(disks) {
                        cx.notify();
                    }
                    // Somebody has changed their mind in the meantime, so the card has to be written again.
                    if this.card_for != purpose {
                        return;
                    }
                    let Step::Card(before) = &mut this.step else { return };
                    let (now, trouble) = match found {
                        // It is ready, so somebody has taken it out to put it into the other computer.
                        Ok(None) if *before == Some(CardIs::Ready) => return,
                        Ok(now) => (now, None),
                        Err(error) => (None, Some(error)),
                    };
                    // What else went wrong, such as writing it, stays where people can read it.
                    let has_changed = *before != now || had_trouble != trouble.is_some();
                    had_trouble = trouble.is_some();
                    *before = now;
                    if now == Some(CardIs::Ready) {
                        this.write.is_ready();
                    }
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

    fn use_card_for(&mut self, purpose: CardFor, window: &mut Window, cx: &mut Context<Self>) {
        if self.card_for != purpose {
            self.card_for = purpose;
            // The card says something else until it has been written again.
            self.step = Step::Card(None);
            self.looks_for_card = Some(self.look_for_card(window, cx));
            cx.notify();
        }
    }

    /// Asks Home Assistant to start from the stick, as soon as it lets this app in.
    fn start_green(&self, secret: String, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let secret = secret.clone();
                let start = async move { start_from_stick(&secret).await };
                let Ok(start) = this.update(cx, |_, cx| online(cx, start)) else { return };
                let (started, trouble) = match start.await {
                    Ok(()) => (true, None),
                    // It hasn't been restarted with the stick yet, or is just doing that.
                    Err(Error::Unreachable | Error::WrongPassword | Error::Ssh(_)) => (false, None),
                    Err(error) => (false, Some(error.to_string())),
                };
                let shown = this.update(cx, |this, cx| {
                    this.has_started = started;
                    if started {
                        this.trouble = None;
                    }
                    if let Some(reason) = trouble
                        && this.trouble.is_none()
                    {
                        tracing::warn!(reason, "the Green doesn't start from the stick");
                        this.stumble("Couldn't start the Green from the stick.", Some(reason), cx);
                    }
                    cx.notify();
                });
                if started || shown.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(5)).await;
            }
        })
    }

    /// Goes on with the new hub as soon as it is on the network.
    pub(super) fn look_for_prepared(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        (self.has_looked, self.has_started) = (false, false);
        let starts = (self.card_for == CardFor::InstallingFromStick)
            .then(|| secret().map(|secret| self.start_green(secret, cx)))
            .flatten();
        let mut around = follow(cx, hub_client::nearby());
        cx.spawn_in(window, async move |this, cx| {
            let Some(secret) = secret() else { return };
            let _starts = starts;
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
        let (replaces, is_stick) = (self.card_for != CardFor::Hub, self.card_for == CardFor::InstallingFromStick);
        let ways = [
            (
                CardFor::Hub,
                "Keep Home Assistant",
                "The hub runs from a microSD card. When you remove the card, Home Assistant starts again.",
            ),
            (
                CardFor::Installing,
                "Replace Home Assistant",
                "The hub is installed on the Green, where it is faster than on a card. Home Assistant and everything else \
                 on the Green is deleted.",
            ),
        ];
        let ways = ways.map(|(purpose, title, text)| {
            FormOption::new(title, title)
                .text(text)
                .chosen(replaces == (purpose != CardFor::Hub))
                .on_click(cx.listener(move |this, _, window, cx| this.use_card_for(purpose, window, cx)))
        });
        let replacing = replaces.then(|| {
            let pick = cx.listener(|this, at: &usize, window, cx| {
                let purpose = [CardFor::Installing, CardFor::InstallingFromStick][*at];
                this.use_card_for(purpose, window, cx);
            });
            let backup = Notice::new(Tone::Caution, "Download a Home Assistant backup first").text(
                "Your hub can import your devices and automations from it. In Home Assistant, go to Settings > System > \
                 Backups, and download the backup and its encryption key to this computer.",
            );
            let medium =
                Segmented::new("medium", &["microSD card", "USB stick"], is_stick.into(), move |at, window, cx| {
                    pick(&at, window, cx);
                });
            let question = div().text_body(&cx.style()).child("What do you want to install it from?");
            column().child(backup).child(question).child(div().flex().child(medium))
        });
        let steps = match (replaces, is_stick) {
            (_, true) => [
                "Download the file for the stick.",
                "Insert the stick into this computer. It needs at least 8 GB.",
                "Write the file to the stick with Raspberry Pi Imager (free). Choose “Use custom” as the operating \
                 system. Everything on the stick is deleted.",
                "If Raspberry Pi Imager ejects the stick, insert it again, so that the app can prepare it for your hub.",
            ],
            (replaces, false) => [
                "Download the file for the card.",
                match replaces {
                    true => "Insert the card into this computer. It needs at least 8 GB.",
                    false => "Insert the card into this computer. It needs at least 16 GB.",
                },
                "Write the file to the card with Raspberry Pi Imager (free). Choose “Use custom” as the operating \
                 system. Everything on the card is deleted.",
                "If Raspberry Pi Imager ejects the card, insert it again, so that the app can prepare it for your hub.",
            ],
        };
        let is_ready = found == Some(CardIs::Ready);
        let say = |card, stick| if is_stick { stick } else { card };
        let state = match found {
            Some(CardIs::Used) => {
                Notice::new(Tone::Caution, say("This card was already used", "This stick was already used"))
                    .text(say(
                        "To set up another hub, write the file to the card again.",
                        "To set up another hub, write the file to the stick again.",
                    ))
                    .into_any_element()
            }
            Some(CardIs::Ready) => {
                state(Icon::Check, say("The card is ready", "The stick is ready"), cx).into_any_element()
            }
            None => waiting("card", say("Waiting for the card…", "Waiting for the stick…"), cx).into_any_element(),
        };
        let next = cx.listener(|this, _, window, cx| this.go_to(Step::Arrives, window, cx));
        let next = Button::new("next", "Continue").primary().large().wide().disabled(!is_ready).on_click(next);
        if let Some(disk) = self.write.goes_on() {
            let text = "This takes about 10 minutes. You can keep using this computer in the meantime.";
            return column().child(heading(format!("Writing to {disk}"), text, cx)).child(self.writing(cx));
        }
        let page = column()
            .child(heading(
                "Install on a Home Assistant Green",
                "Choose what happens to Home Assistant on the Green.",
                cx,
            ))
            .child(self.notice(cx))
            .child(FormGroup::new().children(ways))
            .child(smooth("replacing").in_gap(GAP).children(replacing));
        if self.write.is_shown(is_ready) {
            let used = (found == Some(CardIs::Used)).then_some(state);
            return page.children(used).child(self.writing(cx));
        }
        if self.write.is_ours() {
            return page.child(state).child(next).child(div().flex().children(self.write_again_link(cx)));
        }
        let file =
            hub_release::card().map(|card| Link::new("file", "Download file", move |_, _, cx| cx.open_url(&card)));
        let links = div()
            .flex()
            .flex_wrap()
            .gap(px(16.))
            .children(file)
            .child(Link::new("imager", "Download Raspberry Pi Imager", |_, _, cx| cx.open_url(IMAGER)))
            .children(self.write_here_link(cx));
        page.child(numbered(steps, cx)).child(links).child(state).child(next)
    }

    pub(super) fn arrives(&self, cx: &mut Context<Self>) -> Div {
        let text = match self.card_for {
            CardFor::Hub => {
                "Your hub appears here automatically. The first start takes about five minutes, because the hub \
                 downloads its database."
            }
            CardFor::Installing => {
                "Your hub appears here automatically after about 10 minutes. First it replaces Home Assistant on the \
                 Green, then it downloads its database. When it appears, you can remove the card."
            }
            CardFor::InstallingFromStick => {
                "The app starts the Green from the stick, and your hub appears here automatically after about 15 \
                 minutes. First it replaces Home Assistant on the Green, then it downloads its database. When it \
                 appears, you can remove the stick."
            }
        };
        let is_stick = self.card_for == CardFor::InstallingFromStick;
        let steps = if is_stick {
            [
                "Connect the Green to your router with a cable. Home Assistant has to be running.",
                "Insert the stick into the Green.",
                "In Home Assistant, go to Settings > System, click the power button in the corner, and choose More \
                 options > Reboot system.",
            ]
        } else {
            [
                "Shut down Home Assistant, and disconnect the Green from power.",
                "Push the card into the Green until it clicks.",
                "Connect the Green to your router with a cable, then to power.",
            ]
        };
        let words = match (is_stick, self.has_started) {
            (true, false) if self.has_looked => {
                "Home Assistant hasn't read the stick yet. Check that you have chosen “Reboot system” with the stick in \
                 the Green, because “Restart Home Assistant” isn't enough. If you have, open Terminal in Home Assistant \
                 and enter “ha os import”. The Green and this computer have to be on the same network."
            }
            (true, false) => "Waiting for Home Assistant to restart…",
            _ if self.has_looked => {
                "No hub found yet. Check that the Green and this computer are on the same network, and that the Green has \
                 internet access."
            }
            (true, true) => "The Green starts from the stick. Searching your network…",
            (false, _) => "Searching your network…",
        };
        column()
            .child(heading("Start the Green", text, cx))
            .child(self.notice(cx))
            .children((!self.has_started).then(|| numbered(steps, cx)))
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
