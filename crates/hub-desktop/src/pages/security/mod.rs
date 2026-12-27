//! How somebody signs in on this computer, on the page with everything about getting in.

mod here;
mod passkeys;
mod password;

use gpui_kit::prelude::*;
use hub_app::{Part, Section};
use hub_pages_ui::pages::{SECURITY as EVERYWHERE, Security};
use hub_ui::Icon;

use self::{here::Here, passkeys::Passkeys, password::Password};

/// The page that every device has, with what there is on a computer above it.
pub const SECURITY: Section = Section {
    open: |_, cx| {
        let ways_in = [cx.new(Here::new).into(), cx.new(|_| Password).into(), cx.new(Passkeys::new).into()];
        cx.new(|cx| Security::new(ways_in, cx)).into()
    },
    ..EVERYWHERE
}
.parts(&[
    Part::of("Change password", Icon::Key).titled("Password").also("change password, new password, forgot my password, sign-in, passord, bytte passord"),
    Part::of("PIN", Icon::Lock).also("pin code, unlock faster, pinkode"),
    Part::of("Sign-in on this computer", Icon::Lock).also("stay signed in, remember me, ask for my password"),
    Part::of("Auto-lock", Icon::Lock).also("lock screen, lock the app, lås"),
    Part::of("Passkeys", Icon::Key).also("fingerprint, face, windows hello, touch id, sign in without password, fingeravtrykk"),
    Part::of("Your devices", Icon::Devices)
        .also("lost phone, stolen laptop, where am i signed in, sign out other devices, someone else is signed in, mistet telefon"),
    Part::of("Sign in on a browser", Icon::Globe).also("use at work, website, another computer, web version"),
    Part::of("Emergency access", Icon::Key).also("if something happens to me, death, inheritance, someone else gets in"),
]);
