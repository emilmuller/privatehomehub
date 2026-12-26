//! What people look up and copy about somebody at home. Whoever keeps a wiki puts it where the app shows it, for the same
//! people who can read the wiki.

use hub_facts::{Learned, Learnt};
use hub_wiki::{Cite, Evidence};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Work, place};
use crate::{books::Talk, knowledge, tidy};

/// What the search calls such a detail itself.
const DETAIL: &str = "fact";

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// The name of the person it is about.
    about: String,
    /// What it is, in a word or two, such as "Shoe size" or "Allergy".
    name: String,
    /// Only the value, the way people write it, such as "34" or "Peanuts, has a pen in the blue bag".
    value: String,
    /// What it belongs to, such as "Sizes", "Health" or "School".
    #[serde(default)]
    category: String,
    /// The id of the memo or document that says it.
    source: String,
    /// The words there that say it, copied exactly.
    quote: String,
}

pub struct SaveDetail;

impl Job for SaveDetail {
    type Input = SaveInput;
    const NAME: &'static str = "save_detail";
    const ABOUT: &'static str = "Saves a detail about someone at home, which people look up and copy: a personal number, a \
        size, an allergy, a blood type, a membership. The app shows it on the page of that person, to the same people who \
        can read this wiki. A detail with the same name is changed if your source is newer. One detail for each call. \
        Never save passwords, codes or the numbers of cards.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Saving a detail about {}: {}", input.about, input.name)
    }

    /// Everyone else has a tool for all of the hub, which also says who can see it.
    fn is_offered(talk: &Talk) -> bool {
        tidy::is_tidying(talk)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let person = place::person(account, &input.about).await?;
        let shelf = account.own_shelf(work.is_private()).await?;
        let id = input.source.trim();
        let known = match id.parse::<Uuid>() {
            Ok(id) => knowledge::evidence(account, &shelf, id).await?,
            Err(_) => None,
        };
        let cite = Cite { evidence: known.unwrap_or_else(|| Evidence::Unknown(id.to_owned())), quote: input.quote };
        let says = shelf.wiki.vouch(&input.value, &cite, shelf.is_private, &account.zone().await?).await?;
        if says.kind == DETAIL {
            return Err(Failure("This is a detail already".into()));
        }
        let learned =
            Learned { about: person, name: input.name, value: input.value, category: input.category, at: says.at };
        let home = account.space(shelf.audience).await?.home;
        let learnt =
            hub_facts::learn(&account.home.home, &home, learned).await.map_err(|error| Failure(error.to_string()))?;
        if let Ok(source) = id.parse() {
            // Nobody asks on which page it belongs any more.
            tidy::decided(account, work.talk.shown.id, &[source]).await?;
        }
        let text = match learnt {
            Learnt::Added(_) => "Saved.".into(),
            Learnt::Changed { before, .. } => format!("Changed. It was “{before}” before."),
            Learnt::Known => "This was saved already.".into(),
            Learnt::Outdated { value, since } => {
                let since = account.zone().await?.to_datetime(since).strftime("%-d %B %Y");
                format!(
                    "Nothing is changed. “{value}” is saved there since {since}, and your source is not newer. If both \
                     can't be right, ask in questions on a page"
                )
            }
        };
        Ok(Output::new(text, shelf.is_private))
    }
}
