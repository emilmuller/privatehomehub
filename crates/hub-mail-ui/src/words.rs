use gpui_kit::{Hsla, SharedString};
use hub_app::words::many;
use hub_calendar_ui::day;
use hub_client::protocol::mail::{
    Answer, Change, Doubt, Draft, Fits, FolderRole, Guest, Kind, Mail, Mailbox, Party, Place, Reminder, ToDo,
};
use hub_ui::{Colors, Icon};
use jiff::{civil::Date, tz::TimeZone};

use crate::when;

/// Services, by their ids in `hub-accounts`.
const GOOGLE: &str = "google";
const OTHER: &str = "other";

pub const KINDS: [Kind; 3] = [Kind::ForYou, Kind::Updates, Kind::News];

pub fn subject(subject: &str) -> SharedString {
    if subject.trim().is_empty() { "(No subject)".into() } else { subject.trim().to_owned().into() }
}

/// An email in the middle of a sentence, or at its beginning, such as `“Boat”`.
pub fn named(draft: &Draft) -> String {
    match (draft.content.subject.trim(), draft.content.to.first()) {
        ("", None) => "Your email".into(),
        ("", Some(to)) => format!("Your email to {}", to.called()),
        (subject, _) => format!("“{subject}”"),
    }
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

/// Who else is invited, and what they said, such as `3 guests: 2 yes and 1 maybe`.
pub fn guests(guests: &[Guest]) -> String {
    let all = many(guests.len(), "guest", "guests");
    let said = Answer::ALL.map(|answer| (guests.iter().filter(|guest| guest.answer == Some(answer)).count(), answer));
    let said: Vec<String> = said
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, answer)| format!("{count} {}", answer.name().to_lowercase()))
        .collect();
    let said: Vec<&str> = said.iter().map(String::as_str).collect();
    if said.is_empty() { all } else { format!("{all}: {}", list(&said)) }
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

/// How much something that has a last day presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Late,
    Soon,
    Later,
}

impl Urgency {
    pub fn color(self, colors: &Colors) -> Hsla {
        match self {
            Self::Late => colors.critical,
            Self::Soon => colors.waiting_text,
            Self::Later => colors.text_secondary,
        }
    }
}

/// By when somebody has to do something.
pub fn due(due: Date, today: Date) -> (String, Urgency) {
    match (due - today).get_days() {
        ..=-1 => ("Overdue".into(), Urgency::Late),
        0 => ("Due today".into(), Urgency::Soon),
        1 => ("Due tomorrow".into(), Urgency::Soon),
        days => {
            let urgency = if days < 4 { Urgency::Soon } else { Urgency::Later };
            (format!("Due {}", day(due, today)), urgency)
        }
    }
}

/// What it means that something to do stands with a conversation, and what a tick does. `finder` is the assistant at the
/// beginning of a sentence.
pub fn about_to_do(to_do: &ToDo, finder: &str, today: Date) -> String {
    let is_listed = to_do.task.is_some();
    if to_do.is_done {
        let place = if is_listed { "Marked as done here and in To-do." } else { "Marked as done." };
        return format!("{place} Uncheck it if there's still something to do.");
    }
    if !is_listed {
        return format!("{finder} found this in the email.");
    }
    let listed = format!("{finder} found this in the email and added it to your tasks in To-do. Only you can see it.");
    // To-do says so on the last day before, see `to_do.js` of `hub-screens`.
    match to_do.due {
        Some(due) if (due - today).get_days() > 1 => format!("{listed} You'll get a reminder the day before it's due."),
        _ => listed,
    }
}

/// The title over what there is to do and what is new, and the line below it.
pub fn overview(to_do: usize, new: usize) -> (String, String) {
    let new_mail = match new {
        0 => "No new mail".to_owned(),
        _ => many(new, "new email", "new emails"),
    };
    match (to_do, new) {
        (0, 0) => ("You're all caught up".into(), "No new mail, and nothing left to do.".into()),
        (0, _) => (new_mail, "Nothing left to do.".into()),
        _ => (many(to_do, "thing to do", "things to do"), format!("{new_mail}.")),
    }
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
            found.push(Party::new(name, address));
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
        Place::Inbox(_) => ("Inbox", crate::INBOX),
        Place::ToAnswer => ("Needs reply", Icon::Reply),
        Place::ToDo => ("To do", Icon::Check),
        Place::Flagged => ("Flagged", Icon::Named("flag-it")),
        Place::Snoozed => ("Snoozed", Icon::Clock),
        Place::Awaiting => ("Awaiting reply", Icon::Bell),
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
        Place::ToDo => ("Nothing to do", "Emails that ask you to do something show up here."),
        Place::Flagged => ("No flagged emails", "Flag emails to find them here."),
        Place::Snoozed => ("No snoozed emails", "Snoozed emails come back to the inbox at the time you choose."),
        Place::Awaiting => ("Not waiting for replies", "Emails with a reminder show up here until someone replies."),
        Place::Label(_) => ("No emails with this label", "Drag emails here, or press L to label them."),
        Place::Sent => ("No sent emails", ""),
        Place::Archive => ("The archive is empty", "Archived emails show up here."),
        Place::Spam => ("No spam", ""),
        Place::Trash => ("The trash is empty", ""),
        Place::Folder(_) => ("This folder is empty", ""),
        Place::Everywhere => ("No results", "Try fewer or different words."),
    }
}

/// Where else the mail of a mailbox is, by the name that people know.
pub fn service(mailbox: &Mailbox) -> &str {
    match mailbox.service.id.as_str() {
        GOOGLE => "Gmail",
        OTHER => "your email provider",
        _ => &mailbox.service.name,
    }
}

/// How long mail stays in the trash or among the spam. What other services do is up to them and changes.
pub fn stays<'a>(role: FolderRole, mailboxes: impl Iterator<Item = &'a Mailbox>) -> &'static str {
    let mut mailboxes = mailboxes.peekable();
    let is_gmail = mailboxes.peek().is_some() && mailboxes.all(|mailbox| mailbox.service.id == GOOGLE);
    match (is_gmail, role) {
        (true, _) => "Gmail deletes emails after 30 days here.",
        (false, FolderRole::Spam) => "Spam stays here until you or your email provider deletes it.",
        (false, _) => "Emails stay here until you or your email provider deletes them.",
    }
}

/// What it means to delete mail permanently. `what` begins the sentence, and `from` has the services.
pub fn erases(what: &str, from: &[String]) -> String {
    let from = match from {
        [] => "your email provider".to_owned(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    };
    format!(
        "{what} deleted from the hub and from {from}. You can't undo this. Older backups of the hub can keep a copy for \
         up to a year."
    )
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
        Change::Snooze(Some(until)) => Some(format!("{} until {}", what("Snoozed"), when::until(until))),
        Change::Snooze(None) => Some(what("Unsnoozed")),
        Change::Remind(Some(at)) => Some(format!("{} for {}", what("Reminder set"), when::until(at))),
        Change::Remind(None) => Some(what("Reminder removed")),
        Change::Mute(true) => Some(what("Muted")),
        Change::Mute(false) => Some(what("Unmuted")),
        Change::Vouch(true) => Some(what("Marked as safe")),
        Change::Done(true) => Some(what("Marked as done")),
        Change::NoToDo(true) => Some(what("To-do removed")),
        Change::Read(_)
        | Change::Flag(_)
        | Change::ToAnswer(_)
        | Change::Done(false)
        | Change::NoToDo(false)
        | Change::Vouch(false)
        | Change::Label { .. } => None,
    }
}

/// Adds what happens to so many tasks that these conversations have in To-do.
pub fn and_tasks(done: String, change: Change, tasks: usize) -> String {
    let what = if tasks == 1 { "The to-do".to_owned() } else { format!("{tasks} to-dos") };
    match change {
        _ if tasks == 0 => done,
        Change::Move(FolderRole::Archive) => {
            format!("{done}. {what} {} in To-do", if tasks == 1 { "stays" } else { "stay" })
        }
        Change::Move(FolderRole::Trash | FolderRole::Spam) => {
            format!("{done}. {what} {} removed too", if tasks == 1 { "was" } else { "were" })
        }
        _ => done,
    }
}

/// When somebody has sent something, such as `Sent yesterday`.
pub fn sent(reminder: &Reminder, today: Date) -> String {
    let day = TimeZone::system().to_datetime(reminder.sent_at).date();
    match (today - day).get_days() {
        0 => "Sent today".into(),
        1 => "Sent yesterday".into(),
        2..=6 => day.strftime("Sent on %A").to_string(),
        _ if day.year() == today.year() => day.strftime("Sent on %-d %B").to_string(),
        _ => day.strftime("Sent on %-d %B %Y").to_string(),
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
        (Place::Awaiting, Change::Remind(None) | Change::Mute(true)) => true,
        (Place::Inbox(_) | Place::ToAnswer | Place::ToDo, Change::Snooze(until)) => until.is_some(),
        (Place::Inbox(_) | Place::ToAnswer | Place::ToDo, Change::Mute(on)) => on,
        (Place::Label(here), Change::Label { label, on }) => here == label && !on,
        (
            Place::Flagged | Place::Awaiting | Place::ToAnswer | Place::ToDo | Place::Sent | Place::Label(_),
            Change::Move(to),
        ) => matches!(to, FolderRole::Spam | FolderRole::Trash),
        (Place::Folder(_), Change::Move(_)) => true,
        (Place::Folder(here), Change::MoveTo(to)) => here != to,
        (Place::Inbox(_) | Place::Archive | Place::Spam | Place::Trash, Change::MoveTo(_)) => true,
        (Place::Inbox(Some(here)), Change::Sort(to)) => here != to,
        (Place::Flagged, Change::Flag(on)) | (Place::ToAnswer, Change::ToAnswer(on)) => !on,
        (Place::ToAnswer | Place::ToDo, Change::Done(on) | Change::NoToDo(on)) => on,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn party(name: &str, address: &str) -> Party {
        Party::new(name, address)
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
    fn guests_are_counted_by_what_they_said() {
        let guest = |answer| Guest { party: party("Mia", "mia@example.com"), answer };
        let (yes, no) = (Some(Answer::Yes), Some(Answer::No));
        assert_eq!(guests(&[guest(None)]), "1 guest");
        assert_eq!(guests(&[guest(yes), guest(no), guest(None), guest(yes)]), "4 guests: 2 yes and 1 no");
    }

    #[test]
    fn what_is_due_soon_stands_out() {
        let today = jiff::civil::date(2027, 1, 12);
        let said = |days: i32| due(today.checked_add(jiff::Span::new().days(days)).unwrap(), today);
        assert_eq!(said(-3), ("Overdue".into(), Urgency::Late));
        assert_eq!(said(0), ("Due today".into(), Urgency::Soon));
        assert_eq!(said(1), ("Due tomorrow".into(), Urgency::Soon));
        assert_eq!(said(2), ("Due Thursday 14 January".into(), Urgency::Soon));
        assert_eq!(said(9), ("Due Thursday 21 January".into(), Urgency::Later));
    }

    #[test]
    fn a_to_do_says_where_it_is_listed_and_when_it_reminds() {
        let today = jiff::civil::date(2027, 1, 12);
        let said = |days: Option<i32>, is_done, task| {
            let due = days.map(|days| today.checked_add(jiff::Span::new().days(days)).unwrap());
            about_to_do(&ToDo { text: "Pay the bill".into(), due, is_done, task }, "The assistant", today)
        };
        let task = Some(Uuid::nil());
        assert!(said(None, false, task).ends_with("added it to your tasks in To-do. Only you can see it."));
        assert!(said(Some(4), false, task).ends_with("You'll get a reminder the day before it's due."));
        assert!(!said(Some(1), false, task).contains("reminder"), "that day has come");
        assert!(!said(Some(4), false, None).contains("To-do"), "it isn't there");
        assert!(said(Some(4), true, task).starts_with("Marked as done here and in To-do."));
    }

    #[test]
    fn whoever_moves_an_email_hears_what_becomes_of_the_task() {
        let said = |to, tasks| and_tasks("Archived".into(), Change::Move(to), tasks);
        assert_eq!(said(FolderRole::Archive, 0), "Archived");
        assert_eq!(said(FolderRole::Archive, 1), "Archived. The to-do stays in To-do");
        assert_eq!(said(FolderRole::Trash, 2), "Archived. 2 to-dos were removed too");
    }

    #[test]
    fn the_overview_begins_with_what_matters_most() {
        assert_eq!(overview(3, 1), ("3 things to do".into(), "1 new email.".into()));
        assert_eq!(overview(1, 0), ("1 thing to do".into(), "No new mail.".into()));
        assert_eq!(overview(0, 2), ("2 new emails".into(), "Nothing left to do.".into()));
        assert_eq!(overview(0, 0).0, "You're all caught up");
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
        assert!(leaves(Place::Awaiting, Change::Remind(None)) && !leaves(Place::Sent, Change::Remind(None)));
        assert!(leaves(Place::ToAnswer, Change::ToAnswer(false)) && !leaves(Place::Everywhere, Change::Flag(false)));
    }
}
