//! Everything about getting in: on this computer, with passkeys, and where else somebody is signed in.

mod browser;
mod devices;
mod emergency;
mod here;
mod passkeys;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use hub_app::{AccessChip, Account, Fact, Part, Section, Seen};
use hub_client::protocol::{Audience, Role};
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
        ])
        .seen(Seen::Sign(who_sees));

/// Everybody has a page of their own. Whoever looks after a child sees where it is signed in, and can do something when it
/// has lost a device or forgotten its password.
fn who_sees(cx: &App) -> AccessChip {
    let facts = [
        Fact::new(Icon::Shield, "Nobody else can change how you sign in."),
        Fact::new(Icon::Key, "Your hub never sees your password."),
        Fact::in_the_database(),
    ];
    if cx.global::<Account>().me.role != Role::Child {
        return AccessChip::for_all_of("security-seen", Audience::Private, facts, cx);
    }
    let [_, secret, kept] = facts;
    let words = "You and the people who manage you";
    let can = "They can see where you're signed in, sign out your devices and reset your password.";
    AccessChip::of("security-seen", Audience::Private, words, [Fact::new(Icon::Shield, can), secret, kept]).words(words)
}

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
