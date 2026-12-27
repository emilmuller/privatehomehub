//! The name of a device, which people see wherever it's mentioned and the assistant calls it by.

use gpui_kit::{App, SharedString, Window};
use hub_ui::{AskName, Button, Icon, Kind, Sure};
use uuid::Uuid;

use crate::{Account, failure, online};

/// Goes at the end of a row about the device.
pub fn rename_device_button(id: Uuid, name: impl Into<SharedString>) -> Button {
    let name = name.into();
    Button::icon_only(SharedString::from(format!("rename-{id}")), Icon::Edit, "Rename")
        .kind(Kind::Subtle)
        .on_click(move |_, window, cx| ask_device_name(id, name.clone(), window, cx))
}

/// Asks for another name, for a menu about the device.
pub fn ask_device_name(id: Uuid, now: SharedString, window: &mut Window, cx: &mut App) {
    let rename = move |name: String, cx: &mut App| {
        let session = Account::session(cx);
        let renamed = online(cx, async move { session.rename_device(id, &name).await });
        cx.spawn(async move |cx| renamed.await.map_err(|error| cx.update(|cx| failure(&error, cx))))
    };
    AskName::new("Rename device", "Name", "Rename").now(now).ask(rename, |(), _, _| {}, window, cx);
}

/// Asks before a device is signed out, because somebody has to go there to sign in again.
pub fn ask_to_sign_out(name: &str, then: impl Fn(&mut App) + 'static, window: &mut Window, cx: &mut App) {
    let words = "To use the hub there again, someone has to sign in on that device.";
    Sure::lose(format!("Sign out “{name}”?"), words, "Sign out", then, window, cx);
}
