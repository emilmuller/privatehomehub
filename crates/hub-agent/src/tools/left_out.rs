//! What belongs on no page. Whoever keeps a wiki says so of each thing that no line rests on, with a reason that can be
//! checked. In words of its own, a model also says that it has written something when it has not.

use hub_wiki::WikiError;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Work};
use crate::{books::Talk, tidy};

#[derive(Deserialize, JsonSchema)]
pub struct LeaveOutInput {
    /// The ids of the memos and documents.
    ids: Vec<Uuid>,
    /// Why they belong on no page.
    reason: Reason,
    /// For said_already: the name of the page that says the same.
    #[serde(default)]
    page: Option<String>,
    /// For said_already: the number of the line there, as read_page shows it.
    #[serde(default)]
    line: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Reason {
    /// Small talk, or only true for a few days.
    Passing,
    /// A line of a page says the same already.
    SaidAlready,
    /// The calendar, a list or a detail about a person has it, and there is nothing to add.
    KeptElsewhere,
    /// A document that nobody will want to be led to.
    OfNoUse,
}

pub struct LeaveOut;

impl Job for LeaveOut {
    type Input = LeaveOutInput;
    const NAME: &'static str = "leave_out";
    const ABOUT: &'static str = "Says that memos or documents belong on no page of this wiki. If they belong on a page \
        that is not there yet, make it with write_page instead.";
    const CHANGES: bool = true;

    fn title(_: &Self::Input) -> String {
        "Leaving something out of the wiki".into()
    }

    fn is_offered(talk: &Talk) -> bool {
        tidy::is_tidying(talk)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        if input.reason == Reason::SaidAlready {
            let (Some(page), Some(line)) = (&input.page, input.line) else {
                return Err(Failure("Say in page and line where it stands. If no line says it, write one".into()));
            };
            let shelf = account.own_shelf(work.is_private()).await?;
            let known = match shelf.wiki.page_called(page, shelf.sight).await {
                Ok(known) => known,
                Err(WikiError::NotFound) => {
                    return Err(Failure(format!("There is no page called “{page}”. Make it with write_page")));
                }
                Err(other) => return Err(other.into()),
            };
            if !known.lines.iter().any(|known| known.number == line) {
                return Err(Failure(format!("“{page}” has no line {line}. Look with read_page, or write the line")));
            }
        }
        tidy::decided(account, work.talk.shown.id, &input.ids).await?;
        Ok("They stay off the pages.".to_owned().into())
    }
}
