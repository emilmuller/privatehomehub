//! An invitation in a mail: who hears of an answer, and what the hub does with the calendar.

use hub_protocol::calendar::When;
use hub_protocol::mail::{Answer, DayPlan, GuestAnswer, Heard, Invitation, InvitationState, ReplyIdea, Told};
use jiff::tz::TimeZone;

use crate::calendar::here;

/// Whether there is still something to decide or to look forward to.
pub fn is_open(one: &Invitation) -> bool {
    matches!(one.state, InvitationState::Asks | InvitationState::Offers | InvitationState::Hosts)
}

/// Who it is from, for the line over its title.
pub fn from_said(one: &Invitation) -> Option<String> {
    let from = one.from.as_ref()?.called();
    Some(match one.state {
        InvitationState::Asks if one.was.is_some() => format!("{from} moved this event"),
        InvitationState::Asks | InvitationState::Outdated | InvitationState::Over => format!("Invitation from {from}"),
        InvitationState::Offers => format!("From {from}"),
        InvitationState::Cancelled => format!("From {from}"),
        InvitationState::Hosts => return None,
    })
}

/// Who gets the answer.
pub fn whom(one: &Invitation) -> String {
    one.from.as_ref().map_or("the organizer", |from| from.called()).to_owned()
}

/// Who hears of an answer and what the hub does with the calendar, so that nobody has to guess. Then what it has done.
pub fn what_happens(one: &Invitation) -> String {
    let whom = whom(one);
    let is_kept = one.event.is_some();
    match one.state {
        InvitationState::Asks => match (one.answer, one.told) {
            (None, _) if one.was.is_some() && is_kept => {
                format!("Your calendar already shows the new time. {whom} gets your reply by email.")
            }
            (None, _) => format!("{whom} gets your reply by email. Yes and Maybe also add the event to your calendar."),
            (Some(Answer::No), Some(Told::Soon) | None) => format!("Sending your reply to {whom}…"),
            (Some(_), Some(Told::Soon) | None) => {
                format!("Sending your reply to {whom}. After that, the event is added to your calendar.")
            }
            (Some(_), Some(Told::Sent)) if is_kept => {
                format!("{whom} got your reply by email, and the event is in your calendar.")
            }
            (Some(_), Some(Told::Sent)) => format!("{whom} got your reply by email."),
            (Some(_), Some(Told::Elsewhere)) => "You already replied in another app.".into(),
        },
        InvitationState::Offers if is_kept => "Only you see this. No email was sent.".into(),
        InvitationState::Offers => "This only adds it to your calendar. No email is sent.".into(),
        InvitationState::Cancelled if is_kept => "This event was cancelled, but it's still in your calendar.".into(),
        InvitationState::Cancelled if matches!(one.answer, Some(Answer::Yes | Answer::Maybe)) => {
            "This event was cancelled and automatically removed from your calendar.".into()
        }
        InvitationState::Cancelled => "This event was cancelled.".into(),
        InvitationState::Hosts => "Replies are added to this event automatically when your guests answer.".into(),
        InvitationState::Outdated => "There's a newer email about this event.".into(),
        InvitationState::Over => "This event is over.".into(),
    }
}

/// What the hub has made of an answer.
pub fn what_it_did(one: &GuestAnswer) -> &'static str {
    match one.heard {
        Heard::Yes if one.suggests => {
            "The event stays as it is. If you move it, your guests can get an update with the new time."
        }
        Heard::Yes => "The guest list in your calendar was updated automatically.",
        Heard::Once => "This reply is only about this one day, so the reply to the whole series stays as it is.",
        Heard::Earlier => {
            "This reply is about the time before you moved the event, so it doesn't count for the new one."
        }
        Heard::Unknown => {
            "It's not certain that this comes from someone you invited, so the guest list in your calendar stays as it is."
        }
        Heard::Elsewhere => "You sent the invitation from another app, so this isn't added to your calendar here.",
    }
}

/// What the assistant is asked to write.
pub fn another_time(one: &Invitation) -> ReplyIdea {
    let title = &one.details.title;
    ReplyIdea {
        label: "Suggest another time".into(),
        says: format!(
            "Say that I can't come to “{title}” at that time, and suggest one or two other times that suit me."
        ),
        event: None,
        clash: None,
    }
}

/// What a guest has answered to an invitation of the person.
pub fn guest_said(one: &GuestAnswer) -> String {
    let who = one.guest.called();
    match one.answer {
        _ if one.suggests => format!("{who} suggested another time"),
        Some(Answer::Yes) => format!("{who} is coming"),
        Some(Answer::Maybe) => format!("{who} might come"),
        Some(Answer::No) | None => format!("{who} can't come"),
    }
}

/// What else they have that day, with the invitation itself among it, which is marked with true. Nothing if their
/// calendar does not say. All of it is on the clocks of `zone`, because whoever invites may live by others.
pub fn that_day(one: &Invitation, zone: &TimeZone) -> Option<Vec<(bool, DayPlan)>> {
    let itself = DayPlan { title: one.details.title.clone(), when: one.when.clone(), clashes: false };
    let here_too = |plan: &DayPlan| DayPlan { when: here(&plan.when, zone), ..plan.clone() };
    let plans = one.plans.as_ref()?.iter().map(|plan| (false, here_too(plan)));
    let mut day: Vec<(bool, DayPlan)> = plans.chain([(true, here_too(&itself))]).collect();
    // What takes the whole day stands above the hours. On the same hour, the invitation comes first.
    day.sort_by_key(|(is_itself, plan)| (matches!(plan.when, When::Times { .. }), plan.when.start(), !is_itself));
    Some(day)
}

#[cfg(test)]
mod tests {
    use hub_protocol::{calendar::EventDetails, mail::Party};
    use uuid::Uuid;

    use super::*;

    #[test]
    fn it_says_who_hears_what() {
        let when = serde_json::json!({ "type": "days", "first": "2027-01-12", "last": "2027-01-12" });
        let details = serde_json::json!({ "calendar": Uuid::nil(), "title": "The boat", "when": when });
        let details: EventDetails = serde_json::from_value(details).unwrap();
        let asks = Invitation {
            state: InvitationState::Asks,
            when: details.when.clone(),
            details,
            repeats: None,
            from: Some(Party::new("Kari Holm", "kari@holm.example")),
            guests: vec![],
            link: None,
            answer: None,
            told: None,
            event: None,
            was: None,
            plans: None,
            events: 1,
        };
        assert!(what_happens(&asks).starts_with("Kari Holm gets your reply by email."));
        let moved = Invitation { was: Some(asks.when.clone()), event: Some(Uuid::nil()), ..asks.clone() };
        assert!(what_happens(&moved).starts_with("Your calendar already shows the new time."));
        let sent = Invitation { answer: Some(Answer::Yes), told: Some(Told::Sent), ..moved };
        assert_eq!(what_happens(&sent), "Kari Holm got your reply by email, and the event is in your calendar.");
        // Whoever never said that they come has nothing in their calendar to lose.
        let cancelled = Invitation { state: InvitationState::Cancelled, ..asks };
        assert_eq!(what_happens(&cancelled), "This event was cancelled.");
        let gone = Invitation { answer: Some(Answer::Maybe), ..cancelled };
        assert!(what_happens(&gone).ends_with("automatically removed from your calendar."));
    }
}
