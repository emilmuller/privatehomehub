//! What the lines of a list say, and those of the overview.

use std::collections::HashSet;

use hub_protocol::mail::{Doubt, Draft, Mail, OverviewLine, Reminder, ToDo};
use hub_words::many;
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::calendar::day;

pub fn subject(subject: &str) -> String {
    if subject.trim().is_empty() { "(No subject)".into() } else { subject.trim().to_owned() }
}

/// An email in the middle of a sentence, or at its beginning, such as `“Boat”`.
pub fn named(draft: &Draft) -> String {
    match (draft.content.subject.trim(), draft.content.to.first()) {
        ("", None) => "Your email".into(),
        ("", Some(to)) => format!("Your email to {}", to.called()),
        (subject, _) => format!("“{subject}”"),
    }
}

/// How much something that has a last day presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Late,
    Soon,
    Later,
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

/// When somebody has sent something, such as `Sent yesterday`.
pub fn sent(reminder: &Reminder, now: &ZonedDateTime) -> String {
    let today = now.date();
    let day = reminder.sent_at.to_zoned_datetime(now.time_zone().clone()).date();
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

/// What the service of the mailbox says about where a mail came from.
pub fn checked(is_proven: Option<bool>, address: &str) -> String {
    let site = address.rsplit_once('@').map_or(address, |(_, site)| site);
    match is_proven {
        Some(true) => format!("Your email provider confirmed that this was sent from {site}."),
        Some(false) => format!("Your email provider couldn't confirm that this was sent from {site}."),
        None => format!("Your email provider doesn't say whether this was really sent from {site}."),
    }
}

/// The lines as they are now, and in between those that just went.
pub fn with_closing(new: Vec<OverviewLine>, old: &[OverviewLine]) -> (Vec<OverviewLine>, HashSet<Uuid>) {
    let stay: HashSet<Uuid> = new.iter().map(|one| one.line.id).collect();
    let mut lines = new;
    let mut closing = HashSet::new();
    for (index, one) in old.iter().enumerate().filter(|(_, one)| !stay.contains(&one.line.id)) {
        lines.insert(index.min(lines.len()), one.clone());
        closing.insert(one.line.id);
    }
    (lines, closing)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_overview_begins_with_what_matters_most() {
        assert_eq!(overview(3, 1), ("3 things to do".into(), "1 new email.".into()));
        assert_eq!(overview(1, 0), ("1 thing to do".into(), "No new mail.".into()));
        assert_eq!(overview(0, 2), ("2 new emails".into(), "Nothing left to do.".into()));
        assert_eq!(overview(0, 0).0, "You're all caught up");
    }

    fn line(id: u128) -> OverviewLine {
        let line = serde_json::json!({
            "id": Uuid::from_u128(id), "mailbox": Uuid::nil(), "subject": "", "beginning": "", "people": [],
            "at": "2027-01-12T10:00:00Z", "mails": 1, "unread": true, "flagged": false, "is_answered": false,
            "to_answer": true, "has_files": false, "kind": "for_you", "to_remember": false,
        });
        OverviewLine { line: serde_json::from_value(line).unwrap(), replies: vec![], invitation: None }
    }

    #[test]
    fn what_goes_closes_where_it_was() {
        let (lines, closing) = with_closing(vec![line(1), line(3), line(4)], &[line(1), line(2), line(3)]);
        assert_eq!(lines.iter().map(|one| one.line.id.as_u128()).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(closing, HashSet::from([Uuid::from_u128(2)]));
    }
}
