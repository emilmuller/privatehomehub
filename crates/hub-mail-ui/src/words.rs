use gpui_kit::SharedString;
use hub_client::protocol::mail::{Change, Doubt, Fits, FolderRole, Kind, Mail, Party, Place};
use hub_ui::Icon;

use crate::when;

pub const KINDS: [Kind; 3] = [Kind::ForYou, Kind::Updates, Kind::News];

pub fn subject(subject: &str) -> SharedString {
    if subject.trim().is_empty() { "(No subject)".into() } else { subject.trim().to_owned().into() }
}

/// Only the first name, where there is little room and it is clear who is meant.
pub fn first_name(party: &Party) -> &str {
    let name = party.called();
    // Nobody is called "The", and companies have names of several words.
    let is_person = name.split_whitespace().count() == 2 && !name.contains('@');
    if is_person { name.split_whitespace().next().unwrap_or(name) } else { name }
}

pub fn is_mine(party: &Party, mine: &[String]) -> bool {
    mine.iter().any(|address| address.eq_ignore_ascii_case(&party.address))
}

/// Who is in a conversation: the whole name if it is one, or the first names if there are more. `mine` are the
/// addresses of whoever looks at it.
pub fn people(people: &[Party], mine: &[String]) -> String {
    let (me, others): (Vec<&Party>, Vec<&Party>) = people.iter().partition(|party| is_mine(party, mine));
    match (others.as_slice(), me.is_empty()) {
        ([], _) => "You".into(),
        ([one], true) => one.called().to_owned(),
        (many, is_without_me) => {
            let mut names: Vec<&str> = Vec::new();
            for name in many.iter().map(|party| first_name(party)) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            if !is_without_me {
                names.push("you");
            }
            list(&names)
        }
    }
}

/// Who a mail went to, such as `to you, Mia and 2 others`.
pub fn receivers(to: &[Party], cc: &[Party], mine: &[String]) -> String {
    const SHOWN: usize = 3;
    let all: Vec<&Party> = to.iter().chain(cc).collect();
    let mut names: Vec<&str> = all.iter().filter(|party| is_mine(party, mine)).take(1).map(|_| "you").collect();
    names.extend(all.iter().filter(|party| !is_mine(party, mine)).map(|party| first_name(party)));
    if names.is_empty() {
        return String::new();
    }
    let more = names.len().saturating_sub(SHOWN);
    let others = format!("{more} others");
    if more > 1 {
        names.truncate(SHOWN);
        names.push(&others);
    }
    format!("to {}", list(&names))
}

fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What somebody typed or pasted where receivers go: `Mia Berg <mia@example.com>, leo@example.com`. What cannot be an
/// address stays behind.
pub fn parties(text: &str) -> (Vec<Party>, String) {
    let mut found = Vec::new();
    let mut left = Vec::new();
    for part in text.split([',', ';', '\n']).map(str::trim).filter(|part| !part.is_empty()) {
        let (name, address) = match part.rsplit_once('<') {
            Some((name, address)) => (name.trim().trim_matches('"'), address.trim_end_matches('>').trim()),
            None => ("", part),
        };
        if is_address(address) {
            found.push(Party { name: name.to_owned(), address: address.to_owned() });
        } else {
            left.push(part);
        }
    }
    (found, left.join(", "))
}

fn is_address(text: &str) -> bool {
    let has_ends = text.split_once('@').is_some_and(|(name, home)| !name.is_empty() && home.contains('.'));
    has_ends && !text.contains(char::is_whitespace) && !text.ends_with('.') && text.matches('@').count() == 1
}

pub fn place(place: Place) -> (&'static str, Icon) {
    match place {
        Place::Inbox(_) => ("Inbox", Icon::Named("mail")),
        Place::ToAnswer => ("Needs reply", Icon::Reply),
        Place::Flagged => ("Flagged", Icon::Named("flag-it")),
        Place::Snoozed => ("Snoozed", Icon::Clock),
        Place::Label(_) => ("Label", Icon::Named("tag")),
        Place::Sent => ("Sent", Icon::Send),
        Place::Archive => ("Archive", Icon::Archive),
        Place::Spam => ("Spam", Icon::Named("not-allowed")),
        Place::Trash => ("Trash", Icon::Delete),
        Place::Folder(_) => ("Folder", Icon::Folder),
        Place::Everywhere => ("All mail", Icon::Search),
    }
}

pub fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::ForYou => "Personal",
        Kind::Updates => "Updates",
        Kind::News => "Newsletters",
    }
}

/// Says that there is nothing, in a way that fits where that is.
pub fn nothing(place: Place) -> (&'static str, &'static str) {
    match place {
        Place::Inbox(Some(Kind::Updates)) => ("No updates", "Receipts, deliveries and notifications."),
        Place::Inbox(Some(Kind::News)) => ("No newsletters", "Newsletters and promotions."),
        Place::Inbox(_) => ("All caught up", "No new mail."),
        Place::ToAnswer => ("No emails need a reply", "Emails that need a reply show up here."),
        Place::Flagged => ("No flagged emails", "Flag emails to find them here."),
        Place::Snoozed => ("Nothing is snoozed", "Snoozed emails come back to the inbox at the time you choose."),
        Place::Label(_) => ("No emails with this label", "Drag emails here, or press L to label them."),
        Place::Sent => ("No sent emails", ""),
        Place::Archive => ("The archive is empty", "Archived emails show up here."),
        Place::Spam => ("No spam", ""),
        Place::Trash => ("The trash is empty", ""),
        Place::Folder(_) => ("This folder is empty", ""),
        Place::Everywhere => ("No results", "Try fewer or different words."),
    }
}

/// What happened, in the line that offers to take it back.
pub fn done(change: Change, count: usize) -> Option<String> {
    let what = |one: &str| if count == 1 { one.to_owned() } else { format!("{one}: {count} conversations") };
    match change {
        Change::Move(FolderRole::Archive) => Some(what("Archived")),
        Change::Move(FolderRole::Trash) => Some(what("Moved to trash")),
        Change::Move(FolderRole::Spam) => Some(what("Marked as spam")),
        Change::Move(FolderRole::Inbox) => Some(what("Moved to inbox")),
        Change::Move(_) | Change::MoveTo(_) => Some(what("Moved")),
        Change::Sort(to) => Some(format!("New mail from this sender will show up in “{}”", kind(to))),
        Change::Snooze(Some(until)) => Some(format!("{} until {}", what("Snoozed"), when::said_of(until))),
        Change::Snooze(None) => Some(what("Unsnoozed")),
        Change::Mute(true) => Some(what("Muted")),
        Change::Mute(false) => Some(what("Unmuted")),
        Change::Vouch(true) => Some(what("Marked as safe")),
        Change::Read(_) | Change::Flag(_) | Change::ToAnswer(_) | Change::Vouch(false) | Change::Label { .. } => None,
    }
}

/// What speaks against a mail: a title, and what to do about it.
pub fn warning(mail: &Mail) -> Option<(String, String)> {
    let name = mail.from.called();
    // A title, what is wrong, and what to do about it.
    let one = |doubt: &Doubt| match doubt {
        Doubt::Scam => (
            "This looks like a scam".into(),
            "It seems to be after your money, passwords or personal information.".into(),
            "Don't pay, sign in or open anything.",
        ),
        Doubt::Forged { site } => (
            format!("This may not be from {site}"),
            format!("Your email provider couldn't confirm that it was sent from {site}."),
            "Be careful with links and files.",
        ),
        Doubt::LooksLike { site, known } => (
            format!("This isn't from {known}"),
            format!("It was sent from {site}, not {known}."),
            "Don't sign in or pay.",
        ),
        Doubt::OtherName { shown } => (
            format!("This isn't from {shown}"),
            format!("It was sent from {}, not {shown}.", mail.from.address),
            "Don't sign in or pay.",
        ),
        Doubt::NewAddress { known } => (
            format!("New address for {name}"),
            format!("{name} usually writes from {known}."),
            "If you didn't expect this, check with them another way.",
        ),
    };
    let all: Vec<_> = mail.doubts.iter().map(one).collect();
    // The worst comes first, and has the advice that counts.
    let (title, _, advice) = all.first()?.clone();
    let facts: Vec<_> = all.into_iter().map(|(_, fact, _)| fact).collect();
    Some((title, format!("{} {advice}", facts.join(" "))))
}

/// The same for a label.
pub fn labeled(name: &str, on: bool, count: usize) -> String {
    let what = if on { format!("Labeled “{name}”") } else { format!("Removed “{name}”") };
    if count == 1 { what } else { format!("{what}: {count} conversations") }
}

/// Which mail a rule is for, such as `from @shop.example, subject contains “sale”`.
pub fn fitting(fits: &Fits) -> String {
    let any = |all: &[String]| match all {
        [first @ .., last] if !first.is_empty() => format!("{} or {last}", first.join(", ")),
        all => all.join(", "),
    };
    let quoted = |all: &[String]| any(&all.iter().map(|one| format!("“{one}”")).collect::<Vec<_>>());
    let mut parts = vec![];
    if !fits.from.is_empty() {
        parts.push(format!("from {}", any(&fits.from)));
    }
    if fits.from_stranger == Some(true) {
        parts.push("from someone new".into());
    }
    if !fits.to.is_empty() {
        parts.push(format!("to {}", any(&fits.to)));
    }
    if !fits.subject.is_empty() {
        parts.push(format!("subject contains {}", quoted(&fits.subject)));
    }
    if !fits.words.is_empty() {
        parts.push(format!("contains {}", quoted(&fits.words)));
    }
    match fits.has_files {
        Some(true) => parts.push("has attachments".into()),
        Some(false) => parts.push("has no attachments".into()),
        None => {}
    }
    if !fits.about.trim().is_empty() {
        parts.push(format!("is about “{}”", fits.about.trim()));
    }
    parts.join(", ")
}

/// Whether a conversation leaves the place it is seen in when somebody does this.
pub fn leaves(place: Place, change: Change) -> bool {
    match (place, change) {
        (Place::Everywhere, Change::Move(to)) => matches!(to, FolderRole::Spam | FolderRole::Trash),
        (Place::Archive, Change::Move(to)) => to != FolderRole::Archive,
        (Place::Spam, Change::Move(to)) => to != FolderRole::Spam,
        (Place::Trash, Change::Move(to)) => to != FolderRole::Trash,
        (Place::Inbox(_), Change::Move(to)) => to != FolderRole::Inbox,
        (Place::Snoozed, Change::Move(_) | Change::MoveTo(_) | Change::Snooze(None) | Change::Mute(true)) => true,
        (Place::Inbox(_) | Place::ToAnswer, Change::Snooze(until)) => until.is_some(),
        (Place::Inbox(_) | Place::ToAnswer, Change::Mute(on)) => on,
        (Place::Label(here), Change::Label { label, on }) => here == label && !on,
        (Place::Flagged | Place::ToAnswer | Place::Sent | Place::Label(_), Change::Move(to)) => {
            matches!(to, FolderRole::Spam | FolderRole::Trash)
        }
        (Place::Folder(_), Change::Move(_)) => true,
        (Place::Folder(here), Change::MoveTo(to)) => here != to,
        (Place::Inbox(_) | Place::Archive | Place::Spam | Place::Trash, Change::MoveTo(_)) => true,
        (Place::Inbox(Some(here)), Change::Sort(to)) => here != to,
        (Place::Flagged, Change::Flag(on)) | (Place::ToAnswer, Change::ToAnswer(on)) => !on,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn party(name: &str, address: &str) -> Party {
        Party { name: name.into(), address: address.into() }
    }

    #[test]
    fn people_are_called_the_way_others_call_them() {
        let mine = ["kim@example.com".to_owned()];
        let (kim, mia) = (party("Kim Berg", "Kim@example.com"), party("Mia Holm", "mia@example.com"));
        let school = party("Hill Road School", "office@school.example");
        assert_eq!(people(std::slice::from_ref(&mia), &mine), "Mia Holm");
        assert_eq!(people(&[kim.clone(), mia.clone()], &mine), "Mia and you");
        assert_eq!(people(&[school.clone(), mia.clone()], &mine), "Hill Road School and Mia");
        assert_eq!(people(std::slice::from_ref(&kim), &mine), "You");
        assert_eq!(
            receivers(&[mia.clone(), kim.clone()], &[school.clone()], &mine),
            "to you, Mia and Hill Road School"
        );
        let many: Vec<_> = (0..6).map(|at| party("", &format!("p{at}@example.com"))).collect();
        assert_eq!(receivers(&many, &[], &mine), "to p0@example.com, p1@example.com, p2@example.com and 3 others");
    }

    #[test]
    fn addresses_can_be_typed_and_pasted() {
        let (found, left) = parties("Mia Berg <mia@example.com>; leo@example.com, grandma");
        assert_eq!(found, [party("Mia Berg", "mia@example.com"), party("", "leo@example.com")]);
        assert_eq!(left, "grandma");
        assert!(parties("mia@home").0.is_empty() && parties("a b@example.com").0.is_empty());
    }

    #[test]
    fn rules_read_like_sentences() {
        let fits = Fits {
            from: vec!["kari@x.example".into(), "@shop.example".into()],
            subject: vec!["sale".into()],
            has_files: Some(true),
            ..Fits::default()
        };
        assert_eq!(fitting(&fits), "from kari@x.example or @shop.example, subject contains “sale”, has attachments");
        let about = Fits { about: "invitations for the kids".into(), ..Fits::default() };
        assert_eq!(fitting(&about), "is about “invitations for the kids”");
    }

    #[test]
    fn what_is_done_with_leaves_the_place_it_was_in() {
        let inbox = Place::Inbox(Some(Kind::ForYou));
        assert!(leaves(inbox, Change::Move(FolderRole::Archive)) && leaves(inbox, Change::Sort(Kind::News)));
        assert!(!leaves(inbox, Change::Read(true)) && !leaves(Place::ToAnswer, Change::Move(FolderRole::Archive)));
        let label = Uuid::from_u128(1);
        assert!(leaves(Place::Label(label), Change::Label { label, on: false }));
        assert!(!leaves(Place::Label(label), Change::Label { label: Uuid::nil(), on: false }));
        assert!(leaves(Place::Snoozed, Change::Snooze(None)) && !leaves(inbox, Change::Snooze(None)));
        assert!(leaves(Place::ToAnswer, Change::ToAnswer(false)) && !leaves(Place::Everywhere, Change::Flag(false)));
    }
}
