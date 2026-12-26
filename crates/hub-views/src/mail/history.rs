//! What happened to a conversation or to all mail lately.

use hub_protocol::mail::{Deed, Did, MailDeed, Party, Thread};
use hub_words::Region;
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use super::subject;

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// Somebody wrote it, or the person did.
    Mail {
        from: Party,
        is_mine: bool,
    },
    Did(Deed),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub at: Timestamp,
    pub what: What,
    pub mailbox: Uuid,
    /// The conversation it happened to, where that is not plain.
    pub about: Option<(Uuid, String)>,
}

/// The mails and all that happened to them, the newest first.
pub fn history(thread: &Thread, deeds: Vec<Deed>) -> Vec<Entry> {
    let mailbox = thread.line.mailbox;
    // What the assistant has sent is there already, with who did it.
    let sent: Vec<Uuid> = deeds
        .iter()
        .flat_map(|deed| &deed.did)
        .filter_map(|did| if let Did::Sent { mail, .. } = did { Some(*mail) } else { None })
        .collect();
    let mails = thread.mails.iter().filter(|mail| !sent.contains(&mail.id)).map(|mail| Entry {
        at: mail.at,
        what: What::Mail { from: mail.from.clone(), is_mine: mail.is_mine },
        mailbox,
        about: None,
    });
    let deeds = deeds.into_iter().map(|deed| Entry { at: deed.at, what: What::Did(deed), mailbox, about: None });
    let mut all: Vec<Entry> = deeds.chain(mails).collect();
    all.sort_by_key(|entry| std::cmp::Reverse(entry.at));
    all
}

/// One of all mail, which says which conversation it is about.
impl From<MailDeed> for Entry {
    fn from(one: MailDeed) -> Self {
        Self {
            at: one.deed.at,
            what: What::Did(one.deed),
            mailbox: one.mailbox,
            about: Some((one.thread, subject(&one.subject))),
        }
    }
}

/// Everything that was done at once, as one sentence.
pub fn in_words(did: &[Did], now: &ZonedDateTime, region: &Region) -> String {
    let time = |at: Timestamp| region.until(at, now);
    let mut words: Vec<String> = did.iter().map(|did| did.in_words(time)).collect();
    for words in words.iter_mut().skip(1) {
        if let Some(first) = words.get(..1).map(str::to_lowercase) {
            words.replace_range(..1, &first);
        }
    }
    words.join(", ")
}

#[cfg(test)]
mod tests {
    use hub_protocol::mail::Kind;

    use super::*;

    #[test]
    fn what_was_done_at_once_is_one_sentence() {
        let did = [Did::Sorted(Kind::ForYou), Did::NeedsReply(true), Did::Labeled { name: "House".into(), on: true }];
        let now = "2027-01-12T10:00[Europe/Oslo]".parse().unwrap();
        let said = |did: &[Did]| in_words(did, &now, &Region::from_locale("nb-NO"));
        assert_eq!(said(&did), "Sorted into Personal, marked as needs reply, added the label House");
        assert_eq!(said(&[]), "");
    }
}
