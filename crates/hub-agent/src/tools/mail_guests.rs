//! Inviting the guests of an event by mail, and telling them what is new about it. They get what the hub writes, so the
//! person sees each time whom it goes to and what it is about.

use hub_protocol::{
    calendar::Event,
    mail::{Changed, EventGuest, GuestList, MailAccess, Mailbox, News, TellGuests},
};
use hub_words::listed;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Request, Sent, Work, first_words, is_helper,
    mail::{get, may_send, post},
    mail_invitation::told,
};
use crate::{books::Talk, secrecy::Secrecy};

#[derive(Deserialize, JsonSchema)]
pub struct InviteGuestsInput {
    /// The id of the event, from save_event or agenda.
    event: Uuid,
    /// A few words from the person that go with it, only if they want to say something. The event is in it anyway.
    #[serde(default)]
    note: String,
}

fn called<'a>(guests: impl IntoIterator<Item = &'a EventGuest>) -> String {
    let mut names: Vec<String> = guests.into_iter().map(|guest| first_words(&guest.name, 60)).collect();
    names.dedup();
    listed(&names)
}

/// Those who get something, and the mailbox that it comes from.
struct Plan {
    list: GuestList,
    mailbox: Mailbox,
}

impl Plan {
    async fn of(work: &Work, event: Uuid) -> Result<Self, Failure> {
        let mailboxes: Vec<Mailbox> = get(work, "/mail/mailboxes").await?;
        let list: GuestList = get(work, format!("/mail/invites/{event}")).await?;
        if let Some(host) = &list.host {
            return Err(Failure(format!("{host} sends the invitations to this event, so only they can invite others")));
        }
        if list.is_over {
            return Err(Failure("This event is over, or the person cannot change it".into()));
        }
        if list.waiting().next().is_none() {
            return Err(Failure(nobody(&list)));
        }
        let mut mailboxes = mailboxes.into_iter();
        // The hub takes the same one.
        let mailbox = match list.mailbox {
            Some(id) => mailboxes.find(|mailbox| mailbox.id == id),
            None => {
                let all: Vec<_> = mailboxes.collect();
                let first = all.iter().find(|mailbox| mailbox.details.access >= MailAccess::Send).or(all.first());
                first.cloned()
            }
        };
        let mailbox = mailbox.ok_or_else(|| Failure("The person has no mailbox here".into()))?;
        may_send(&mailbox)?;
        Ok(Self { list, mailbox })
    }

    /// What it is about for all of them.
    fn news(&self) -> News {
        let mut all = self.list.waiting().map(|(_, news)| news);
        let first = all.next().unwrap_or(News::Update);
        if all.all(|news| news == first) { first } else { News::Update }
    }

    fn who(&self) -> String {
        called(self.list.waiting().map(|(guest, _)| guest))
    }

    fn title(&self) -> String {
        first_words(&self.list.title, 100)
    }
}

/// Why there is nothing to send.
fn nobody(list: &GuestList) -> String {
    if list.guests.is_empty() {
        return "Nobody from the contacts comes to this event yet. Add them to its people first".into();
    }
    let without: Vec<_> = list.guests.iter().filter(|guest| guest.party.is_none()).collect();
    if without.is_empty() {
        return "All of them know the event as it is, or get an email in a moment".into();
    }
    format!("There is no email address for {} in the contacts. Everyone else knows the event as it is", called(without))
}

pub struct InviteGuests;

impl Job for InviteGuests {
    type Input = InviteGuestsInput;
    const NAME: &'static str = "invite_guests";
    const ABOUT: &'static str = "Emails the contacts who come to an event what they do not know yet: an invitation, or an \
        update or a cancellation if they were invited and the event was changed or deleted. Saving an event tells them \
        nothing. The hub writes the email with everything about the event, their calendars understand it, and what they \
        answer shows up at the event automatically. It shows the person what goes out and asks, so do not ask as well.";
    const CHANGES: bool = true;

    fn title(_: &Self::Input) -> String {
        "Emailing the guests of an event".into()
    }

    fn cannot_undo(_: &Work, _: &Self::Input) -> Option<String> {
        Some("An email to the guests goes to someone else".into())
    }

    /// What goes out in somebody's name is always up to them.
    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let plan = Plan::of(work, input.event).await?;
        let (who, title) = (plan.who(), plan.title());
        let question = match plan.news() {
            News::Invite => format!("Invite {who} to “{title}” by email?"),
            News::Update => format!("Email {who} what's new about “{title}”?"),
            News::Cancel if plan.list.when.is_none() => format!("Tell {who} that “{title}” is cancelled?"),
            News::Cancel => format!("Tell {who} that they're no longer invited to “{title}”?"),
        };
        let to: Vec<String> =
            plan.list.waiting().filter_map(|(guest, _)| Some(guest.party.as_ref()?.to_string())).collect();
        let mut lines = vec![
            format!("From: {}", plan.mailbox.address),
            format!("To: {}", to.join(", ")),
            format!("Event: {title}"),
        ];
        lines.extend(plan.list.when.as_ref().map(|when| format!("When: {}", told(when))));
        if !plan.list.changed.is_empty() {
            let changed = plan.list.changed.iter().map(|changed| match changed {
                Changed::Title => "title",
                Changed::Time => "time",
                Changed::Place => "location",
                Changed::Notes => "notes",
            });
            lines.push(format!("Changed: {}", changed.collect::<Vec<_>>().join(", ")));
        }
        if plan.news() != News::Cancel {
            lines.push("Includes: The time, location, notes and guest list".into());
        }
        // Nothing in a title or a name can look like another line.
        let lines: Vec<_> = lines.iter().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
        let details = format!("{}\n\n{}", lines.join("\n"), input.note.trim());
        Ok(Some(Request { question, details, keys: vec![], can_always: false, always: None }))
    }

    async fn sent(work: &Work, input: &Self::Input) -> Result<Vec<Sent>, Failure> {
        let plan = Plan::of(work, input.event).await?;
        let title = plan.title();
        let what = |news| match news {
            News::Invite => format!("Invitation to “{title}”"),
            News::Update => format!("Update about “{title}”"),
            News::Cancel => format!("Cancellation of “{title}”"),
        };
        let sent = plan
            .list
            .waiting()
            .filter_map(|(guest, news)| Some(Sent { to: guest.party.as_ref()?.address.clone(), what: what(news) }));
        Ok(sent.collect())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let plan = Plan::of(work, input.event).await?;
        let words = input.note.trim().to_owned();
        let how = TellGuests { mailbox: Some(plan.mailbox.id), words, ..TellGuests::default() };
        let list: GuestList = post(work, &format!("/mail/invites/{}", input.event), &how).await?;
        let gets_it: Vec<_> = list.guests.iter().filter(|guest| guest.is_on_its_way).collect();
        let mut text = format!(
            "The email to {} goes out in a few seconds. Until then the person can undo it under Mail.",
            called(gets_it)
        );
        let without: Vec<_> = list.guests.iter().filter(|guest| guest.party.is_none()).collect();
        if !without.is_empty() {
            text += &format!(" There is no email address for {} in the contacts, so they get none.", called(without));
        }
        let has_meeting = match &list.when {
            Some(_) => get::<Event>(work, format!("/calendar/events/{}", input.event)).await?.details.meeting.is_some(),
            None => false,
        };
        if has_meeting {
            text += " Only the app has the link of its video meeting, so it is not in there unless the person has sent \
                     it before.";
        }
        Ok(Output::new(text, Secrecy::Own))
    }
}
