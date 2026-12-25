//! Links in what others wrote.

use gpui_kit::component::text::TextView;
use gpui_kit::{App, ClickEvent, MouseButton};

/// Leaves only links to the web, to mail addresses and to phone numbers. Windows runs whatever else an address leads to,
/// such as a program on a network drive, and a text can come from anyone.
pub fn safe_links(text: TextView) -> TextView {
    text.link(|link, _| is_safe(&link.url).then(|| link.clone()))
}

pub fn is_safe(address: &str) -> bool {
    let start = address.split_once(':').map_or("", |(start, _)| start);
    ["https", "http", "mailto", "tel"].iter().any(|safe| start.eq_ignore_ascii_case(safe))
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
pub fn open_link(address: &str, event: &ClickEvent, cx: &App) {
    if is_meant(event) && is_safe(address) {
        cx.open_url(address);
    }
}

#[cfg(test)]
mod tests {
    use super::is_safe;

    #[test]
    fn nothing_that_runs_is_a_link() {
        for address in ["https://example.com/a?b=c", "HTTP://example.com", "mailto:bob@example.com", "tel:+4712345678"]
        {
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
