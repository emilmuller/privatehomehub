use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Window, div, px};
use hub_app::{Account, Loaded, Section, failure, online, words::ago};
use hub_client::protocol::Device;
use hub_ui::{ActiveStyle, Button, Card, Icon, Kind, Notice, PAGE_WIDTH, Tone, page, row};
use uuid::Uuid;

pub const DEVICES: Section = Section {
    id: "devices",
    name: "Your devices",
    icon: Icon::Devices,
    owner_only: false,
    open: |_, cx| cx.new(|cx| Devices::new(cx)).into(),
};

/// Every place where the user is signed in, and a way to end it.
pub struct Devices {
    devices: Loaded<Vec<Device>>,
    leaving: Option<Uuid>,
    trouble: Option<SharedString>,
}

impl Devices {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::load(cx);
        Self { devices: Loaded::Loading, leaving: None, trouble: None }
    }

    fn load(cx: &mut Context<Self>) {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.devices, async move { session.devices().await });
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
                match answer {
                    Ok(()) => Self::load(cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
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
        page("devices", "Your devices", "Where you are signed in. Sign out anything you don't use or recognise.", cx)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .max_w(PAGE_WIDTH)
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
                    .child(list),
            )
    }
}
