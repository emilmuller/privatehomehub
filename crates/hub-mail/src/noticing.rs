//! Mail that waits for an answer, in the overview of somebody's day. The AI has said so when it sorted the mail, so nobody
//! is asked here.

use hub_live::To;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    mail::{Change, ChangeThreads, FindThreads, MailAccess, Party, Place, ThreadLine},
    notices::{Does, NOTICES, Notice, Press, Pressed, Thing, ThingKind, Weight},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{Mail, Reader};

/// More than this are one pile.
const MOST: usize = 3;
/// After so many days, whoever wrote does not count on an answer any more.
const PATIENCE: i64 = 14;

/// What the button settles, and what takes that back.
#[derive(Debug, Serialize, Deserialize)]
struct Deed {
    needs_no_answer: Uuid,
}

/// Whoever wrote, and not the one who reads it.
fn who<'a>(line: &'a ThreadLine, mine: &[String]) -> &'a str {
    let is_mine = |party: &&Party| mine.iter().any(|own| own.eq_ignore_ascii_case(&party.address));
    line.people.iter().rfind(|party| !is_mine(party)).or(line.people.last()).map_or("Someone", Party::called)
}

fn notice(line: &ThreadLine, mine: &[String]) -> Notice {
    let deed = Deed { needs_no_answer: line.id };
    Notice {
        // When somebody writes again, it matters anew.
        id: format!("{}-{}", line.id, line.at.as_second()),
        kind: "waits".into(),
        icon: "💬".into(),
        title: format!("{} is waiting for your reply", who(line, mine)),
        text: line.gist.clone().unwrap_or_else(|| line.subject.clone()),
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: true,
        about: Some(Thing::new(ThingKind::Mail, line.id)),
        opens: None,
        presses: vec![Press {
            label: "No reply needed".into(),
            does: Does::Touch(serde_json::to_value(deed).unwrap_or_default()),
        }],
    }
}

/// `lines` has the newest first.
fn notices(lines: &[ThreadLine], mine: &[String], asked: &Asked) -> Vec<Notice> {
    let oldest = asked.hours_ahead(-24 * PATIENCE);
    let waits: Vec<Notice> = lines.iter().filter(|line| line.at > oldest).map(|line| notice(line, mine)).collect();
    if waits.len() <= MOST {
        return waits;
    }
    let mut names: Vec<&str> = vec![];
    for name in lines.iter().filter(|line| line.at > oldest).map(|line| who(line, mine)) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let more = if names.len() > MOST { " and others" } else { "" };
    names.truncate(MOST);
    vec![Notice {
        id: format!("pile-{}", waits[0].id),
        title: format!("{} emails need your reply", waits.len()),
        text: format!("From {}{more}", names.join(", ")),
        presses: vec![],
        ..waits[0].clone()
    }]
}

impl Mail {
    /// Other mail waits for an answer than before.
    pub(crate) fn notices_changed(&self, user: Uuid) {
        self.0.setup.live.tell(To::User(user), NOTICES);
    }

    async fn settle(&self, asked: &Asked, with: &Value, is_settled: bool) -> Result<(), String> {
        let deed: Deed = serde_json::from_value(with.clone()).map_err(|error| error.to_string())?;
        let change = ChangeThreads { threads: vec![deed.needs_no_answer], change: Change::ToAnswer(!is_settled) };
        self.change(reader(asked), &change).await.map_err(|error| error.to_string())
    }
}

impl Lookout for Mail {
    fn id(&self) -> &'static str {
        "mail"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let find = FindThreads { place: Place::ToAnswer, ..Default::default() };
            let found = self.find(reader(asked), &find).await.map_err(|error| error.to_string())?;
            if found.threads.is_empty() {
                return Ok(vec![]);
            }
            let mailboxes = self.mailboxes(reader(asked)).await.map_err(|error| error.to_string())?;
            // The assistant reads the overview as well.
            let is_closed = |line: &ThreadLine| {
                let its = mailboxes.iter().find(|mailbox| mailbox.id == line.mailbox);
                its.is_none_or(|mailbox| mailbox.details.access == MailAccess::Off)
            };
            let lines: Vec<ThreadLine> = found.threads.into_iter().filter(|line| !is_closed(line)).collect();
            let mine: Vec<String> = mailboxes.into_iter().map(|mailbox| mailbox.address).collect();
            Ok(notices(&lines, &mine, asked))
        })
    }

    fn press<'a>(&'a self, asked: &'a Asked, _: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async {
            self.settle(asked, with, true).await?;
            Ok(Pressed { said: Some("No longer waiting for a reply".into()), back: Some(with.clone()) })
        })
    }

    fn take_back<'a>(&'a self, asked: &'a Asked, with: &'a Value) -> Answer<'a, ()> {
        Box::pin(self.settle(asked, with, false))
    }
}

fn reader(asked: &Asked) -> Reader {
    Reader { user: asked.user, person: asked.person, is_assistant: false }
}

#[cfg(test)]
mod tests {
    use hub_protocol::mail::Kind;
    use jiff::{Timestamp, ToSpan, tz::TimeZone};

    use super::*;

    fn asked() -> Asked {
        let now: Timestamp = "2026-12-24T09:00:00Z".parse().unwrap();
        Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true }
    }

    fn line(name: &str, days: i64) -> ThreadLine {
        let party = |name: &str, address: &str| Party { name: name.into(), address: address.into() };
        ThreadLine {
            id: Uuid::from_u128(days as u128),
            mailbox: Uuid::nil(),
            subject: "Dinner".into(),
            people: vec![party(name, "x@friends.example"), party("Bob", "bob@bergs.example")],
            at: asked().now - (24 * days).hours(),
            kind: Kind::ForYou,
            gist: Some("Asks whether Friday works".into()),
            to_answer: true,
            to_remember: false,
            labels: vec![],
            snoozed_until: None,
            is_back: false,
            is_answered: false,
            muted: false,
            is_doubtful: false,
            mails: 2,
            unread: false,
            flagged: false,
            has_files: false,
            beginning: String::new(),
        }
    }

    #[test]
    fn it_names_whoever_waits_and_forgets_what_is_old() {
        let mine = ["bob@bergs.example".to_owned()];
        let found = notices(&[line("Kari", 1), line("Bo", 20)], &mine, &asked());
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].title.as_str(), found[0].text.as_str()),
            ("Kari is waiting for your reply", "Asks whether Friday works")
        );
        assert!(found[0].private);
    }

    #[test]
    fn many_are_one_pile() {
        let lines = [line("Kari", 1), line("Bo", 2), line("Kari", 3), line("Tove", 4)];
        let found = notices(&lines, &["bob@bergs.example".to_owned()], &asked());
        assert_eq!(found.len(), 1);
        let said = (found[0].title.as_str(), found[0].text.as_str());
        assert_eq!(said, ("4 emails need your reply", "From Kari, Bo, Tove"));
    }
}
