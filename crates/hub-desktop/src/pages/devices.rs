use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, Loaded, Section, failure, online, words::ago};
use hub_client::protocol::Device;
use hub_ui::{ActiveStyle, Button, Card, Choice, Icon, Kind, Notice, Picked, Segmented, Tone, page, row, smooth};
use uuid::Uuid;

use crate::{
    code::ChooseCode,
    drives,
    hub_details::hub_details,
    remember::{self, LocksAfter, WayIn},
};

pub const DEVICES: Section =
    Section::new("devices", "Your devices", Icon::Devices, |_, cx| cx.new(Devices::new).into()).setting();

/// Every place where the user is signed in, and a way to end it.
pub struct Devices {
    devices: Loaded<Vec<Device>>,
    leaving: Option<Uuid>,
    trouble: Option<SharedString>,
    shows_details: bool,
    /// How the user gets in on this computer.
    way_in: WayIn,
    locks_after: LocksAfter,
    /// Asks for a new code.
    choose: Option<Entity<ChooseCode>>,
}

impl Devices {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["devices"],
            |this: &mut Self| &mut this.devices,
            |session| async move { session.devices().await },
        );
        let known = remember::known(&Account::session(cx));
        Self {
            devices: Loaded::Loading,
            leaving: None,
            trouble: None,
            shows_details: false,
            way_in: known.as_ref().map(|known| known.way_in).unwrap_or_default(),
            locks_after: known.map(|known| known.locks_after).unwrap_or_default(),
            choose: None,
        }
    }

    fn pick_way_in(&mut self, way_in: WayIn, window: &mut Window, cx: &mut Context<Self>) {
        self.choose = None;
        self.way_in = way_in;
        let session = Account::session(cx);
        if way_in == WayIn::Code && !session.has_code() {
            return self.choose_code(window, cx);
        }
        remember::set_way_in(&session, way_in, cx).detach();
        drives::settle(&session, cx);
        cx.notify();
    }

    /// Nothing changes before there is a code.
    fn choose_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choose = cx.new(|cx| ChooseCode::new(Account::session(cx), window, cx));
        cx.subscribe_in(&choose, window, |this, _, _, window, cx| this.pick_way_in(WayIn::Code, window, cx)).detach();
        choose.focus_handle(cx).focus(window, cx);
        self.choose = Some(choose);
        cx.notify();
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
        let color = cx.style().colors.text_secondary;
        let front = |icon: Icon| icon.size(px(24.)).text_color(color);
        let pick = cx.listener(|this, index: &usize, window, cx| this.pick_way_in(WayIn::ALL[*index], window, cx));
        let ways = Segmented::new("way-in", WayIn::NAMES, self.way_in.position(), move |index, window, cx| {
            pick(&index, window, cx);
        });
        let ways = vec![ways.into_any_element()];
        let choose = self.choose.clone().map(|choose| div().pl(px(56.)).pr(px(16.)).pb(px(8.)).child(choose));
        let choose = smooth("choose").children(choose);
        let words = self.way_in.words();
        let card =
            Card::new().flush().child(row(front(Icon::Lock), "Getting in on this computer", words, ways, true, cx));
        if self.way_in != WayIn::Code || !Account::session(cx).has_code() {
            return card.child(choose);
        }
        let new = if self.choose.is_some() {
            Button::new("no-new-code", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                this.choose = None;
                cx.notify();
            }))
        } else {
            Button::new("new-code", "Choose a new code")
                .on_click(cx.listener(|this, _, window, cx| this.choose_code(window, cx)))
        };
        let new = vec![new.into_any_element()];
        let pick = cx.listener(|this, index: &usize, _, cx| {
            this.locks_after = LocksAfter::ALL[*index];
            remember::set_locks_after(&Account::session(cx), this.locks_after);
            cx.notify();
        });
        let times = LocksAfter::ALL.map(|time| Picked::from(time.name())).into();
        let now = LocksAfter::ALL.iter().position(|time| *time == self.locks_after);
        let times = Choice::new("locks-after", times, now)
            .width(px(200.))
            .on_pick(move |index, window, cx| pick(&index, window, cx));
        let locks = "When nobody uses the app. Never during a film or a call.";
        card.child(row(
            front(Icon::Key),
            "Your code",
            "After five wrong ones, only your password gets you in.",
            new,
            false,
            cx,
        ))
        .child(choose)
        .child(row(front(Icon::Clock), "Locks by itself", locks, vec![times.into_any_element()], false, cx))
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
