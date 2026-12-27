//! Links in what others wrote.

use gpui_kit::component::text::TextView;
use gpui_kit::{App, ClickEvent, MouseButton, base::text::Link};
use hub_app::open_address;
pub use hub_design::is_safe_link as is_safe;

/// Leaves only links to the web, to mail addresses and to phone numbers, also for a text message. Windows runs whatever else an address leads to,
/// such as a program on a network drive, and a text can come from anyone.
pub fn safe_links(text: TextView) -> TextView {
    text.link(safe).on_link_click(|address, event, _, cx| open_link(address, event, cx))
}

/// A link of a text, if it is one that [`safe_links`] leaves.
pub(crate) fn safe(link: &Link, _: &App) -> Option<Link> {
    is_safe(&link.url).then(|| link.clone())
}

/// Whether somebody wants to open a link, and not do something else with it.
pub fn is_meant(event: &ClickEvent) -> bool {
    match event {
        ClickEvent::Mouse(click) => matches!(click.up.button, MouseButton::Left | MouseButton::Middle),
        ClickEvent::Touch(click) => !click.long_press,
        ClickEvent::Keyboard(_) => true,
    }
}

/// What a click on a link does, for texts that do more with some of them.
pub fn open_link(address: &str, event: &ClickEvent, cx: &mut App) {
    if is_meant(event) && is_safe(address) {
        open_address(address, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::is_safe;

    #[test]
    fn nothing_that_runs_is_a_link() {
        for address in [
            "https://example.com/a?b=c",
            "HTTP://example.com",
            "mailto:bob@example.com",
            "tel:+4712345678",
            "sms:+4712345678?body=Hi",
        ] {
            assert!(is_safe(address), "{address}");
        }
        for address in [
            "file:///C:/Windows/System32/calc.exe",
            "file://elsewhere.example/share/photos.exe",
            r"\\elsewhere.example\share\photos.exe",
            r"C:\Windows\System32\calc.exe",
            "ms-settings:privacy",
            "javascript:alert(1)",
            "photos.exe",
            " https://example.com",
            "",
        ] {
            assert!(!is_safe(address), "{address}");
        }
    }
}
