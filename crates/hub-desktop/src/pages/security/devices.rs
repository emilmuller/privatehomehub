use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, online, rename_device_button, words::ago};
use hub_client::protocol::{AWAY, Device, RemoteAccess};
use hub_ui::{ActiveStyle, Button, Card, Details, Icon, Kind, Notice, Sure, Tone, in_order, row, section_with, smooth};
use uuid::Uuid;

use super::browser::sign_in_on_browser;
use crate::hub_details::hub_details;

/// Every place where the user is signed in, and a way to end it.
pub(super) struct Devices {
    devices: Loaded<Vec<Device>>,
    /// Whether people sign in on browsers here, too.
    access: Loaded<RemoteAccess>,
    leaving: Option<Uuid>,
    trouble: Option<SharedString>,
}

impl Devices {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["devices"],
            |this: &mut Self| &mut this.devices,
            |session| async move { session.devices().await },
        );
        Loaded::follow(
            cx,
            &[AWAY],
            |this: &mut Self| &mut this.access,
            |session| async move { session.from_anywhere().await },
        );
        Self { devices: Loaded::Loading, access: Loaded::Loading, leaving: None, trouble: None }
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

    fn device(&self, device: &Device, first: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (id, name) = (device.id, device.name.clone());
        let rename = rename_device_button(id, name.clone()).into_any_element();
        let sign_out = (!device.current).then(|| {
            Button::new(SharedString::from(id.to_string()), "Sign out")
                .kind(Kind::Danger)
                .busy(self.leaving == Some(id))
                .on_click(cx.listener(move |_, _, window, cx| {
                    let then = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| this.sign_out(id, cx);
                    ask_to_sign_out(&name, Sure::then(then, window, cx), window, cx);
                }))
                .into_any_element()
        });
        device_row(device, std::iter::once(rename).chain(sign_out).collect(), first, cx)
    }

    /// What all these devices are connected to.
    fn hub(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let Account { session, me } = cx.global::<Account>().clone();
        Card::new()
            .flush()
            .child(row(
                Icon::Shield.size(px(24.)).text_color(style.colors.text_secondary),
                format!("Connected to {}", me.hub.name),
                "Your data is stored on your hub. The connection is encrypted.",
                vec![],
                true,
                cx,
            ))
            .child(Details::new("details", hub_details(session.hub())))
    }
}

/// Asks before a device is signed out, because somebody has to go there to sign in again.
pub fn ask_to_sign_out(name: &str, then: impl Fn(&mut App) + 'static, window: &mut Window, cx: &mut App) {
    let words = "To use the hub there again, someone has to sign in on that device.";
    Sure::lose(format!("Sign out “{name}”?"), words, "Sign out", then, window, cx);
}

/// A device that somebody is signed in on, with what can be done about it.
pub fn device_row(device: &Device, actions: Vec<AnyElement>, first: bool, cx: &App) -> Div {
    let icon = match device.platform.as_str() {
        "ios" | "android" => Icon::Phone,
        "browser" => Icon::Globe,
        _ => Icon::Laptop,
    };
    let system = match device.platform.as_str() {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        "ios" => "iPhone",
        "android" => "Android",
        "browser" => "Browser",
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
                let rows = devices.iter().enumerate();
                let rows: Vec<_> = rows.map(|(at, device)| (device.id, self.device(device, at == 0, cx))).collect();
                Card::new().flush().child(in_order("devices", px(0.), rows)).into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let words = "Sign out devices you don't recognize or no longer use.";
        let browser = self.access.ready().filter(|access| access.is_in_browsers()).map(|access| {
            let page: SharedString = access.page_to_type().to_owned().into();
            Button::new("browser", "Sign in on a browser")
                .icon(Icon::Globe)
                .on_click(move |_, window, cx| sign_in_on_browser(page.clone(), window, cx))
        });
        section_with("Your devices", words, browser, cx)
            .child(
                smooth("trouble")
                    .in_gap(px(10.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(list)
            // About the hub itself, not one more device.
            .child(div().pt(px(8.)).child(self.hub(cx)))
    }
}
