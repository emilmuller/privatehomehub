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
    Part::of("PIN", Icon::Lock),
    Part::of("Sign-in on this computer", Icon::Lock),
    Part::of("Auto-lock", Icon::Lock),
    Part::of("Change password", Icon::Key).titled("Password"),
    Part::of("Passkeys", Icon::Key),
    Part::of("Your devices", Icon::Devices),
    Part::of("Sign in on a browser", Icon::Globe),
    Part::of("Emergency access", Icon::Key),
]);
