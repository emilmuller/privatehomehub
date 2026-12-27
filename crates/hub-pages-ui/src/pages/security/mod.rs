//! Everything about getting in: how this device does that, where else somebody is signed in, and who gets in when they
//! can't.

mod browser;
mod devices;
mod emergency;
mod password;
mod recovery;

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, Window, div, px};
use hub_app::{AccessChip, Account, Fact, Part, Section, Seen};
use hub_client::protocol::{Audience, Role};
use hub_ui::{Icon, page};

use self::{devices::Devices, emergency::Emergency, password::Password, recovery::Recoveries};

pub use devices::device_row;

pub const SECURITY: Section =
    Section::new("security", "Sign-in and security", Icon::Shield, |_, cx| cx.new(|cx| Security::new([], cx)).into())
        .setting()
        .also("account, login, innlogging, sikkerhet")
        .parts(&[
            Part::of("Change password", Icon::Lock)
                .titled("Password")
                .also("change password, new password, forgot my password, sign-in, passord, bytte passord"),
            Part::of("Your devices", Icon::Devices)
                .also("lost phone, stolen laptop, where am i signed in, sign out other devices, someone else is signed in, mistet telefon"),
            Part::of("Sign in on a browser", Icon::Globe).also("use at work, website, another computer, web version"),
            RECOVERY,
            Part::of("Emergency access", Icon::Key).also("if something happens to me, death, inheritance, someone else gets in"),
        ])
        .seen(Seen::Sign(who_sees));

pub const RECOVERY: Part = Part::of("Account recovery", Icon::Key)
    .also("recovery code, recovery contact, forgot my password, locked out, can't sign in, lost phone, glemt passord");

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

pub struct Security {
    password: Entity<Password>,
    /// The ways to sign in on this device.
    ways_in: Vec<AnyView>,
    recovery: Entity<Recoveries>,
    devices: Entity<Devices>,
    emergency: Entity<Emergency>,
    /// Set once there is something to do about these, so that nobody has to look for it below their devices. It stays,
    /// because what has just been clicked should not move away.
    recovery_first: bool,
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
        let recovery = cx.new(Recoveries::new);
        cx.observe(&recovery, |this, recovery, cx| {
            if recovery.read(cx).is_urgent() && !this.recovery_first {
                this.recovery_first = true;
                cx.notify();
            }
        })
        .detach();
        Self {
            password: cx.new(Password::new),
            ways_in: ways_in.into(),
            recovery,
            devices: cx.new(Devices::new),
            emergency,
            recovery_first: false,
            emergency_first: false,
        }
    }
}

impl Render for Security {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let emergency = |first: bool| (self.emergency_first == first).then(|| self.emergency.clone());
        let recovery = |first: bool| (self.recovery_first == first).then(|| self.recovery.clone());
        let body = div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .children(recovery(true))
            .children(emergency(true))
            .child(self.password.clone())
            .children(self.ways_in.clone())
            .children(recovery(false))
            .child(self.devices.clone())
            .children(emergency(false));
        page(
            "security",
            "Sign-in and security",
            "How you sign in, where you're signed in, and who can help you or gets access in an emergency.",
            body,
            cx,
        )
    }
}
