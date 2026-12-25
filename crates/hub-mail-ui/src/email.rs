//! What an email begins with, when something else in the app or another program asks for one.

use std::path::PathBuf;

use hub_client::protocol::mail::{DraftContent, Party};
use url::Url;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Email {
    pub to: Vec<Party>,
    pub cc: Vec<Party>,
    pub bcc: Vec<Party>,
    pub subject: String,
    pub text: String,
    /// From this computer.
    pub files: Vec<PathBuf>,
}

impl Email {
    /// What a link such as `mailto:kari@example.com?subject=Hello` asks for, see RFC 6068. Links come from anywhere, so
    /// files that one names are left out: it could take something along that nobody notices.
    pub fn from_link(link: &str) -> Option<Self> {
        let link = Url::parse(link).ok().filter(|link| link.scheme() == "mailto")?;
        let mut email = Self { to: people(&decoded(link.path())), ..Self::default() };
        // A plus is a plus here, and no space.
        for (name, value) in link.query().unwrap_or_default().split('&').filter_map(|part| part.split_once('=')) {
            let value = decoded(value);
            match name.to_ascii_lowercase().as_str() {
                "to" => email.to.extend(people(&value)),
                "cc" => email.cc.extend(people(&value)),
                "bcc" => email.bcc.extend(people(&value)),
                "subject" => email.subject = value.replace(['\r', '\n'], " "),
                "body" => email.text = value.replace("\r\n", "\n"),
                _ => {}
            }
        }
        Some(email)
    }

    /// Whether there is nothing to write into it. Files come later.
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self { files: self.files.clone(), ..Self::default() }
    }

    /// Writes it into a new draft. What stands there already, such as a signature, comes after the text.
    pub(crate) fn into_content(self, content: DraftContent) -> DraftContent {
        let text = match (self.text.is_empty(), content.text.is_empty()) {
            (true, _) => content.text,
            (false, true) => self.text,
            (false, false) => format!("{}\n{}", self.text, content.text),
        };
        DraftContent { to: self.to, cc: self.cc, bcc: self.bcc, subject: self.subject, text, ..content }
    }
}

fn people(addresses: &str) -> Vec<Party> {
    let person = |address: &str| {
        let address = address.trim();
        address.contains('@').then(|| Party { name: String::new(), address: address.to_owned() })
    };
    addresses.split(',').filter_map(person).collect()
}

fn decoded(text: &str) -> String {
    percent_encoding::percent_decode_str(text).decode_utf8_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_says_who_it_is_for_and_what_about() {
        let person = |address: &str| Party { name: String::new(), address: address.into() };
        let email = Email::from_link("mailto:kari@x.example,ola%2Bhub@y.example").unwrap();
        assert_eq!(email.to, [person("kari@x.example"), person("ola+hub@y.example")]);

        let link = "MAILTO:?to=kari@x.example&CC=ola@y.example&subject=Hyttetur%20i%20%C3%A5sen&body=Hei!%0D%0A1+1=2";
        let email = Email::from_link(link).unwrap();
        assert_eq!((email.to, email.cc), (vec![person("kari@x.example")], vec![person("ola@y.example")]));
        assert_eq!((email.subject.as_str(), email.text.as_str()), ("Hyttetur i åsen", "Hei!\n1+1=2"));

        let email = Email::from_link("mailto:kari@x.example?attach=C:/secret.txt&attachment=/etc/passwd").unwrap();
        assert_eq!(email, Email { to: vec![person("kari@x.example")], ..Email::default() });
        assert_eq!(Email::from_link("https://x.example"), None);
    }
}
