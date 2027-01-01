//! One detail about a person or any other thing, as a field of it. The app shows all fields wherever it shows the thing, so
//! nobody needs a table, a page or a program for them.

use hub_protocol::{Audience, ai::Area};
use hub_tables::{NewField, Planned, Thing};
use hub_wiki::{Cite, Evidence};
use hub_words::shortened;
use jiff::Timestamp;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Place, Request, Spot, Work,
    data::{Change, Mode},
    page::SourceInput,
    place,
};
use crate::{
    account::{Account, WorksFor},
    keys,
    knowledge::{self, Shelf},
    tidy,
};

#[derive(Deserialize, JsonSchema)]
pub struct SaveFieldInput {
    /// The name of the person or thing that it is about, or its id.
    about: String,
    /// What the field is called, in a word or two, such as "Shoe size" or "Registration".
    field: String,
    /// Only the value, the way people write it, and a day like 2026-03-04. Left out, the field is removed.
    #[serde(default)]
    value: Option<String>,
    /// In one word what it is about, such as "car", if there is nothing with this name yet. It is made then. Someone who
    /// doesn't live here, a doctor's office and a company are contacts, so add those there instead, with their number.
    #[serde(default)]
    kind: Option<String>,
    /// Only the people of this conversation when left out.
    #[serde(default)]
    visible_to: Option<Place>,
    /// What says so, if you have read it somewhere. Not for what the person has just told you.
    #[serde(default)]
    sources: Vec<SourceInput>,
}

impl SaveFieldInput {
    fn new_field(&self) -> NewField {
        NewField { title: self.field.clone(), is: self.value.clone(), ..NewField::default() }
    }

    fn says(&self) -> &str {
        self.value.as_deref().map(str::trim).unwrap_or_default()
    }

    /// Whoever keeps a wiki only saves something for the people who read it.
    async fn spot(&self, work: &Work) -> Result<Spot, Failure> {
        match &self.visible_to {
            Some(place) if !work.is_tidying() => place.find(&work.account).await,
            _ => Ok(work.account.own_shelf(work.is_private()).await?.audience.into()),
        }
    }

    fn change(self, spot: Spot, statements: Vec<String>) -> Change {
        let what = format!("{} of {}", self.field, self.about);
        let summary = if self.says().is_empty() { format!("Remove {what}") } else { format!("Save {what}") };
        let details = if self.says().is_empty() { String::new() } else { format!("{what}: {}", self.says()) };
        Change {
            spot,
            summary,
            details,
            statements,
            sources: self.sources,
            from_page: None,
            mode: Mode::Now,
            says: Some(String::new()),
            is_small: true,
            is_newer: false,
        }
    }
}

pub struct SaveField;

impl Job for SaveField {
    type Input = SaveFieldInput;
    const NAME: &'static str = "save_field";
    const ABOUT: &'static str = "Saves a detail about a person or any other thing at home that someone will look up or \
        copy, as a field of it. It needs no table. A new value replaces the old one. One field for each call. Never save \
        passwords, codes or the numbers of cards.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Plans);

    fn title(input: &Self::Input) -> String {
        let doing = if input.says().is_empty() { "Removing" } else { "Saving" };
        format!("{doing} a detail about {}{}: {}", input.about, Place::for_whom(input.visible_to.as_ref()), input.field)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let spot = input.spot(work).await?;
        let statements = match spot {
            Spot::There(audience) => plan(work, input, audience).await?.1.statements,
            // There is nothing yet that could change.
            Spot::New(_) => Vec::new(),
        };
        let input = SaveFieldInput {
            about: input.about.clone(),
            field: input.field.clone(),
            value: input.value.clone(),
            kind: None,
            visible_to: None,
            sources: Vec::new(),
        };
        input.change(spot, statements).permission(work).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let audience = input.spot(work).await?.made(account).await?;
        let (thing, planned) = plan(work, &input, audience).await?;
        let sources: Vec<Uuid> = input.sources.iter().filter_map(|source| source.id.trim().parse().ok()).collect();
        if work.is_tidying() {
            let shelf = account.own_shelf(work.is_private()).await?;
            let said = vouched(work, &shelf, &input).await?;
            let known = already(account, audience, thing.id, &input, said).await?;
            if let Some(known) = known {
                tidy::decided(account, work.talk.shown.id, &sources).await?;
                return Ok(Output::new(known, audience));
            }
        }
        let (field, is) = (input.field.clone(), input.says().to_owned());
        if !is.is_empty() && planned.before.as_deref() == Some(&*is) {
            // Small models save the same thing again and again if nobody tells them that they are done.
            let text = format!("“{field}” of {} says that already, so nothing was changed. This is done.", thing.name);
            return Ok(Output::new(text, audience));
        }
        if !is.is_empty() {
            keys::keep_none(account, &[&format!("{field} of {}: {is}", thing.name)]).await?;
        }
        // Whoever keeps a wiki only comes this far with something that was said later.
        let change = Change { is_newer: work.is_tidying(), ..input.change(audience.into(), planned.statements) };
        let output = change.run(work).await?;
        if work.is_tidying() {
            // Nobody asks on which page it belongs any more.
            tidy::decided(account, work.talk.shown.id, &sources).await?;
        }
        let who = account.groups.names().await?.who(audience);
        let mut text = match is.is_empty() {
            true => format!("Removed “{field}” of {}.", thing.name),
            false => format!("Saved “{field}” of {}, visible to {who}.", thing.name),
        };
        if let Some(before) = planned.before.filter(|before| *before != is) {
            text += &format!(" It was “{}” before.", shortened(&before, 200));
        }
        text += &output.text;
        Ok(Output::new(text, output.secrecy))
    }
}

/// What it is about, and how to write it down for these people.
async fn plan(work: &Work, input: &SaveFieldInput, audience: Audience) -> Result<(Thing, Planned), Failure> {
    let account = &work.account;
    let space = account.space(audience).await?;
    let thing = thing(account, &space.home, input).await?;
    let mut connection = space.home.room().await?.connection().await?;
    let planned = hub_tables::plan(&mut connection, &space.home, &thing, &input.new_field()).await.map_err(why)?;
    Ok((thing, planned))
}

/// The kinds of things that are contacts.
const CONTACTS: &[&str] = &["person", "organization"];

/// The one with this name, or a new one. Things that only others know of are not among them.
async fn thing(account: &Account, there: &hub_home::Home, input: &SaveFieldInput) -> Result<Thing, Failure> {
    let (about, home) = (input.about.trim(), &account.home.home);
    let id = match about.parse::<Uuid>() {
        Ok(id) => Some(id),
        Err(_) => place::person(account, about).await.ok(),
    };
    if let Some(id) = id {
        for home in [home, there] {
            if let Some(thing) = hub_tables::thing_in(home, id).await.map_err(why)? {
                return Ok(thing);
            }
        }
        return Err(Failure("The people who would see this field don't know of anything with this id".into()));
    }
    let mut found: Vec<Thing> = Vec::new();
    for home in [home, there] {
        for thing in hub_tables::things_called(home, about).await.map_err(why)? {
            if !found.iter().any(|known| known.id == thing.id) {
                found.push(thing);
            }
        }
    }
    match (&found[..], input.kind.as_deref().map(str::trim).filter(|kind| !kind.is_empty())) {
        ([thing], _) => Ok(thing.clone()),
        // A field would have nowhere to go, because everything about them is in the contacts.
        ([], Some(kind)) if CONTACTS.contains(&&*kind.to_lowercase()) => {
            let how = match account.works_for {
                WorksFor::Person { .. } => "Use contacts.add of use_people, or people.add for someone who lives here",
                _ => {
                    "Add them with change_data: a row in entities with the kind person or organization, and one with the same \
                     id in people or organizations, which has columns for phone numbers and mail addresses. If someone who \
                     lives here is missing, people add them by themselves, so save it with whatever else it is about"
                }
            };
            Err(Failure(format!("There is no contact called “{about}” yet. {how}")))
        }
        ([], Some(kind)) => {
            Ok(Thing { id: Uuid::now_v7(), kind: kind.to_lowercase(), name: about.to_owned(), table: None })
        }
        ([], None) => Err(Failure(format!(
            "There is nothing called “{about}” that the people who would see this field know of. Look for its name with \
             search, or say in kind what it is"
        ))),
        (several, _) => {
            let several = several.iter().map(|thing| format!("{} ({})", thing.id, thing.kind));
            Err(Failure(format!(
                "There are several called “{about}”. Give the id: {}",
                several.collect::<Vec<_>>().join(", ")
            )))
        }
    }
}

/// Makes sure that the sources say so, because nobody is there to ask. Answers since when it is like that.
async fn vouched(work: &Work, shelf: &Shelf, input: &SaveFieldInput) -> Result<Option<Timestamp>, Failure> {
    let account = &work.account;
    if input.says().is_empty() {
        return Err(Failure("Only people remove a detail. Save what is true now instead".into()));
    }
    if input.sources.is_empty() {
        return Err(Failure("Every detail rests on something here. Name it in sources".into()));
    }
    let mut since = None;
    for SourceInput { id, quote } in &input.sources {
        let id = id.trim();
        let known = match id.parse::<Uuid>() {
            Ok(id) => knowledge::evidence(account, shelf, id).await?,
            Err(_) => None,
        };
        let evidence = known.unwrap_or_else(|| Evidence::Unknown(id.to_owned()));
        let cite = Cite { evidence, quote: quote.clone() };
        let says = shelf.wiki.vouch(input.says(), &cite, shelf.is_private, &account.zone().await?).await?;
        since = since.max(says.at);
    }
    Ok(since)
}

/// Why there is nothing to save: the people who may know it can see it already, or what is there is from later. Nobody knows
/// of every document when it was true.
async fn already(
    account: &Account,
    audience: Audience,
    thing: Uuid,
    input: &SaveFieldInput,
    said: Option<Timestamp>,
) -> Result<Option<String>, Failure> {
    let zone = account.time_zone().await?;
    let mut places = vec![audience];
    if audience != Audience::Home {
        places.push(Audience::Home);
    }
    for place in places {
        let home = account.space(place).await?.home;
        let Some((is, since)) = hub_tables::says(&home, thing, &input.field, &zone).await.map_err(why)? else {
            continue;
        };
        if is.trim().to_lowercase() == input.says().to_lowercase() {
            return Ok(Some("This was saved already.".into()));
        }
        if place == audience && said.zip(since).is_none_or(|(said, since)| said <= since) {
            let since = match since {
                Some(since) => account.zone().await?.to_datetime(since).strftime(" since %-d %B %Y").to_string(),
                None => String::new(),
            };
            return Ok(Some(format!(
                "Nothing is changed. “{is}” is saved there{since}, and your source is not newer. If both can't be right, ask \
                 in questions on a page"
            )));
        }
    }
    Ok(None)
}

fn why(error: hub_tables::TableError) -> Failure {
    Failure(error.to_string())
}
