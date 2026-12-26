//! Everything about getting in: how this device does that, where else somebody is signed in, and who gets in when they
//! can't.

mod browser;
mod devices;
mod emergency;

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, Context, Entity, Window, div, px};
use hub_app::{Part, Section};
use hub_ui::{Icon, page};

use self::{devices::Devices, emergency::Emergency};

pub use devices::{ask_to_sign_out, device_row};

pub const SECURITY: Section =
    Section::new("security", "Sign-in and security", Icon::Shield, |_, cx| cx.new(|cx| Security::new([], cx)).into())
        .setting()
        .parts(&[
            Part::of("Your devices", Icon::Devices),
            Part::of("Sign in on a browser", Icon::Globe),
            Part::of("Emergency access", Icon::Key),
        ]);

pub struct Security {
    /// The ways to sign in on this device.
    ways_in: Vec<AnyView>,
    devices: Entity<Devices>,
    emergency: Entity<Emergency>,
    /// Set once there is something to do about emergency access, so that nobody has to look for it below their devices. It
    /// stays, because what has just been clicked should not move away.
    emergency_first: bool,
}

impl Security {
    /// `ways_in` is what there is to set about signing in on this device.
    pub fn new(ways_in: impl Into<Vec<AnyView>>, cx: &mut Context<Self>) -> Self {
        let emergency = cx.new(Emergency::new);
        cx.observe(&emergency, |this, emergency, cx| {
            if emergency.read(cx).is_urgent() && !this.emergency_first {
                this.emergency_first = true;
                cx.notify();
            }
        })
        .detach();
        Self {
            ways_in: ways_in.into(),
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
            .children(self.ways_in.clone())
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
