//! Everything about getting in: on this computer, with passkeys, and where else somebody is signed in.

mod browser;
mod devices;
mod emergency;
mod here;
mod passkeys;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window, div, px};
use hub_app::{Part, Section};
use hub_ui::{Icon, page};

use self::{devices::Devices, emergency::Emergency, here::Here, passkeys::Passkeys};

pub use devices::{ask_to_sign_out, device_row};

pub const SECURITY: Section =
    Section::new("security", "Sign-in and security", Icon::Shield, |_, cx| cx.new(Security::new).into())
        .setting()
        .parts(&[
            Part::of("PIN", Icon::Lock),
            Part::of("Sign-in on this computer", Icon::Lock),
            Part::of("Auto-lock", Icon::Lock),
            Part::of("Passkeys", Icon::Key),
            Part::of("Your devices", Icon::Devices),
            Part::of("Sign in on a browser", Icon::Globe),
            Part::of("Emergency access", Icon::Key),
        ]);

struct Security {
    here: Entity<Here>,
    passkeys: Entity<Passkeys>,
    devices: Entity<Devices>,
    emergency: Entity<Emergency>,
    /// Set once there is something to do about emergency access, so that nobody has to look for it below their devices. It
    /// stays, because what has just been clicked should not move away.
    emergency_first: bool,
}

impl Security {
    fn new(cx: &mut Context<Self>) -> Self {
        let emergency = cx.new(Emergency::new);
        cx.observe(&emergency, |this, emergency, cx| {
            if emergency.read(cx).is_urgent() && !this.emergency_first {
                this.emergency_first = true;
                cx.notify();
            }
        })
        .detach();
        Self {
            here: cx.new(Here::new),
            passkeys: cx.new(Passkeys::new),
            devices: cx.new(Devices::new),
            emergency,
            emergency_first: false,
        }
    }
}

impl Render for Security {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (first, last) = match self.emergency_first {
            true => (Some(self.emergency.clone()), None),
            false => (None, Some(self.emergency.clone())),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .children(first)
            .child(self.here.clone())
            .child(self.passkeys.clone())
            .child(self.devices.clone())
            .children(last);
        page(
            "security",
            "Sign-in and security",
            "How you sign in, where you're signed in, and who gets access in an emergency.",
            body,
            cx,
        )
    }
}
