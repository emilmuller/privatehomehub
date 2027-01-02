//! Who the people behind addresses are, for the person whose mail it is.
//!
//! Anybody can write any name into a mail. So only the address counts, and not even that if something speaks against the
//! mail. Whose address it is stands in the person's contacts, or they said it on a card of the sender.

use std::sync::Arc;

use hub_contacts::Everybody;
use hub_home::Asking;
use hub_protocol::{
    contacts::Known,
    mail::{Doubt, Draft, Heard, Party, Thread, ThreadLine},
};
use uuid::Uuid;

use crate::{
    Mail, Reader,
    asked::{Asked, Wanted},
    store::MailRow,
};

/// Those whom one person knows. Nobody, if the hub could not look, because mail has to be there in any case.
pub(crate) struct Who(Option<Arc<Everybody>>);

impl Who {
    pub fn of(&self, address: &str) -> Option<Known> {
        self.0.as_ref()?.who(address)
    }

    /// The name and address of everybody.
    pub fn contacts(&self) -> Vec<(String, String)> {
        self.0.as_deref().map(Everybody::contacts).unwrap_or_default()
    }

    /// Somebody of this name, if there is only one.
    pub fn named(&self, name: &str) -> Option<Known> {
        self.0.as_ref()?.named(name)
    }

    pub fn introduce<'p>(&self, parties: impl IntoIterator<Item = &'p mut Party>) {
        for party in parties {
            party.known = self.of(&party.address);
        }
    }

    pub fn in_lines<'l>(&self, lines: impl IntoIterator<Item = &'l mut ThreadLine>) {
        lines.into_iter().filter(|line| !line.is_doubtful).for_each(|line| self.introduce(&mut line.people));
    }

    pub fn in_thread(&self, thread: &mut Thread) {
        self.in_lines([&mut thread.line]);
        for mail in thread.mails.iter_mut().filter(|mail| !mail.doubts.iter().any(Doubt::is_grave)) {
            self.introduce([&mut mail.from].into_iter().chain(&mut mail.to).chain(&mut mail.cc));
            if let Some(invitation) = &mut mail.invitation {
                self.introduce(invitation.from.iter_mut());
                self.introduce(invitation.guests.iter_mut().map(|guest| &mut guest.party));
            }
            // Whoever it is about can be somebody else than who sent it.
            if let Some(answer) = mail.guest_answer.as_mut().filter(|answer| answer.heard != Heard::Unknown) {
                self.introduce([&mut answer.guest]);
            }
        }
    }

    pub fn in_draft(&self, draft: &mut Draft) {
        let content = &mut draft.content;
        self.introduce(content.to.iter_mut().chain(&mut content.cc).chain(&mut content.bcc));
    }

    /// The sender of a mail for a model that reads it.
    pub fn wrote(&self, mail: &MailRow) -> String {
        let known = self.of(&mail.sender.address).filter(|_| !mail.doubts.iter().any(Doubt::is_grave));
        match known {
            Some(known) => format!("{} ({})", mail.sender.0, in_words(&known)),
            None => mail.sender.0.to_string(),
        }
    }

    /// Whoever a mail went to, for a model that reads it.
    pub fn in_words(&self, party: &Party) -> String {
        self.of(&party.address).map_or_else(|| party.to_string(), |known| format!("{party} ({})", in_words(&known)))
    }

    /// Finds people by what the person calls them as well, such as `from:mother`.
    pub fn look_up(&self, asked: &mut Asked, person: Option<Uuid>) {
        let Some(everybody) = &self.0 else { return };
        for wanted in asked.from.iter_mut().chain(&mut asked.to).chain(&mut asked.with) {
            wanted.addresses = everybody.called(&wanted.text);
        }
        let one = |person| Wanted { text: String::new(), not: false, addresses: everybody.addresses(person) };
        asked.with.extend(person.map(one));
    }
}

/// Who somebody is, for a model.
fn in_words(known: &Known) -> String {
    let who = if known.lives_here { "lives in the home" } else { "somebody the person knows" };
    match known.relation.is_empty() {
        true => format!("{}, {who}", known.name),
        false => format!("{}, the person's {}, {who}", known.name, known.relation),
    }
}

impl Mail {
    pub(crate) async fn who(&self, reader: Reader) -> Who {
        self.whom(Asking { user: reader.user, person: reader.person }).await
    }

    /// The same for what the hub does by itself. That only knows the account, so contacts that a group shares are not in it.
    pub(crate) async fn who_for(&self, user: Uuid) -> Who {
        self.whom(Asking { user, person: Uuid::nil() }).await
    }

    async fn whom(&self, me: Asking) -> Who {
        match self.0.setup.contacts.everybody(me).await {
            Ok(everybody) => Who(Some(everybody)),
            Err(error) => {
                tracing::warn!("The contacts could not be read for the mail: {error}");
                Who(None)
            }
        }
    }
}
