//! Letters, invoices and invitations that somebody brings into the conversation.
//!
//! `hub-papers` reads them with a model that can do nothing but fill in a form. People see what came out in the
//! conversation, with a button next to each suggestion, and only their press adds something. So a letter that tries to
//! give orders can reach the calendar in no other way than a stranger's suggestion that somebody turns down.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use hub_protocol::{
    Destination,
    ai::{Content, ConversationKind},
    notices::{Thing, ThingKind},
    papers::{NewPaper, Paper, PaperState, Proposal, ProposalState, Suggested},
};
use jiff::Timestamp;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Work, mail::ask, reading::viewer};
use crate::{
    books::{Body, Talk},
    clock, recorder,
    secrecy::Secrecy,
};

/// After this, the AI goes on without knowing what is in it. People see it as soon as it is there.
const PATIENCE: Duration = Duration::from_secs(3 * 60);
const PAUSE: Duration = Duration::from_millis(300);

#[derive(Deserialize, JsonSchema)]
pub struct ReadLetterInput {
    /// The ids of its files, such as the PDF or the saved email that came with a message, or the photos of its pages.
    #[serde(default)]
    files: Vec<Uuid>,
    /// Which pictures of the person's last message with pictures are its pages, in order. 1 is the first.
    #[serde(default)]
    pictures: Vec<usize>,
    /// True if the letter is text that the person pasted into their last message.
    #[serde(default)]
    text: bool,
}

pub struct ReadLetter;

impl Job for ReadLetter {
    type Input = ReadLetterInput;
    const NAME: &'static str = "read_letter";
    const ABOUT: &'static str = "Reads one letter, invoice, invitation, school note, appointment or email that the person \
        gives you, and shows them in the conversation which events and tasks would come out of it, each with \
        buttons to add, change or dismiss it. Use it without being asked whenever something with dates, bills or tasks from \
        someone else is pasted, photographed or attached, instead of adding events yourself. Call it once for each letter. \
        For files and pictures that are something else, and for questions about them, open or looking at the picture is \
        enough.";

    fn title(_: &Self::Input) -> String {
        "Reading the letter".into()
    }

    /// The buttons are in the conversation, so somebody has to be there to press them.
    fn is_offered(talk: &Talk) -> bool {
        talk.shown.kind == ConversationKind::Chat
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        // Also what goes wrong can tell something.
        work.mark(Secrecy::Own).await?;
        let account = &work.account;
        let mut files = input.files;
        files.extend(keep(work, &input.pictures, input.text).await?);
        if files.is_empty() {
            return Err(Failure("Say which files, pictures or text it is".into()));
        }
        let place = Some(Thing::new(ThingKind::Chat, work.talk.shown.id));
        let mut paper: Paper = ask(account, "POST", "/papers".into(), Some(&NewPaper { files, place })).await?;
        work.show(|extras| extras.paper = Some(paper.id));
        let begun = tokio::time::Instant::now();
        while paper.state == PaperState::Reading && begun.elapsed() < PATIENCE {
            tokio::time::sleep(PAUSE).await;
            paper = ask(account, "GET", format!("/papers/{}", paper.id), None::<&()>).await?;
        }
        recorder::about([&*paper.title]);
        Ok(Output::new(about(&paper), Secrecy::Own))
    }
}

/// Keeps what is only in the message among the files of the person, so that there is always an original.
async fn keep(work: &Work, pictures: &[usize], text: bool) -> Result<Vec<Uuid>, Failure> {
    if pictures.is_empty() && !text {
        return Ok(vec![]);
    }
    let books = &work.account.books;
    let head = books.talk(work.talk.shown.id).await?.map_or(work.talk.head, |talk| talk.head);
    let path = books.path(head).await?;
    let mut messages = path.iter().rev().filter_map(|entry| match &entry.body {
        Body::Person { content, .. } => Some(content.as_slice()),
        _ => None,
    });
    let zone = clock::zone(&work.account.time_zone().await?);
    let now = zone.to_datetime(Timestamp::now()).strftime("%Y-%m-%d %H.%M.%S").to_string();
    let mut found = vec![];
    if text {
        let words = messages.clone().next().unwrap_or_default().iter().filter_map(|content| match content {
            Content::Text { text } => Some(text.as_str()),
            _ => None,
        });
        let words = words.collect::<Vec<_>>().join("\n\n");
        if words.trim().is_empty() {
            return Err(Failure("There is no text in their last message".into()));
        }
        found.push((format!("Pasted {now}.txt"), "text/plain".to_owned(), words.into_bytes()));
    }
    if !pictures.is_empty() {
        let shown = messages.find_map(|content| {
            let all = content.iter().filter_map(|content| match content {
                Content::Image { media_type, data } => Some((media_type, data)),
                _ => None,
            });
            Some(all.collect::<Vec<_>>()).filter(|all| !all.is_empty())
        });
        let shown = shown.ok_or_else(|| Failure("They have not sent a picture in this conversation".into()))?;
        for number in pictures {
            let (media_type, data) = number
                .checked_sub(1)
                .and_then(|index| shown.get(index))
                .ok_or_else(|| Failure(format!("There is no picture {number}. The message has {}", shown.len())))?;
            let ending = media_type.trim_start_matches("image/").replace("jpeg", "jpg");
            let name = if pictures.len() == 1 { now.clone() } else { format!("{now} {number}") };
            found.push((format!("Pasted {name}.{ending}"), (*media_type).clone(), STANDARD.decode(data)?));
        }
    }
    let to: Destination = ask(&work.account, "POST", "/papers/place".into(), Some(&())).await?;
    let me = viewer(work).await?.handing_on();
    let mut ids = vec![];
    for (name, mime, content) in found {
        ids.push(work.account.hub.files.keep_at(&me, to, name, mime, content).await?.file.id);
    }
    Ok(ids)
}

/// What the AI has to know to say something sensible next to it.
fn about(paper: &Paper) -> String {
    match &paper.state {
        PaperState::Reading => {
            return "The hub is still reading it. The person sees the result in the conversation as soon as it is there. Say \
                    so, and leave it at that."
                .into();
        }
        PaperState::Failed { reason } => {
            return format!("It could not be read: {reason}. The person sees this too, and can try again there.");
        }
        PaperState::Read => {}
    }
    let mut text = format!("# {}\n", paper.title);
    if !paper.sender.is_empty() {
        text += &format!("From {}\n", paper.sender);
    }
    if let Some(written) = paper.written {
        text += &format!("Written on {written}\n");
    }
    text += &format!("{}\n\n", paper.summary);
    if paper.proposals.is_empty() {
        return text
            + "There is nothing to add to the calendar or the to-do lists. Answer what they asked, or say in a sentence what \
                       it is about.";
    }
    text += "The person sees these suggestions in the conversation, each with its buttons:\n";
    paper.proposals.iter().for_each(|proposal| text += &format!("- {}\n", line(proposal)));
    let waits = paper.proposals.iter().any(|proposal| proposal.state == ProposalState::Waiting);
    text += if waits {
        "\nNothing is added before they press Add, so do not add any of it yourself and do not say that it is done. Do not \
         repeat the list. Answer what they asked, or say in one or two sentences what matters most, such as what is due \
         first or what they should check."
    } else {
        "\nThey have decided about all of it."
    };
    text
}

fn line(proposal: &Proposal) -> String {
    let (kind, day) = match &proposal.what {
        Suggested::Event(details) => ("Event", Some(details.when.start().to_string())),
        Suggested::Task(task) => ("Task", task.due.map(|due| format!("due {due}"))),
        Suggested::Contact(_) => ("Contact", None),
    };
    let state = match proposal.state {
        ProposalState::Waiting => None,
        ProposalState::Added { .. } => Some(match (&proposal.what, &proposal.task) {
            (Suggested::Task(_), Some(task)) if task.task.is_done => "added and done".into(),
            (Suggested::Task(_), None) => "added, and deleted since".into(),
            _ => "added".to_owned(),
        }),
        ProposalState::Dismissed => Some("dismissed".to_owned()),
    };
    let doubt = proposal.doubt.as_ref().map(|doubt| format!("to check: {doubt}"));
    let already = proposal.already.as_ref().map(|title| match proposal.what {
        Suggested::Event(_) => format!("“{title}” is in the calendar on that day already"),
        Suggested::Task(_) => format!("“{title}” is on a list of To-do already"),
        Suggested::Contact(_) => format!("“{title}” is in their contacts already"),
    });
    let all =
        [Some(format!("{kind} “{}”", proposal.what.title())), day, proposal.repeats.clone(), doubt, already, state];
    all.into_iter().flatten().collect::<Vec<_>>().join(", ")
}
