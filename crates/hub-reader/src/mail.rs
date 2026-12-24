//! Emails: what they say, and what is attached to them.

use mail_parser::MessageParser;

use crate::enclosed::{Found, Take};

/// Pictures that are smaller are logos, and those that count whether somebody opened the mail.
const SMALL: usize = 20_000;

/// Who wrote what to whom.
pub fn text(bytes: &[u8]) -> Option<String> {
    let mail = MessageParser::default().parse(bytes)?;
    let mut text = String::new();
    for (word, people) in [("From", mail.from()), ("To", mail.to())] {
        let people = people.into_iter().flat_map(|people| people.mailboxes());
        let people = people.map(|one| [one.name(), one.address()].into_iter().flatten().collect::<Vec<_>>().join(" "));
        let people = people.collect::<Vec<_>>().join(", ");
        if !people.is_empty() {
            text += &format!("{word}: {people}\n");
        }
    }
    if let Some(date) = mail.date() {
        text += &format!("Date: {}\n", date.to_rfc3339());
    }
    if let Some(subject) = mail.subject() {
        text += &format!("Subject: {subject}\n");
    }
    text += "\n";
    text += &mail.body_text(0).unwrap_or_default();
    Some(text)
}

pub fn take(bytes: &[u8], taker: &mut impl Take) -> Option<()> {
    let mail = MessageParser::default().parse(bytes)?;
    for part in mail.attachments() {
        let nested = part.nested().map(|nested| format!("{}.eml", nested.subject().unwrap_or("Forwarded email")));
        let name = nested.or_else(|| part.attachment_name().map(str::to_owned));
        let content = part.decoded().into_owned();
        let kind = part.content_type().map(|kind| format!("{}/{}", kind.ctype(), kind.subtype().unwrap_or_default()));
        let (kind, mime) = hub_media::kind(&kind.unwrap_or_default(), name.as_deref().unwrap_or_default());
        let found = Found { name, page: Some(1), ..Found::default() };
        if kind != hub_protocol::FileKind::Photo {
            taker.take(content, Found { name: found.name.or(Some("Attachment".into())), mime, ..found });
        } else if content.len() >= SMALL {
            taker.take_picture(content, found);
        }
    }
    Some(())
}
