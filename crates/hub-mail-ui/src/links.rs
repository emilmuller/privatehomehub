//! Opens links in mail.

use gpui_kit::{App, Window};
use hub_app::open_address;
use hub_chat_ui::links::is_safe;
use hub_ui::Sure;
use hub_views::mail::links::Sender;

/// Opens a link, and asks before if it is not what it seems to be.
pub fn follow(words: &str, address: &str, sender: &Sender, window: &mut Window, cx: &mut App) {
    if !is_safe(address) {
        return;
    }
    match sender.question(words, address) {
        None => open_address(address, cx),
        Some((title, why)) => {
            let to = address.to_owned();
            Sure::warn(title, why, "Open link", "Cancel", move |cx| open_address(&to, cx), window, cx);
        }
    }
}
