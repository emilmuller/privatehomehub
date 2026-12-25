//! Everything about getting in: on this computer, with passkeys, and where else somebody is signed in.

mod devices;
mod emergency;
mod here;
mod passkeys;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window, div, px};
use hub_app::{Part, Section};
use hub_ui::{Icon, page};

use self::{devices::Devices, emergency::Emergency, here::Here, passkeys::Passkeys};

pub use devices::device_row;

pub const SECURITY: Section =
    Section::new("security", "Sign-in and security", Icon::Shield, |_, cx| cx.new(Security::new).into())
        .setting()
        .parts(&[
            Part::of("PIN", Icon::Lock),
            Part::of("Auto-lock", Icon::Lock),
            Part::of("Passkeys", Icon::Key),
            Part::of("Your devices", Icon::Devices),
            Part::of("Emergency access", Icon::Key),
        ]);

struct Security {
    here: Entity<Here>,
    passkeys: Entity<Passkeys>,
    devices: Entity<Devices>,
    emergency: Entity<Emergency>,
}

impl Security {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            here: cx.new(Here::new),
            passkeys: cx.new(Passkeys::new),
            devices: cx.new(Devices::new),
            emergency: cx.new(Emergency::new),
        }
    }
}

impl Render for Security {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(self.here.clone())
            .child(self.passkeys.clone())
            .child(self.devices.clone())
            .child(self.emergency.clone());
        page(
            "security",
            "Sign-in and security",
            "How you sign in, where you're signed in, and who gets access in an emergency.",
            body,
            cx,
        )
    }
}
