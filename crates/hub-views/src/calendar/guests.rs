//! The guests of an event: who may know that they come, and who gets an email about it.

use hub_protocol::{
    Audience,
    calendar::{Guest, Reply},
    contacts::Contact,
    mail::{Changed, EventGuest, GuestList, Mailbox, News, TellGuests},
};
use hub_words::listed;
use uuid::Uuid;

/// Those whom not everyone who can see the event can see.
pub fn hidden(guests: &[Guest], event: Audience) -> Vec<&Guest> {
    guests.iter().filter(|guest| !event.is_within(guest.audience)).collect()
}

/// The part of a name that stands in a title.
pub fn given_away<'a>(title: &str, name: &'a str) -> Option<&'a str> {
    let words = |text: &str| -> Vec<String> {
        text.to_lowercase().split(|c: char| !c.is_alphanumeric()).map(str::to_owned).collect()
    };
    let (title, all) = (words(title), words(name));
    let first = name.split_whitespace().next()?;
    match title.windows(all.len()).any(|part| part == all) {
        true => Some(name),
        false => title.contains(&first.to_lowercase()).then_some(first),
    }
}

/// Who is in an event, as short as it fits into a line.
pub fn in_short<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.collect();
    match names.len() {
        0..=2 => listed(&names),
        count => format!("{count} people"),
    }
}

/// What matters about an event for those who are invited to it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Shape {
    pub is_over: bool,
    pub has_meeting: bool,
    /// Somebody has changed what the guests know about it.
    pub is_changed: bool,
}

/// Everything that decides who gets an email once an event is saved.
#[derive(Clone, Copy)]
pub struct Inviting<'a> {
    pub guests: &'a [Guest],
    pub contacts: &'a [Contact],
    /// What the hub knows about them. Nothing without a mailbox, or for an event that is still to be saved.
    pub list: Option<&'a GuestList>,
    pub is_new: bool,
    /// None until the hub has said which ones there are.
    pub mailboxes: Option<&'a [Mailbox]>,
    pub shape: Shape,
    /// What the person says. Before that, only those hear of changes who were invited.
    pub is_on: Option<bool>,
    /// The one that they chose to send it from.
    pub mailbox: Option<Uuid>,
}

/// Who gets what, by their names.
#[derive(Debug, Default)]
struct Whom {
    /// With their addresses.
    invited_now: Vec<String>,
    /// They have an invitation.
    invited: Vec<String>,
    /// They have one too, but do not come any more.
    removed: Vec<String>,
    without_address: Vec<String>,
}

impl Whom {
    fn has_invited(&self) -> bool {
        !(self.invited.is_empty() && self.removed.is_empty())
    }
}

/// What the part of a form about inviting shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    Nothing,
    /// Only why it isn't possible.
    Only(String),
    Switch {
        label: &'static str,
        is_on: bool,
        /// Whether somebody can choose the mailbox.
        chooses_mailbox: bool,
        /// Who gets what, in full sentences.
        lines: Vec<String>,
    },
}

impl<'a> Inviting<'a> {
    fn known(&self) -> &'a [EventGuest] {
        self.list.map(|list| list.guests.as_slice()).unwrap_or_default()
    }

    fn whom(&self) -> Whom {
        let mut whom = Whom::default();
        for guest in self.guests {
            let known = self.known().iter().find(|one| one.contact == guest.contact);
            if known.is_some_and(|known| known.is_invited) {
                whom.invited.push(guest.name.clone());
                continue;
            }
            let contact = self.contacts.iter().find(|contact| contact.id == guest.contact);
            match contact.and_then(|contact| contact.ways.email()) {
                Some(address) => whom.invited_now.push(format!("{} ({address})", guest.name)),
                None => whom.without_address.push(guest.name.clone()),
            }
        }
        let is_removed = |one: &&EventGuest| one.is_invited && !self.guests.iter().any(|g| g.contact == one.contact);
        whom.removed = self.known().iter().filter(is_removed).map(|one| one.name.clone()).collect();
        whom
    }

    /// Whether the person can send anybody an email about this.
    fn is_possible(&self, whom: &Whom) -> bool {
        let is_theirs = self.list.is_none_or(|list| list.host.is_none() && (!list.is_over || self.is_new));
        let has_somebody = whom.has_invited() || !whom.invited_now.is_empty();
        is_theirs && has_somebody && self.has_mailbox() && !self.shape.is_over
    }

    fn has_mailbox(&self) -> bool {
        self.mailboxes.is_some_and(|all| !all.is_empty())
    }

    fn is_on(&self, whom: &Whom) -> bool {
        self.is_possible(whom) && self.is_on.unwrap_or(whom.has_invited())
    }

    /// Whether there is somebody to invite who has not got an invitation and does not get one now.
    pub fn can_invite(&self) -> bool {
        let is_waiting = |list: &GuestList| list.waiting().any(|(_, news)| news == News::Invite);
        self.list.is_some_and(is_waiting) && self.has_mailbox()
    }

    /// Whether emails go out once the event is saved.
    pub fn sends(&self) -> bool {
        let whom = self.whom();
        let has_news = !whom.invited_now.is_empty() || !whom.removed.is_empty();
        self.is_on(&whom) && (has_news || self.shape.is_changed && !whom.invited.is_empty())
    }

    /// What to do once the event is saved, or nothing. `words` are what the person adds to the emails.
    pub fn how(&self, words: &str) -> Option<TellGuests> {
        let whom = self.whom();
        if self.is_on(&whom) {
            let (mailbox, words) = (self.from().map(|from| from.id), words.trim().to_owned());
            return Some(TellGuests { mailbox, words, ..TellGuests::default() });
        }
        // Whoever turns it off has decided, so nobody has to ask again.
        let knows = self.is_possible(&whom) && whom.has_invited();
        knows.then(|| TellGuests { quietly: true, ..TellGuests::default() })
    }

    /// The mailbox where the emails come from. It stays the same for everybody who is invited to an event.
    pub fn from(&self) -> Option<&'a Mailbox> {
        let all = self.mailboxes?;
        let first = self.list.and_then(|list| list.mailbox).filter(|_| self.has_invited());
        let chosen = first.or(self.mailbox);
        chosen.and_then(|id| all.iter().find(|mailbox| mailbox.id == id)).or(all.first())
    }

    fn has_invited(&self) -> bool {
        self.known().iter().any(|guest| guest.is_invited)
    }

    pub fn offer(&self) -> Offer {
        let whom = self.whom();
        if self.shape.is_over || self.guests.is_empty() && whom.removed.is_empty() {
            return Offer::Nothing;
        }
        if let Some(host) = self.list.and_then(|list| list.host.as_ref()) {
            return Offer::Only(format!(
                "{host} sends the invitations to this event, so only they can invite guests by email."
            ));
        }
        if self.mailboxes.is_some_and(<[_]>::is_empty) {
            return Offer::Only("To invite guests by email, connect a mailbox in Mail.".into());
        }
        if !self.is_possible(&whom) {
            return Offer::Nothing;
        }
        let is_on = self.is_on(&whom);
        let has_choice = self.mailboxes.is_some_and(|all| all.len() > 1) && !self.has_invited();
        Offer::Switch {
            label: if whom.has_invited() { "Email guests about changes" } else { "Invite by email" },
            is_on,
            chooses_mailbox: is_on && has_choice,
            lines: self.explained(&whom, is_on),
        }
    }

    fn explained(&self, whom: &Whom, is_on: bool) -> Vec<String> {
        let mut lines = vec![];
        let Whom { invited_now, invited, removed, without_address } = whom;
        let one = |names: &[String], one: &'static str, more: &'static str| if names.len() == 1 { one } else { more };
        if !is_on {
            if whom.has_invited() {
                let all = [invited.as_slice(), removed].concat();
                lines.push(format!("{} won't get an email about what you change now.", listed(&all)));
            }
            return lines;
        }
        if let Some(from) = self.from().filter(|_| !invited_now.is_empty()) {
            let link = if self.shape.has_meeting { "video meeting link, " } else { "" };
            lines.push(format!(
                "{} {} an invitation from {} with the title, time, location, {link}notes and guest list. They can accept \
                 or decline in their own calendar app, and you'll see their {} here.",
                listed(invited_now),
                one(invited_now, "gets", "get"),
                from.address,
                one(invited_now, "reply", "replies"),
            ));
        }
        if !invited.is_empty() {
            let gets = one(invited, "gets", "get");
            let update = "an update if you change the title, time, location or notes";
            lines.push(format!("{} {gets} {update}.", listed(invited)));
        }
        if !removed.is_empty() {
            let gets = one(removed, "gets", "get");
            lines.push(format!("{} {gets} an email saying they're no longer invited.", listed(removed)));
        }
        if !without_address.is_empty() {
            lines.push(format!(
                "{} {} no email address in your contacts, so they won't get an invitation.",
                listed(without_address),
                one(without_address, "has", "have"),
            ));
        }
        lines
    }
}

/// What the app says while the emails can still be stopped.
pub fn on_their_way(guests: &[EventGuest]) -> Option<String> {
    let mut names: Vec<&str> = vec![];
    for guest in guests {
        if !names.contains(&guest.name.as_str()) {
            names.push(&guest.name);
        }
    }
    let are_all = |news: News| guests.iter().all(|guest| guest.news == Some(news));
    let what = match names.len() {
        0 => return None,
        1 if are_all(News::Invite) => "an invitation",
        1 if are_all(News::Cancel) => "a cancellation",
        1 => "an update",
        _ if are_all(News::Invite) => "invitations",
        _ if are_all(News::Cancel) => "cancellations",
        _ => "updates",
    };
    Some(format!("Sending {what} to {}…", listed(&names)))
}

/// A question about those who know something that is wrong now, and the button that tells them.
pub fn what_they_miss(lists: &[GuestList], title: &str) -> Option<(&'static str, String, &'static str)> {
    let (names, is_cancelled) = outdated(lists)?;
    let is_one = names.len() == 1;
    let was = if is_one { "was" } else { "were" };
    let who = listed(&names);
    Some(if is_cancelled {
        let expect = if is_one { "expects" } else { "expect" };
        (
            "Send cancellation?",
            format!("{who} {was} invited by email and still {expect} “{title}”."),
            "Send cancellation",
        )
    } else {
        let miss = not_known(lists, is_one);
        ("Send update?", format!("{who} {was} invited by email and {miss} yet."), "Send update")
    })
}

/// Who they are, and whether all of them have to hear that nothing comes of it.
pub fn outdated(lists: &[GuestList]) -> Option<(Vec<&str>, bool)> {
    let (mut names, mut is_cancelled) = (vec![], true);
    for (guest, news) in lists.iter().flat_map(GuestList::waiting).filter(|(_, news)| *news != News::Invite) {
        is_cancelled &= news == News::Cancel;
        if !names.contains(&guest.name.as_str()) {
            names.push(guest.name.as_str());
        }
    }
    (!names.is_empty()).then_some((names, is_cancelled))
}

/// Such as `doesn't know the new time`.
pub fn not_known(lists: &[GuestList], is_one: bool) -> String {
    let is_moved = lists.iter().any(|list| list.changed.contains(&Changed::Time));
    let what = if is_moved { "the new time" } else { "about the changes" };
    format!("{} know {what}", if is_one { "doesn't" } else { "don't" })
}

/// Whether somebody comes, for beside their name.
pub fn said(reply: Reply) -> &'static str {
    match reply {
        Reply::Yes => "Coming",
        Reply::Maybe => "Might come",
        Reply::No => "Can't come",
        Reply::Waiting => "No reply yet",
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::mail::Party;

    use super::*;

    fn guest(name: &str, news: Option<News>) -> EventGuest {
        EventGuest {
            contact: Uuid::now_v7(),
            name: name.into(),
            party: Some(Party::new(name, format!("{name}@friends.example"))),
            is_invited: news != Some(News::Invite),
            answer: None,
            words: String::new(),
            news,
            is_on_its_way: false,
        }
    }

    #[test]
    fn a_title_can_give_somebody_away() {
        assert_eq!(given_away("Lunch with Maja", "Maja Strand"), Some("Maja"));
        assert_eq!(given_away("Maja Strand's party", "Maja Strand"), Some("Maja Strand"));
        assert_eq!(given_away("Annual meeting", "Ann Lee"), None);
        assert_eq!(given_away("Lunch", ""), None);
    }

    #[test]
    fn only_those_whom_others_do_not_see_are_hidden() {
        let circle = Audience::Circle(Uuid::from_u128(1));
        let one = |name: &str, audience| Guest::new(Uuid::from_u128(2), name, audience);
        let all = [one("Kari", Audience::Home), one("Maja", Audience::Private), one("Per", circle)];
        let names = |event| hidden(&all, event).iter().map(|guest| guest.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(Audience::Home), ["Maja", "Per"]);
        assert_eq!(names(circle), ["Maja"]);
        assert!(names(Audience::Private).is_empty());
    }

    #[test]
    fn names_as_people_write_them() {
        assert_eq!(in_short(["Kari", "Ola"].into_iter()), "Kari and Ola");
        assert_eq!(in_short(["Kari", "Ola", "Per"].into_iter()), "3 people");
    }

    #[test]
    fn it_says_what_is_on_its_way() {
        let (kari, erik) = (guest("Kari", Some(News::Invite)), guest("Erik", Some(News::Invite)));
        assert_eq!(on_their_way(&[]), None);
        assert_eq!(on_their_way(std::slice::from_ref(&kari)).unwrap(), "Sending an invitation to Kari…");
        assert_eq!(on_their_way(&[kari.clone(), erik]).unwrap(), "Sending invitations to Kari and Erik…");
        let mixed = [kari, guest("Per", Some(News::Update))];
        assert_eq!(on_their_way(&mixed).unwrap(), "Sending updates to Kari and Per…");
        assert_eq!(on_their_way(&[guest("Per", Some(News::Cancel))]).unwrap(), "Sending a cancellation to Per…");
    }

    #[test]
    fn it_asks_only_about_those_who_know_something_wrong() {
        let list = |guests, changed| GuestList { guests, changed, ..GuestList::default() };
        let fine = list(vec![guest("Kari", None), guest("Erik", Some(News::Invite))], vec![]);
        assert_eq!(what_they_miss(&[fine.clone()], "Dinner"), None);
        let moved = list(vec![guest("Kari", Some(News::Update))], vec![Changed::Time]);
        let (_, words, yes) = what_they_miss(&[fine, moved], "Dinner").unwrap();
        assert_eq!(
            (words.as_str(), yes),
            ("Kari was invited by email and doesn't know the new time yet.", "Send update")
        );
        let gone = list(vec![guest("Kari", Some(News::Cancel)), guest("Per", Some(News::Cancel))], vec![]);
        let (_, words, yes) = what_they_miss(&[gone], "Dinner").unwrap();
        assert_eq!(
            (words.as_str(), yes),
            ("Kari and Per were invited by email and still expect “Dinner”.", "Send cancellation")
        );
    }
}
