use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Window, div, px};
use hub_app::{Account, Loaded, Section, failure, online, words::ago};
use hub_client::protocol::Device;
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, Notice, StyledText, Tone, page, row, smooth, switch};
use uuid::Uuid;

use crate::{drives, hub_details::hub_details, remember};

pub const DEVICES: Section =
    Section::new("devices", "Your devices", Icon::Devices, |_, cx| cx.new(Devices::new).into()).setting();

/// Every place where the user is signed in, and a way to end it.
pub struct Devices {
    devices: Loaded<Vec<Device>>,
    leaving: Option<Uuid>,
    trouble: Option<SharedString>,
    shows_details: bool,
    /// Whether the user gets in without their password on this computer.
    stays: bool,
}

impl Devices {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["devices"],
            |this: &mut Self| &mut this.devices,
            |session| async move { session.devices().await },
        );
        let stays = remember::stays(&Account::session(cx)).unwrap_or(false);
        Self { devices: Loaded::Loading, leaving: None, trouble: None, shows_details: false, stays }
    }

    fn sign_out(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.leaving = Some(id);
        self.trouble = None;
        let session = Account::session(cx);
        let call = online(cx, async move { session.sign_out_device(id).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.leaving = None;
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn device(&self, device: &Device, first: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let icon = match device.platform.as_str() {
            "ios" | "android" => Icon::Phone,
            _ => Icon::Laptop,
        };
        let system = match device.platform.as_str() {
            "windows" => "Windows",
            "macos" => "macOS",
            "linux" => "Linux",
            "ios" => "iPhone",
            "android" => "Android",
            other => other,
        };
        let seen = if device.current {
            format!("{system}, this device")
        } else {
            format!("{system}, last used {}", ago(device.last_seen_at))
        };
        let id = device.id;
        let actions = if device.current {
            Vec::new()
        } else {
            let button = Button::new(SharedString::from(id.to_string()), "Sign out")
                .kind(Kind::Danger)
                .busy(self.leaving == Some(id))
                .on_click(cx.listener(move |this, _, _, cx| this.sign_out(id, cx)));
            vec![button.into_any_element()]
        };
        let front = icon.size(px(24.)).text_color(style.colors.text_secondary);
        row(front, device.name.clone(), seen, actions, first, cx)
    }

    /// How the user comes in on this very computer.
    fn way_in(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let toggle = cx.listener(|this, stays: &bool, _, cx| {
            this.stays = *stays;
            let session = Account::session(cx);
            remember::set_stays(&session, *stays, cx).detach();
            drives::settle(&session, cx);
            cx.notify();
        });
        let words = if self.stays {
            "Anybody who uses this computer can open what is yours."
        } else {
            "The app asks for your password when it starts, and when you come back after somebody else."
        };
        Card::new().child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(switch(
                    "stays",
                    "Let me in without my password on this computer",
                    self.stays,
                    cx,
                    move |stays, window, cx| toggle(&stays, window, cx),
                ))
                .child(div().pl(px(54.)).text_body(&style).text_color(style.colors.text_secondary).child(words)),
        )
    }

    /// What all these devices are connected to.
    fn hub(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let Account { session, me } = cx.global::<Account>().clone();
        let details = Button::new("details", if self.shows_details { "Hide details" } else { "Details" }).on_click(
            cx.listener(|this, _, _, cx| {
                this.shows_details = !this.shows_details;
                cx.notify();
            }),
        );
        Card::new()
            .flush()
            .child(row(
                Icon::Shield.size(px(24.)).text_color(style.colors.text_secondary),
                format!("Connected to {}", me.hub.name),
                "Your data stays on your own hub, and everything between it and this device is encrypted.",
                vec![details.into_any_element()],
                true,
                cx,
            ))
            .when(self.shows_details, |this| {
                let details = hub_details(session.hub(), cx);
                this.child(div().p(px(20.)).border_t_1().border_color(style.colors.divider).child(details))
            })
    }
}

impl Render for Devices {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = match &self.devices {
            Loaded::Ready(devices) => {
                let mut card = Card::new().flush();
                for (i, device) in devices.iter().enumerate() {
                    card = card.child(self.device(device, i == 0, cx));
                }
                card.into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        page(
            "devices",
            "Your devices",
            "Where you are signed in. Sign out anything you don't use or recognise.",
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    smooth("trouble")
                        .in_gap(px(16.))
                        .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
                )
                .child(list)
                .child(self.way_in(cx))
                .child(self.hub(cx)),
            cx,
        )
    }
}
