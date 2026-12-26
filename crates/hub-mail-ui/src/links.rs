//! Links in mail. Whoever wants to trick somebody lets them read one address and opens another.

use gpui_kit::{App, Window};
use hub_app::open_address;
use hub_chat_ui::links::is_safe;
use hub_client::protocol::mail::{Doubt, Mail, Party};
use hub_ui::Sure;

/// What counts for the links in a mail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sender {
    /// Whose address it came from.
    site: Option<String>,
    has_doubts: bool,
    is_suspicious: bool,
}

impl Sender {
    pub fn of(mail: &Mail) -> Self {
        Self {
            site: hub_sites::site_of_mail(&mail.from.address),
            has_doubts: !mail.doubts.is_empty(),
            is_suspicious: mail.doubts.iter().any(Doubt::is_grave),
        }
    }

    /// Whoever sent something that nobody has looked at yet. Its word does not count.
    pub fn unknown(from: Option<&Party>) -> Self {
        let site = from.and_then(|from| hub_sites::site_of_mail(&from.address));
        Self { site, has_doubts: true, is_suspicious: false }
    }

    /// Why somebody should think before they open a link with these words: a title, and what is wrong.
    fn question(&self, words: &str, address: &str) -> Option<(String, String)> {
        if !address.to_lowercase().starts_with("http") {
            return None;
        }
        let site = hub_sites::site(address)?;
        let title = format!("This link opens {site}");
        // Most who send newsletters count who opens a link, and lead there through somebody else. That is their own word.
        let is_own = |named: &String| !self.has_doubts && self.site.as_ref() == Some(named);
        if let Some(named) = hub_sites::named(words).filter(|named| *named != site && !is_own(named)) {
            return Some((
                title,
                format!("The email shows an address at {named}. Only open it if you trust the sender."),
            ));
        }
        if self.is_suspicious {
            return Some((
                title,
                "The hub found something suspicious about this email. Only open it if you're sure.".into(),
            ));
        }
        hub_sites::hides(address)
            .then(|| (title, "The address hides where it leads. Only open it if you trust the sender.".into()))
    }
}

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

/// The words of the link to an address in a text, which is Markdown.
pub fn words_of<'t>(text: &'t str, address: &str) -> &'t str {
    let end = text.match_indices("](").find(|(at, _)| text[at + 2..].trim_start_matches('<').starts_with(address));
    end.and_then(|(end, _)| Some(&text[text[..end].rfind('[')? + 1..end])).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(sender: &Sender, words: &str, address: &str) -> bool {
        sender.question(words, address).is_some()
    }

    #[test]
    fn a_link_that_leads_somewhere_else_is_asked_about() {
        let shop = Sender { site: Some("shop.no".into()), ..Sender::default() };
        assert!(asks(&shop, "www.bank.no", "https://login.evil.example/bank.no"));
        assert!(asks(&shop, "Log in", "http://192.0.2.7/bank"));
        for (words, address) in [
            ("Log in", "https://login.evil.example"),
            ("www.bank.no", "https://login.bank.no/start"),
            // The shop counts who opens it.
            ("www.shop.no", "https://click.mailer.example/8312"),
            ("bob@bank.no", "mailto:bob@bank.no"),
        ] {
            assert!(!asks(&shop, words, address), "{words}");
        }
    }

    #[test]
    fn every_link_in_a_suspicious_mail_is_asked_about() {
        let sender = Sender { site: Some("shop.no".into()), has_doubts: true, is_suspicious: true };
        assert!(asks(&sender, "Log in", "https://shop.no") && asks(&sender, "www.shop.no", "https://evil.example"));
        // A new address of somebody they know is not as bad, but its word does not count.
        let sender = Sender { is_suspicious: false, ..sender };
        assert!(!asks(&sender, "Log in", "https://shop.no") && asks(&sender, "www.shop.no", "https://evil.example"));
    }

    #[test]
    fn links_have_words() {
        let text = "Go to [the shop](https://shop.no/a) or [www.bank.no](https://evil.example/x?y=1).";
        assert_eq!(words_of(text, "https://evil.example/x?y=1"), "www.bank.no");
        assert_eq!(words_of(text, "https://nowhere.example"), "");
    }
}
