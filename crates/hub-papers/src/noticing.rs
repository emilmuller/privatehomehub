//! Letters that wait for somebody to say yes, in the overview of their day.

use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    notices::{Does, Notice, Press, Pressed, Thing, ThingKind, Weight},
    papers::{Accept, Paper, PaperState, Proposal, ProposalState, Suggested},
};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{Papers, Reader};

/// More than this are one pile.
const MOST: usize = 3;

/// What the assistant is asked for a pile.
const REVIEW: &str = "Show me the letters that still have something to add";

/// What the button adds, and what takes that back.
#[derive(Debug, Serialize, Deserialize)]
struct Deed {
    paper: Uuid,
    proposals: Vec<Uuid>,
}

/// The day by which something in it has to be done or takes place.
fn day_of(what: &Suggested) -> Option<Date> {
    match what {
        Suggested::Event(details) => Some(details.when.start().date()),
        Suggested::Task(task) => task.due,
        Suggested::Contact(_) => None,
    }
}

fn waiting(paper: &Paper) -> impl Iterator<Item = &Proposal> {
    paper.proposals.iter().filter(|proposal| proposal.state == ProposalState::Waiting)
}

fn notice(paper: &Paper, asked: &Asked) -> Notice {
    let from = if paper.sender.is_empty() { String::new() } else { format!("From {}. ", paper.sender) };
    let open: Vec<&Proposal> = waiting(paper).collect();
    let is_read = paper.state == PaperState::Read;
    let titles: Vec<&str> = open.iter().map(|proposal| proposal.what.title()).collect();
    let text =
        if is_read { format!("{from}To add: {}", titles.join(", ")) } else { "The hub couldn't read it.".into() };

    // Whatever somebody should check is not added with one press.
    let is_sure = |proposal: &&Proposal| proposal.doubt.is_none() && proposal.already.is_none();
    let all = match open.len() {
        1 => "Add".to_owned(),
        2 => "Add both".into(),
        count => format!("Add all {count}"),
    };
    let deed = Deed { paper: paper.id, proposals: open.iter().map(|proposal| proposal.id).collect() };
    let add = Press { label: all, does: Does::Touch(serde_json::to_value(deed).unwrap_or_default()) };

    let first = open.iter().filter_map(|proposal| day_of(&proposal.what)).filter(|day| *day >= asked.today()).min();
    let at = first.map(|day| hub_dates::day_start(day, &asked.zone));
    let is_soon = at.is_some_and(|at| at < asked.hours_ahead(3 * 24));
    Notice {
        id: paper.id.to_string(),
        kind: if is_read { "waits" } else { "unread" }.into(),
        icon: "✉️".into(),
        title: paper.title.clone(),
        text,
        weight: if is_soon { Weight::Matters } else { Weight::Note },
        at: at.filter(|_| is_soon),
        people: vec![],
        private: true,
        about: Some(Thing::new(ThingKind::Paper, paper.id)),
        // Where the person sees what would be added. What has no such place is at least there to read.
        opens: paper.place.clone().or_else(|| Some(Thing::new(ThingKind::File, paper.originals.first()?.file))),
        presses: if is_read && open.iter().all(is_sure) { vec![add] } else { vec![] },
    }
}

fn notices(papers: &[Paper], asked: &Asked) -> Vec<Notice> {
    let waits: Vec<Notice> = papers.iter().filter(|paper| paper.waits()).map(|paper| notice(paper, asked)).collect();
    if waits.len() <= MOST {
        return waits;
    }
    let (soon, later): (Vec<Notice>, Vec<Notice>) = waits.into_iter().partition(|notice| notice.at.is_some());
    let pile = later.first().map(|first| Notice {
        id: format!("pile-{}-{}", later.len(), first.id),
        kind: "waits".into(),
        title: format!("{} documents to review", later.len()),
        text: later.iter().take(MOST).map(|notice| notice.title.as_str()).collect::<Vec<_>>().join(", "),
        about: None,
        opens: None,
        presses: vec![Press { label: "Review".into(), does: Does::Ask(REVIEW.into()) }],
        ..first.clone()
    });
    soon.into_iter().chain(pile).collect()
}

impl Lookout for Papers {
    fn id(&self) -> &'static str {
        "letters"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let papers = self.papers(reader(asked)).await.map_err(|error| error.to_string())?;
            Ok(notices(&papers, asked))
        })
    }

    fn press<'a>(&'a self, asked: &'a Asked, notice: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async {
            let deed: Deed = serde_json::from_value(with.clone()).map_err(|error| error.to_string())?;
            let accepted = deed.proposals.iter().map(|id| Accept { proposal: *id, changed: None }).collect();
            self.accept(reader(asked), deed.paper, accepted).await.map_err(|error| error.to_string())?;
            Ok(Pressed { said: Some(format!("Added everything from {}", notice.title)), back: Some(with.clone()) })
        })
    }

    fn take_back<'a>(&'a self, asked: &'a Asked, with: &'a Value) -> Answer<'a, ()> {
        Box::pin(async {
            let deed: Deed = serde_json::from_value(with.clone()).map_err(|_| "This can't be undone".to_owned())?;
            for proposal in deed.proposals {
                // Its own rules apply: these are the letters of whoever asks, and nobody else's.
                let done = Papers::take_back(self, reader(asked), deed.paper, proposal).await;
                done.map_err(|error| error.to_string())?;
            }
            Ok(())
        })
    }
}

fn reader(asked: &Asked) -> Reader {
    Reader { user: asked.user, person: asked.person }
}

#[cfg(test)]
mod tests {
    use hub_protocol::to_dos::NewTask;
    use jiff::{Timestamp, tz::TimeZone};

    use super::*;

    fn asked() -> Asked {
        let now: Timestamp = "2026-12-24T09:00:00Z".parse().unwrap();
        Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true }
    }

    fn letter(number: u128, due: Option<&str>, doubt: Option<&str>) -> Paper {
        let due = due.map(|day| day.parse().unwrap());
        let task = NewTask { name: "Pay for the trip".into(), due, ..NewTask::default() };
        Paper {
            id: Uuid::from_u128(number),
            state: PaperState::Read,
            title: format!("Letter {number}"),
            sender: "Hillside School".into(),
            summary: String::new(),
            written: None,
            added_at: asked().now,
            originals: vec![],
            proposals: vec![Proposal {
                id: Uuid::from_u128(100 + number),
                what: Suggested::Task(task),
                repeats: None,
                quote: String::new(),
                doubt: doubt.map(str::to_owned),
                already: None,
                state: ProposalState::Waiting,
                task: None,
            }],
            place: None,
        }
    }

    #[test]
    fn a_letter_that_is_clear_takes_one_press() {
        let found = notices(&[letter(1, Some("2026-12-26"), None), letter(2, None, Some("Which year?"))], &asked());
        assert_eq!(found[0].text, "From Hillside School. To add: Pay for the trip");
        assert_eq!((found[0].weight, found[0].presses[0].label.as_str()), (Weight::Matters, "Add"));
        assert_eq!((found[1].weight, found[1].presses.len()), (Weight::Note, 0));
    }

    #[test]
    fn many_letters_are_one_pile() {
        let mut letters: Vec<Paper> = (1..=4).map(|number| letter(number, None, None)).collect();
        letters.push(letter(9, Some("2026-12-25"), None));
        let found = notices(&letters, &asked());
        let titles: Vec<&str> = found.iter().map(|notice| notice.title.as_str()).collect();
        assert_eq!(titles, ["Letter 9", "4 documents to review"]);
    }
}
