use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, SharedString, Window, div, px};
use hub_app::{Account, Loaded, Section, failure, online, words::ago};
use hub_client::protocol::Device;
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, Notice, Tone, page, row, smooth};
use uuid::Uuid;

use crate::hub_details::hub_details;

pub const DEVICES: Section =
    Section::new("devices", "Your devices", Icon::Devices, |_, cx| cx.new(Devices::new).into()).setting();

/// Every place where the user is signed in, and a way to end it.
pub struct Devices {
    devices: Loaded<Vec<Device>>,
    leaving: Option<Uuid>,
    trouble: Option<SharedString>,
    shows_details: bool,
}

impl Devices {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["devices"],
            |this: &mut Self| &mut this.devices,
            |session| async move { session.devices().await },
        );
        Self { devices: Loaded::Loading, leaving: None, trouble: None, shows_details: false }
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
        let id = device.id;
        let button = (!device.current).then(|| {
            Button::new(SharedString::from(id.to_string()), "Sign out")
                .kind(Kind::Danger)
                .busy(self.leaving == Some(id))
                .on_click(cx.listener(move |this, _, _, cx| this.sign_out(id, cx)))
                .into_any_element()
        });
        device_row(device, button.into_iter().collect(), first, cx)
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
                "Your data is stored on your hub. The connection is encrypted.",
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

/// A device that somebody is signed in on, with what can be done about it.
pub fn device_row(device: &Device, actions: Vec<AnyElement>, first: bool, cx: &App) -> Div {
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
        format!("{system}, last active {}", ago(device.last_seen_at))
    };
    let front = icon.size(px(24.)).text_color(cx.style().colors.text_secondary);
    row(front, device.name.clone(), seen, actions, first, cx)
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
            "Devices you're signed in on. Sign out any you don't recognize or no longer use.",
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
                .child(self.hub(cx)),
            cx,
        )
    }
}
