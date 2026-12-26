//! Mail that waits for an answer, what nobody has answered, what has to be done because of a mail by today or tomorrow,
//! invitations, and what could not be sent, in the overview of somebody's day. The AI has said so when it sorted the mail, so nobody is asked here.

use std::collections::HashMap;

use hub_live::To;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    calendar::When,
    mail::{
        self, AnswerInvitation, Change, ChangeThreads, Changed, Draft, DraftState, FindThreads, Invitation,
        InvitationState, MailAccess, News, Party, Place, Reminder, SendDraft, TellGuests, ThreadLine,
    },
    notices::{Does, NOTICES, Notice, Press, Pressed, Thing, ThingKind, Weight},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{Mail, Reader, inviting::Outdated};

/// More than this are one pile.
const MOST: usize = 3;
/// After so many days, whoever wrote does not count on an answer any more.
const PATIENCE: i64 = 14;

/// What the button settles, and what takes that back.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Deed {
    NeedsNoAnswer(Uuid),
    /// The person does not wait for an answer in this conversation any more. The reminder was for then.
    WaitsNoMore(Uuid, Timestamp),
    Done(Uuid),
    /// To the invitation in this mail.
    Say(Uuid, mail::Answer),
    /// A draft that could not be sent.
    SendAgain(Uuid),
    /// The guests of this event hear how it is now.
    TellGuests(Uuid),
    /// They need not know.
    LeaveGuests(Uuid),
}

/// How many days are left to do what there is to do, if that is not many. After a while, nobody has to hear of it any more.
fn days_left(line: &ThreadLine, asked: &Asked) -> Option<i32> {
    let to_do = line.to_do.as_ref().filter(|to_do| !to_do.is_done && !line.is_doubtful)?;
    let days = (to_do.due? - asked.zone.to_datetime(asked.now).date()).get_days();
    (-3..=1).contains(&days).then_some(days)
}

fn due(line: &ThreadLine, days: i32, mine: &[String]) -> Notice {
    let (when, said, weight) = match days {
        1 => ("tomorrow", "Due tomorrow", Weight::Matters),
        0 => ("today", "Due today", Weight::Urgent),
        _ => ("late", "Overdue", Weight::Matters),
    };
    Notice {
        // Whoever put it off yesterday should hear of it on the last day.
        id: format!("{}-{when}", line.id),
        kind: "due".into(),
        icon: "📌".into(),
        title: line.to_do.as_ref().map(|to_do| to_do.text.clone()).unwrap_or_default(),
        text: format!("{said}. From an email from {}", who(line, mine)),
        weight,
        presses: vec![press("Mark as done", &Deed::Done(line.id))],
        ..notice(line, mine)
    }
}

fn press(label: &str, deed: &Deed) -> Press {
    Press { label: label.into(), does: Does::Touch(serde_json::to_value(deed).unwrap_or_default()) }
}

/// Whoever wrote, and not the one who reads it.
fn who<'a>(line: &'a ThreadLine, mine: &[String]) -> &'a str {
    let is_mine = |party: &&Party| mine.iter().any(|own| own.eq_ignore_ascii_case(&party.address));
    line.people.iter().rfind(|party| !is_mine(party)).or(line.people.last()).map_or("Someone", Party::called)
}

fn notice(line: &ThreadLine, mine: &[String]) -> Notice {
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
        presses: vec![press("No reply needed", &Deed::NeedsNoAnswer(line.id))],
    }
}

/// Somebody has not answered the person, who had wanted to hear of that.
fn unanswered(line: &ThreadLine, reminder: &Reminder, mine: &[String], asked: &Asked) -> Notice {
    let mut others =
        line.people.iter().filter(|party| !mine.iter().any(|own| own.eq_ignore_ascii_case(&party.address)));
    let title = match (others.next(), others.next()) {
        (Some(one), None) => format!("{} hasn't replied", one.called()),
        _ => "No one has replied".into(),
    };
    let what = reminder.why.clone().unwrap_or_else(|| format!("“{}”", line.subject));
    let day = asked.day_of(reminder.sent_at);
    let sent = match (asked.day_of(asked.now) - day).get_days() {
        1 => "yesterday".into(),
        2..=6 => day.strftime("on %A").to_string(),
        _ => asked.on(day),
    };
    Notice {
        id: format!("unanswered-{}-{}", line.id, reminder.at.as_second()),
        kind: "unanswered".into(),
        icon: "⏳".into(),
        title,
        text: format!("{}. Sent {sent}", what.trim_end_matches('.')),
        presses: vec![press("No reply needed", &Deed::WaitsNoMore(line.id, reminder.at))],
        ..notice(line, mine)
    }
}

/// When something begins, if it is at a certain time.
fn begins(when: &When) -> Option<Timestamp> {
    let When::Times { start, time_zone, .. } = when else { return None };
    Some(start.in_tz(time_zone).ok()?.timestamp())
}

/// Such as `Thursday at 18:00`, or `Thursday` for a whole day.
fn at(when: &When, asked: &Asked) -> String {
    if let Some(moment) = begins(when) {
        return asked.at(moment);
    }
    let day = asked.on(when.start().date());
    let mut letters = day.strip_prefix("on ").unwrap_or(&day).chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

fn about_event(thread: Uuid, mail: Uuid, one: &Invitation, title: String, text: String) -> Notice {
    Notice {
        id: format!("invitation-{mail}"),
        kind: "invited".into(),
        icon: "📅".into(),
        title,
        text,
        weight: Weight::Note,
        at: begins(&one.when),
        people: vec![],
        private: true,
        about: Some(Thing::new(ThingKind::Mail, thread)),
        opens: None,
        presses: vec![],
    }
}

fn invited(thread: Uuid, mail: Uuid, one: &Invitation, asked: &Asked) -> Notice {
    let (event, from) = (&one.details.title, one.from.as_ref().map_or("Someone", Party::called));
    let title = match one.was {
        Some(_) => format!("{from} moved {event}. Can you still come?"),
        None => format!("{from} invited you to {event}"),
    };
    let when = at(&one.when, asked);
    let text = match one.clash() {
        Some(clash) => format!("{when}, at the same time as {clash}"),
        None => when,
    };
    let is_soon = one.when.start().date() <= asked.day_of(asked.hours_ahead(48));
    Notice {
        weight: if is_soon { Weight::Matters } else { Weight::Note },
        presses: mail::Answer::ALL.map(|answer| press(answer.name(), &Deed::Say(mail, answer))).into(),
        ..about_event(thread, mail, one, title, text)
    }
}

/// Something that the person had agreed to is not as it was.
fn changed(thread: Uuid, mail: Uuid, one: &Invitation, asked: &Asked) -> Notice {
    let event = &one.details.title;
    let (title, text) = match &one.was {
        _ if one.state == InvitationState::Cancelled => {
            (format!("{event} was cancelled"), format!("{}. It's no longer in your calendar", at(&one.when, asked)))
        }
        Some(was) => (format!("{event} was moved"), format!("{} instead of {}", at(&one.when, asked), at(was, asked))),
        None => (format!("{event} has changed"), at(&one.when, asked)),
    };
    Notice { kind: "changed".into(), weight: Weight::Matters, ..about_event(thread, mail, one, title, text) }
}

/// Whoever pressed "Send" thinks that it is out, and may not look at Mail again for a while.
fn not_sent(draft: &Draft) -> Option<Notice> {
    let DraftState::Failed { reason } = &draft.state else { return None };
    let content = &draft.content;
    let mut to = content.to.iter().chain(&content.cc).chain(&content.bcc);
    let who = to.next().map_or("Someone", Party::called);
    let others = if to.next().is_some() { " and others" } else { "" };
    let title = match content.subject.trim() {
        "" => format!("Your email to {who}{others} wasn't sent"),
        subject => format!("“{subject}” to {who}{others} wasn't sent"),
    };
    Some(Notice {
        // It matters anew when it fails again after somebody changed it.
        id: format!("not-sent-{}-{}", draft.id, draft.changed_at.as_second()),
        kind: "not-sent".into(),
        icon: "⚠️".into(),
        title,
        text: reason.clone(),
        weight: Weight::Urgent,
        at: None,
        people: vec![],
        private: true,
        about: Some(Thing::new(ThingKind::Draft, draft.id)),
        opens: None,
        presses: vec![press("Send again", &Deed::SendAgain(draft.id))],
    })
}

/// Such as `Kari, Erik and 2 others`.
fn names(all: &[&str]) -> String {
    match all {
        [] => "Someone".into(),
        [one] => (*one).to_owned(),
        [one, other] => format!("{one} and {other}"),
        [one, other, third] => format!("{one}, {other} and {third}"),
        [one, other, rest @ ..] => format!("{one}, {other} and {} others", rest.len()),
    }
}

/// Those who were invited to something know it differently, because it was changed somewhere else than in the app, or
/// because somebody closed that before they said what to do.
fn outdated((event, list): &Outdated, asked: &Asked) -> Notice {
    let (title, when) = (&list.title, &list.when);
    let told: Vec<_> = list.waiting().filter(|(_, news)| *news != News::Invite).collect();
    let who: Vec<&str> = told.iter().map(|(guest, _)| guest.name.as_str()).collect();
    let (who, is_one) = (names(&who), who.len() == 1);
    let is_update = told.iter().any(|(_, news)| *news == News::Update);
    let dont = if is_one { "doesn't" } else { "don't" };
    let (title, text, send) = match when {
        // It is still in the calendar, only without them.
        Some(_) if !is_update => {
            let text = "You removed them from the event. An email can cancel their invitation";
            (format!("{who} {dont} know they're no longer invited to {title}"), text.to_owned(), "Send cancellation")
        }
        Some(when) => {
            let is_moved = list.changed.contains(&Changed::Time);
            let text = match is_moved {
                true => format!("It's {} now", lower(&at(when, asked))),
                false => "Send an update so they know the latest details".into(),
            };
            let what = if is_moved { "the new time" } else { "about the changes" };
            (format!("{who} {dont} know {what} of {title}").replace("changes of", "changes to"), text, "Send update")
        }
        None => {
            let text = "It's no longer in your calendar. An email can tell them that it's cancelled";
            (
                format!("{who} still {} {title}", if is_one { "expects" } else { "expect" }),
                text.to_owned(),
                "Send cancellation",
            )
        }
    };
    Notice {
        id: format!("guests-{event}"),
        kind: "guests".into(),
        icon: "💌".into(),
        title,
        text,
        weight: Weight::Matters,
        at: when.as_ref().and_then(begins),
        people: vec![],
        private: true,
        about: when.as_ref().map(|_| Thing::new(ThingKind::Event, event)),
        opens: None,
        presses: vec![press(send, &Deed::TellGuests(*event)), press("Don't send", &Deed::LeaveGuests(*event))],
    }
}

/// Such as `on Thursday at 18:00` in the middle of a sentence.
fn lower(at: &str) -> String {
    match at.split(' ').next() {
        Some("Today" | "Tomorrow" | "Yesterday") => at[..1].to_lowercase() + &at[1..],
        _ => format!("on {at}"),
    }
}

/// The invitations in some conversations, each with its mail.
#[derive(Default)]
struct Invitations {
    /// Those that wait for an answer.
    waiting: HashMap<Uuid, (Uuid, Invitation)>,
    changed: HashMap<Uuid, (Uuid, Invitation)>,
}

/// `to_do` are those that somebody has to do something about, and `waiting` those that wait for an answer. Both have the
/// newest first, and a conversation can be in both.
fn notices(
    to_do: &[ThreadLine],
    waiting: &[ThreadLine],
    invitations: &Invitations,
    mine: &[String],
    asked: &Asked,
) -> Vec<Notice> {
    let pressing: Vec<_> = to_do.iter().filter_map(|line| Some((line, days_left(line, asked)?))).collect();
    let is_pressing = |line: &ThreadLine| pressing.iter().any(|(one, _)| one.id == line.id);
    let is_invited = |line: &ThreadLine| invitations.waiting.contains_key(&line.id);
    let waiting: Vec<ThreadLine> =
        waiting.iter().filter(|line| !is_pressing(line) && !is_invited(line)).cloned().collect();
    let mut notices: Vec<Notice> = pressing.iter().map(|(line, days)| due(line, *days, mine)).collect();
    let mut events: Vec<(jiff::civil::DateTime, Notice)> = vec![];
    for (thread, (mail, one)) in &invitations.waiting {
        events.push((one.when.start(), invited(*thread, *mail, one, asked)));
    }
    for (thread, (mail, one)) in &invitations.changed {
        events.push((one.when.start(), changed(*thread, *mail, one, asked)));
    }
    events.sort_by(|(one, a), (other, b)| (one, &a.id).cmp(&(other, &b.id)));
    notices.extend(events.into_iter().map(|(_, notice)| notice));
    let overdue: Vec<ThreadLine> = to_do.iter().filter(|line| !is_pressing(line)).cloned().collect();
    notices.extend(unanswered_ones(&overdue, mine, asked));
    notices.extend(waits(&waiting, mine, asked));
    notices
}

/// One notice instead of too many. `each` has one for every line.
fn pile(lines: &[&ThreadLine], each: Vec<Notice>, say: &str, whose: &str, mine: &[String]) -> Vec<Notice> {
    if each.len() <= MOST {
        return each;
    }
    let mut names: Vec<&str> = vec![];
    for name in lines.iter().map(|line| who(line, mine)) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let more = if names.len() > MOST { " and others" } else { "" };
    names.truncate(MOST);
    vec![Notice {
        id: format!("pile-{}", each[0].id),
        title: format!("{} emails {say}", each.len()),
        text: format!("{whose} {}{more}", names.join(", ")),
        presses: vec![],
        ..each[0].clone()
    }]
}

fn waits(lines: &[ThreadLine], mine: &[String], asked: &Asked) -> Vec<Notice> {
    let oldest = asked.hours_ahead(-24 * PATIENCE);
    let lines: Vec<&ThreadLine> = lines.iter().filter(|line| line.at > oldest).collect();
    let each = lines.iter().map(|line| notice(line, mine)).collect();
    pile(&lines, each, "need your reply", "From", mine)
}

fn unanswered_ones(lines: &[ThreadLine], mine: &[String], asked: &Asked) -> Vec<Notice> {
    let oldest = asked.hours_ahead(-24 * PATIENCE);
    let due = |line: &&ThreadLine| line.reminder.as_ref().is_some_and(|one| one.is_due && one.at > oldest);
    let lines: Vec<&ThreadLine> = lines.iter().filter(due).collect();
    let each = lines.iter().filter_map(|line| Some(unanswered(line, line.reminder.as_ref()?, mine, asked))).collect();
    pile(&lines, each, "have no reply yet", "To", mine)
}

impl Mail {
    /// Other mail waits for an answer than before.
    pub(crate) fn notices_changed(&self, user: Uuid) {
        self.0.setup.live.tell(To::User(user), NOTICES);
    }

    async fn settle(&self, asked: &Asked, deed: Deed, is_settled: bool) -> Result<(), String> {
        let (thread, change) = match deed {
            Deed::NeedsNoAnswer(thread) => (thread, Change::ToAnswer(!is_settled)),
            Deed::WaitsNoMore(thread, at) => (thread, Change::Remind((!is_settled).then_some(at))),
            Deed::Done(thread) => (thread, Change::Done(is_settled)),
            Deed::Say(mail, answer) => {
                let said = AnswerInvitation { answer, words: String::new() };
                let done = match is_settled {
                    true => self.answer_invitation(reader(asked), mail, said).await,
                    false => self.take_back_answer(reader(asked), mail).await,
                };
                return done.map(drop).map_err(|error| error.to_string());
            }
            Deed::SendAgain(draft) => {
                let done = async {
                    if !is_settled {
                        return self.stop_sending(reader(asked), draft).await;
                    }
                    let remind_at = self.draft(reader(asked), draft).await?.remind_at.filter(|at| *at > asked.now);
                    self.send(reader(asked), draft, SendDraft { remind_at, ..Default::default() }).await
                };
                let done = done.await;
                return done.map(drop).map_err(|error| error.to_string());
            }
            Deed::TellGuests(event) if !is_settled => {
                return self.stop_telling(reader(asked), event).await.map(drop).map_err(|error| error.to_string());
            }
            Deed::TellGuests(event) | Deed::LeaveGuests(event) => {
                let how = TellGuests { quietly: matches!(deed, Deed::LeaveGuests(_)), ..Default::default() };
                return self.tell_guests(reader(asked), event, how).await.map(drop).map_err(|error| error.to_string());
            }
        };
        let change = ChangeThreads { threads: vec![thread], change };
        self.change(reader(asked), &change).await.map_err(|error| error.to_string())
    }

    async fn events_to_notice(&self, asked: &Asked, waiting: &[ThreadLine]) -> crate::Result<Invitations> {
        let reader = reader(asked);
        let threads: Vec<Uuid> = waiting.iter().map(|line| line.id).collect();
        Ok(Invitations {
            waiting: self.waiting_invitations(reader, &self.open(reader).await?, &threads).await?,
            changed: self.changed_invitations(reader).await?,
        })
    }
}

impl Lookout for Mail {
    fn id(&self) -> &'static str {
        "mail"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let find = async |place| {
                let find = FindThreads { place, ..Default::default() };
                let found = self.find(reader(asked), &find).await.map_err(|error| error.to_string())?;
                Ok::<_, String>(found.threads)
            };
            if !self.is_used_by(asked.user) {
                return Ok(vec![]);
            }
            let (to_do, waiting) = (find(Place::ToDo).await?, find(Place::ToAnswer).await?);
            let mailboxes = self.mailboxes(reader(asked)).await.map_err(|error| error.to_string())?;
            // The assistant reads the overview as well.
            let is_closed = |line: &ThreadLine| {
                let its = mailboxes.iter().find(|mailbox| mailbox.id == line.mailbox);
                its.is_none_or(|mailbox| mailbox.details.access == MailAccess::Off)
            };
            let open = |lines: Vec<ThreadLine>| lines.into_iter().filter(|line| !is_closed(line)).collect::<Vec<_>>();
            let (to_do, waiting) = (open(to_do), open(waiting));
            let mine: Vec<String> = mailboxes.into_iter().map(|mailbox| mailbox.address).collect();
            // What else there is to say does not have to wait for the calendar.
            let events = self.events_to_notice(asked, &waiting).await.unwrap_or_else(|error| {
                tracing::warn!("Invitations could not be looked at: {error}");
                Invitations::default()
            });
            let drafts = self.drafts(reader(asked)).await.map_err(|error| error.to_string())?;
            let mut all: Vec<_> = drafts.iter().filter_map(not_sent).collect();
            match self.outdated_guests(reader(asked)).await {
                Ok(events) => all.extend(events.iter().map(|one| outdated(one, asked))),
                Err(error) => tracing::warn!("What guests know could not be looked at: {error}"),
            }
            all.extend(notices(&to_do, &waiting, &events, &mine, asked));
            Ok(all)
        })
    }

    fn press<'a>(&'a self, asked: &'a Asked, _: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async {
            let deed = read(with)?;
            let said = match deed {
                Deed::Done(_) => "Marked as done",
                Deed::NeedsNoAnswer(_) => "Marked as doesn't need a reply",
                Deed::WaitsNoMore(..) => "No longer waiting for a reply",
                Deed::Say(_, mail::Answer::Yes) => "Invitation accepted",
                Deed::Say(_, mail::Answer::Maybe) => "Invitation tentatively accepted",
                Deed::Say(_, mail::Answer::No) => "Invitation declined",
                Deed::SendAgain(_) => "Sending again",
                Deed::TellGuests(_) => "Sending in a moment",
                Deed::LeaveGuests(_) => "Nothing is sent",
            };
            // Nobody remembers what the guests had known before.
            let back = (!matches!(deed, Deed::LeaveGuests(_))).then(|| with.clone());
            self.settle(asked, deed, true).await?;
            Ok(Pressed { said: Some(said.into()), back })
        })
    }

    fn take_back<'a>(&'a self, asked: &'a Asked, with: &'a Value) -> Answer<'a, ()> {
        Box::pin(async { self.settle(asked, read(with)?, false).await })
    }
}

fn read(with: &Value) -> Result<Deed, String> {
    serde_json::from_value(with.clone()).map_err(|error| error.to_string())
}

fn reader(asked: &Asked) -> Reader {
    Reader { user: asked.user, person: asked.person, is_assistant: false }
}

#[cfg(test)]
mod tests {
    use hub_protocol::mail::{Kind, ToDo};
    use jiff::{Timestamp, ToSpan, tz::TimeZone};

    use super::*;

    fn asked() -> Asked {
        let now: Timestamp = "2026-12-24T09:00:00Z".parse().unwrap();
        Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true }
    }

    fn line(name: &str, days: i64) -> ThreadLine {
        let party = |name: &str, address: &str| Party::new(name, address);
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
            to_do: None,
            reminder: None,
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
        let found = waits(&[line("Kari", 1), line("Bo", 20)], &mine, &asked());
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].title.as_str(), found[0].text.as_str()),
            ("Kari is waiting for your reply", "Asks whether Friday works")
        );
        assert!(found[0].private);
    }

    #[test]
    fn what_is_due_comes_first_and_only_once() {
        let due = |name: &str, days: i64, left: i64| {
            let due = TimeZone::UTC.to_datetime(asked().now).date().checked_add(left.days()).unwrap();
            ThreadLine {
                to_do: Some(ToDo { text: format!("Pay {name}"), due: Some(due), is_done: false }),
                ..line(name, days)
            }
        };
        let to_do = [due("Kari", 1, 1), due("Bo", 2, 0), due("Tove", 3, 9), due("Erik", 4, -20)];
        let waiting = [to_do[0].clone(), to_do[2].clone()];
        let mine = ["bob@bergs.example".to_owned()];
        let found = notices(&to_do, &waiting, &Invitations::default(), &mine, &asked());
        let said: Vec<_> = found.iter().map(|one| (one.title.as_str(), one.text.as_str(), one.weight)).collect();
        let expected = [
            ("Pay Kari", "Due tomorrow. From an email from Kari", Weight::Matters),
            ("Pay Bo", "Due today. From an email from Bo", Weight::Urgent),
            ("Tove is waiting for your reply", "Asks whether Friday works", Weight::Note),
        ];
        assert_eq!(said, expected);
    }

    #[test]
    fn it_says_what_nobody_has_answered() {
        let sent = |name: &str, days: i64, why: Option<&str>, is_due| ThreadLine {
            reminder: Some(Reminder {
                at: asked().now,
                is_due,
                sent_at: asked().now - (24 * days).hours(),
                why: why.map(str::to_owned),
            }),
            to_answer: false,
            ..line(name, days)
        };
        let why = Some("You asked whether Friday works.");
        let lines = [sent("Kari", 1, why, true), sent("Bo", 3, None, true), sent("Tove", 9, why, false)];
        let mine = ["bob@bergs.example".to_owned()];
        let found = notices(&lines, &[], &Invitations::default(), &mine, &asked());
        let said: Vec<_> = found.iter().map(|one| (one.title.as_str(), one.text.as_str())).collect();
        let expected = [
            ("Kari hasn't replied", "You asked whether Friday works. Sent yesterday"),
            ("Bo hasn't replied", "“Dinner”. Sent on Monday"),
        ];
        assert_eq!(said, expected);
        let many = [1, 2, 3, 4].map(|days| sent("Kari", days, why, true));
        let found = notices(&many, &[], &Invitations::default(), &mine, &asked());
        assert_eq!((found[0].title.as_str(), found[0].text.as_str()), ("4 emails have no reply yet", "To Kari"));
    }

    #[test]
    fn invitations_say_when_and_what_is_in_the_way() {
        let at = |day: i8, hour: i8| jiff::civil::date(2026, 12, day).at(hour, 0, 0, 0);
        let times = |day, hour| When::Times {
            start: at(day, hour),
            end: at(day, hour + 1),
            time_zone: "UTC".into(),
            end_time_zone: None,
        };
        let judo = mail::DayPlan { title: "Judo".into(), when: times(29, 18), clashes: true };
        let boat = Invitation {
            state: InvitationState::Asks,
            details: serde_json::from_value(serde_json::json!({
                "calendar": Uuid::nil(), "title": "The boat", "when": times(29, 18),
            }))
            .unwrap(),
            when: times(29, 18),
            repeats: None,
            from: Some(Party::new("Kari Holm", "kari@holm.example")),
            guests: vec![],
            link: None,
            answer: None,
            told: None,
            event: None,
            was: None,
            plans: Some(vec![judo]),
            events: 1,
        };
        let (thread, mail) = (Uuid::from_u128(1), Uuid::from_u128(9));
        let waiting = HashMap::from([(thread, (mail, boat.clone()))]);
        let invitations = Invitations { waiting, changed: HashMap::new() };
        // Nobody hears about the same twice.
        let found = notices(&[], &[line("Kari", 1)], &invitations, &[], &asked());
        let said: Vec<_> = found.iter().map(|one| (one.title.as_str(), one.text.as_str())).collect();
        assert_eq!(said, [("Kari Holm invited you to The boat", "Tuesday at 18:00, at the same time as Judo")]);
        assert!(found[0].private && found[0].presses.len() == 3 && found[0].weight == Weight::Note);

        let moved = Invitation { was: Some(times(28, 18)), when: times(25, 9), ..boat.clone() };
        let said = changed(thread, mail, &moved, &asked());
        assert_eq!(
            (said.title.as_str(), said.text.as_str()),
            ("The boat was moved", "Tomorrow at 09:00 instead of Monday at 18:00")
        );
        let gone = Invitation { state: InvitationState::Cancelled, ..boat };
        assert_eq!(changed(thread, mail, &gone, &asked()).title, "The boat was cancelled");
    }

    #[test]
    fn many_are_one_pile() {
        let lines = [line("Kari", 1), line("Bo", 2), line("Kari", 3), line("Tove", 4)];
        let found = waits(&lines, &["bob@bergs.example".to_owned()], &asked());
        assert_eq!(found.len(), 1);
        let said = (found[0].title.as_str(), found[0].text.as_str());
        assert_eq!(said, ("4 emails need your reply", "From Kari, Bo, Tove"));
    }
}
