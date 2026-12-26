//! Invitations that came by mail. Whoever invites the person gets the answer, so it needs a yes from them each time.

use hub_protocol::{
    calendar::When,
    mail::{self, Answer, AnswerInvitation, Invitation, InvitationState, Mailbox, Thread},
};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Request, Sent, Work, first_words, is_helper,
    mail::{get, may_send, post},
};
use crate::{backs::Back, books::Talk, secrecy::Secrecy};

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Says {
    Yes,
    Maybe,
    No,
}

impl From<Says> for Answer {
    fn from(says: Says) -> Self {
        match says {
            Says::Yes => Self::Yes,
            Says::Maybe => Self::Maybe,
            Says::No => Self::No,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct AnswerInvitationInput {
    /// The id of the mail with the invitation, not of the conversation.
    mail: Uuid,
    answer: Says,
    /// A few words from the person that go with it, only if they want to say something.
    #[serde(default)]
    note: String,
}

pub(super) fn told(when: &When) -> String {
    match when {
        When::Days { first, last } if first == last => first.strftime("%A, %Y-%m-%d, the whole day").to_string(),
        When::Days { first, last } => format!("{first} to {last}, whole days"),
        When::Times { start, end, .. } if start.date() == end.date() => {
            format!("{} to {}", start.strftime("%A, %Y-%m-%d %H:%M"), end.strftime("%H:%M"))
        }
        When::Times { start, end, .. } => {
            format!("{} to {}", start.strftime("%A, %Y-%m-%d %H:%M"), end.strftime("%A, %Y-%m-%d %H:%M"))
        }
    }
}

/// An invitation as the AI reads it, on lines of their own. What is in it comes from outside, so nothing in it can begin one.
pub(super) fn show(one: &Invitation) -> String {
    let state = match one.state {
        InvitationState::Asks => match one.answer {
            None => "waits for an answer, which answer_invitation gives".to_owned(),
            Some(answer) => format!("the person said {}", answer.name().to_lowercase()),
        },
        InvitationState::Offers if one.event.is_some() => {
            "it is in their calendar, and nobody asks for an answer".into()
        }
        InvitationState::Offers => {
            "nobody asks for an answer. answer_invitation with yes adds it to their calendar".into()
        }
        InvitationState::Cancelled => "it was cancelled".into(),
        InvitationState::Outdated => "a later mail says something else about it".into(),
        InvitationState::Over => "it is over".into(),
        InvitationState::Hosts => "the person has invited the others to it".into(),
    };
    let mut lines = vec![
        format!("Event: “{}”, {state}", first_words(&one.details.title, 200)),
        format!(
            "When: {}{}",
            told(&one.when),
            one.was.iter().map(|was| format!(", moved from {}", told(was))).collect::<String>()
        ),
    ];
    lines.extend(one.repeats.iter().map(|repeats| format!("Repeats: {repeats}")));
    if !one.details.location.trim().is_empty() {
        lines.push(format!("Where: {}", first_words(&one.details.location, 200)));
    }
    if !one.guests.is_empty() {
        let guest = |guest: &mail::Guest| {
            let said = guest.answer.map(|answer| format!(" ({})", answer.name().to_lowercase())).unwrap_or_default();
            format!("{}{said}", first_words(guest.party.called(), 60))
        };
        lines.push(format!("Guests: {}", one.guests.iter().take(30).map(guest).collect::<Vec<_>>().join(", ")));
    }
    if one.plans.is_some() {
        lines.push(one.clash().map_or_else(
            || "The person has nothing else then.".into(),
            |clash| format!("The person already has “{}” then.", first_words(clash, 100)),
        ));
    }
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// The invitation as it is now, and the mailbox that it came to.
async fn find(work: &Work, mail: Uuid) -> Result<(Invitation, Mailbox), Failure> {
    let thread: Thread = get(work, format!("/mail/threads/{mail}")).await?;
    let found = thread.mails.into_iter().find(|one| one.id == mail);
    let mail = found.ok_or_else(|| Failure("Take the id of the mail and not of the conversation".into()))?;
    if let Some(doubt) = mail.doubts.iter().find(|doubt| doubt.is_grave()) {
        return Err(Failure(format!("Only the person can answer this invitation. {}", doubt.in_words())));
    }
    let invitation = *mail.invitation.ok_or_else(|| Failure("There is no invitation in this mail".into()))?;
    let why = match invitation.state {
        InvitationState::Asks | InvitationState::Offers => None,
        InvitationState::Cancelled => Some("This event was cancelled"),
        InvitationState::Outdated => Some("A later mail says something else about this event. Answer that one"),
        InvitationState::Over => Some("This event is over"),
        InvitationState::Hosts => Some("The person has sent this invitation themselves"),
    };
    if let Some(why) = why {
        return Err(Failure(why.into()));
    }
    let mailboxes: Vec<Mailbox> = get(work, "/mail/mailboxes").await?;
    let mailbox = mailboxes.into_iter().find(|mailbox| mailbox.id == thread.line.mailbox);
    Ok((invitation, mailbox.ok_or_else(|| Failure("The mailbox is gone".into()))?))
}

pub struct SayWhetherTheyCome;

impl Job for SayWhetherTheyCome {
    type Input = AnswerInvitationInput;
    const NAME: &'static str = "answer_invitation";
    const ABOUT: &'static str = "Says yes, maybe or no to an invitation that came by email, once the person has said yes: \
        the hub shows them what goes out and asks automatically, so do not ask as well. Whoever invited them gets an email that \
        their calendar understands, and with yes or maybe the event goes into the person's own calendar, so do not add \
        it there as well. It also changes an earlier answer. To suggest another time, use write_mail instead.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        match input.answer {
            Says::Yes => "Accepting an invitation".into(),
            Says::Maybe => "Answering an invitation with maybe".into(),
            Says::No => "Declining an invitation".into(),
        }
    }

    fn cannot_undo(_: &Work, _: &Self::Input) -> Option<String> {
        Some("An answer to an invitation goes to someone else".into())
    }

    /// What goes out in somebody's name is always up to them.
    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let (one, mailbox) = find(work, input.mail).await?;
        // Then it stays between the person and their calendar.
        let Some(to) = one.from.as_ref().filter(|_| one.state == InvitationState::Asks) else { return Ok(None) };
        may_send(&mailbox)?;
        let (title, whom) = (first_words(&one.details.title, 100), first_words(to.called(), 60));
        let question = match input.answer {
            Says::Yes => format!("Tell {whom} that you're coming to “{title}”?"),
            Says::Maybe => format!("Tell {whom} that you might come to “{title}”?"),
            Says::No => format!("Tell {whom} that you're not coming to “{title}”?"),
        };
        let calendar = match input.answer {
            Says::Yes => "Added to yours",
            Says::Maybe => "Added to yours, marked as maybe",
            Says::No => "Not added to yours",
        };
        let mut lines = vec![
            format!("From: {}", mailbox.address),
            format!("To: {to}"),
            format!("Reply: {}", Answer::from(input.answer).name()),
            format!("Event: {title}"),
            format!("When: {}", told(&one.when)),
            format!("Calendar: {calendar}"),
        ];
        lines.extend(one.clash().map(|clash| format!("Overlaps: {clash}")));
        // Nothing in a title or a name can look like another line.
        let lines: Vec<_> = lines.iter().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
        let details = format!("{}\n\n{}", lines.join("\n"), input.note.trim());
        Ok(Some(Request { question, details, keys: vec![], can_always: false, always: None }))
    }

    async fn sent(work: &Work, input: &Self::Input) -> Result<Vec<Sent>, Failure> {
        let (one, _) = find(work, input.mail).await?;
        let to = one.from.filter(|_| one.state == InvitationState::Asks);
        let what = format!("{} to “{}”", Answer::from(input.answer).name(), first_words(&one.details.title, 100));
        Ok(to.into_iter().map(|to| Sent { to: to.address, what: what.clone() }).collect())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let (before, _) = find(work, input.mail).await?;
        let path = format!("/mail/mails/{}/invitation", input.mail);
        let said = AnswerInvitation { answer: input.answer.into(), words: input.note.trim().to_owned() };
        let is_mail = before.state == InvitationState::Asks;
        if !is_mail {
            // The event itself is in the history of the calendar.
            work.can_go_back(Back::Invitation { mail: input.mail }, vec![]).await?;
        }
        let _: Invitation = post(work, &path, &said).await?;
        let text = match (is_mail, input.answer) {
            (true, _) => {
                "The answer goes out in a few seconds, and their calendar follows. Until then the person can undo it \
                 under Mail."
            }
            (false, Says::No) => "It is not in their calendar.",
            (false, _) => "It is in their calendar.",
        };
        Ok(Output::new(text.to_owned(), Secrecy::Own))
    }
}
