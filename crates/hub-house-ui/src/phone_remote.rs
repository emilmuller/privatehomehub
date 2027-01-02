//! The code that makes a phone the remote control of a TV or a speaker, in its browser and without an account.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Div, SharedString, Window, div, px};
use hub_app::{Account, AskHub, Loaded, failure, on_change, say_here, words::at};
use hub_client::protocol::house::{Device, DeviceKind, PHONE_REMOTES, PhoneRemote};
use hub_ui::{
    ActiveStyle, Button, Icon, Kind, Notice, StyledText, Tone, close_dialog, dialog_buttons, dialog_content, open_dialog,
    progress_ring,
};
use hub_views::house::remote::has_remote;
use uuid::Uuid;

use crate::add::{CODE, drawn, may_add};

const WIDTH: f32 = 400.;
const COPIED: Duration = Duration::from_secs(2);

/// What opens the dialog, on the page of a TV or a speaker. A browser can't do it, because whoever uses one may not be at
/// home, and it has the remote control itself.
pub fn button(device: &Device, cx: &App) -> Option<Button> {
    let plays = device.reachable && device.kind == DeviceKind::Media && device.details.made_by.is_none();
    let can = has_remote(device) || device.can("play") || device.can("pause") || device.can("level");
    if !plays || !can || !may_add(cx) || cfg!(target_family = "wasm") {
        return None;
    }
    let (id, is_tv) = (device.id, device.what.as_deref() == Some("tv"));
    let button = Button::new("phone-remote", "Use phone as remote").icon(Icon::Named("qr-code")).kind(Kind::Subtle);
    Some(button.on_click(move |_, window, cx| {
        let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| PhoneRemoteOf::new(id, is_tv, cx));
        open_dialog("Use phone as remote", px(WIDTH), make, window, cx);
    }))
}

struct PhoneRemoteOf {
    device: Uuid,
    is_tv: bool,
    now: Loaded<Option<PhoneRemote>>,
    is_copied: bool,
}

impl PhoneRemoteOf {
    fn new(device: Uuid, is_tv: bool, cx: &mut Context<Self>) -> Self {
        // It says when a phone has opened it, and others can turn it off.
        on_change(cx, &[PHONE_REMOTES], move |this: &mut Self, cx| {
            if this.now.ready().is_some() {
                let session = Account::session(cx);
                Loaded::fetch(cx, |this| &mut this.now, async move { session.phone_remote(device).await });
            }
        });
        let mut this = Self { device, is_tv, now: Loaded::Loading, is_copied: false };
        this.turn_on(cx);
        this
    }

    fn turn_on(&mut self, cx: &mut Context<Self>) {
        self.now = Loaded::Loading;
        let (session, device) = (Account::session(cx), self.device);
        cx.ask(async move { session.turn_on_phone_remote(device).await }, |this, answer, cx| {
            this.now = match answer {
                Ok(remote) => Loaded::Ready(Some(remote)),
                Err(error) => Loaded::Failed(failure(&error, cx)),
            };
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn turn_off(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (session, device) = (Account::session(cx), self.device);
        cx.ask_in(window, async move { session.turn_off_phone_remote(device).await }, |this, answer, window, cx| {
            match answer {
                Ok(()) => {
                    say_here("Phone remote turned off".into(), cx);
                    close_dialog(window, cx);
                }
                Err(error) => this.now = Loaded::Failed(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    fn copy(&mut self, address: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(address));
        self.is_copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            let _ = this.update(cx, |this, cx| {
                this.is_copied = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn code(&self, remote: &PhoneRemote, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let words = |words: SharedString| div().text_body(&style).text_color(style.colors.text_secondary).child(words);
        let (icon, label) = if self.is_copied { (Icon::Check, "Copied") } else { (Icon::Link, "Copy link") };
        let address = remote.address.clone();
        let copy = Button::new("copy", label)
            .icon(icon)
            .kind(Kind::Subtle)
            .on_click(cx.listener(move |this, _, _, cx| this.copy(address.clone(), cx)));
        let used = match remote.used_at {
            Some(moment) => format!("Last opened {}", at(moment)),
            None => "Not opened yet".into(),
        };
        let code = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .children(drawn(&remote.address))
            .child(div().text_caption(&style).child(used))
            .child(copy);
        let what = if self.is_tv { "TV" } else { "speaker" };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(words(
                "Scan this QR code with the camera of a phone that is connected to your home network. The remote control \
                 opens in its browser, without signing in."
                    .into(),
            ))
            .child(code)
            .child(words(
                format!(
                    "To find it quickly, add the page to the home screen of the phone. Everyone who has the code can control \
                     this {what} at your home until you turn it off."
                )
                .into(),
            ))
    }
}

impl Render for PhoneRemoteOf {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = match &self.now {
            Loaded::Ready(now) => Ok(now.clone()),
            Loaded::Loading => Err(None),
            Loaded::Failed(words) => Err(Some(words.clone())),
        };
        let again = |label: &'static str, cx: &mut Context<Self>| {
            Button::new("turn-on", label).on_click(cx.listener(|this, _, _, cx| this.turn_on(cx)))
        };
        let (content, left) = match now {
            Ok(Some(remote)) => {
                let off = Button::new("turn-off", "Turn off");
                let off = off.on_click(cx.listener(|this, _, window, cx| this.turn_off(window, cx)));
                (self.code(&remote, cx), Some(off))
            }
            Ok(None) => {
                let words = "Phones can't open the remote control with the earlier code any more.";
                (div().child(Notice::new(Tone::Info, "The phone remote is off").text(words)), Some(again("Turn on", cx)))
            }
            Err(None) => {
                let ring = progress_ring("asks", px(28.), cx);
                (div().flex().items_center().justify_center().h(px(CODE)).child(ring), None)
            }
            Err(Some(words)) => {
                (div().child(Notice::new(Tone::Critical, "Something went wrong").text(words)), Some(again("Try again", cx)))
            }
        };
        let done = Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .child(dialog_buttons(done, div().children(left), None, cx))
    }
}
