//! Attaching files, emails, pages and web addresses to anything in the hub, so that people find them where they need them.
//!
//! An attachment only refers to something and lets nobody see more than before, see [`hub_attachments`]. So a ticket from
//! somebody's mailbox can be on an event of the family without a question: only they find out that it is there. What others
//! would see goes the same way as every other change that they see.

use std::{borrow::Cow, str::FromStr};

use hub_attachments::thing;
use hub_index::{Key, Reader};
use hub_protocol::{
    Audience,
    ai::Area,
    attachments::{Attachable, Attached, Attachment, Attachments, ChangeAttachments},
    search::{Found, Named},
};
use hub_words::shortened;
use jiff::tz::TimeZone;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Request, Spot, Work, event, find, has_mail,
    loose::{self, FileId},
    mail, sharing, web,
};
use crate::{account::WorksFor, backs::Back, clock, groups::Names, secrecy::Secrecy};

/// What events are called in the search.
const EVENT: &str = "event";

const LONGEST_NAME: usize = 200;

/// Something to attach, written the way other tools show it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum What {
    Id(FileId),
    Web { address: String, title: String },
}

impl FromStr for What {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let text = text.trim();
        // Models write a page with its name like this.
        let link = text.strip_prefix('[').and_then(|rest| rest.strip_suffix(')'));
        let (title, address) = link.and_then(|rest| rest.rsplit_once("](")).unwrap_or(("", text));
        if web::is_address(address) {
            return Ok(Self::Web { address: address.trim().into(), title: title.trim().into() });
        }
        text.parse().map(Self::Id).map_err(|_| {
            format!("“{text}” is neither an id that another tool gave you nor a web address that begins with https://")
        })
    }
}

impl TryFrom<String> for What {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl JsonSchema for What {
    fn schema_name() -> Cow<'static, str> {
        "Attachment".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// Something that somebody can attach, once the hub knows what it is.
enum Item {
    There(Found),
    /// It came with an email or was sent in a chat, and has to be saved first.
    Loose(FileId, loose::Found),
    Web {
        address: String,
        title: String,
    },
}

impl Item {
    async fn find(work: &Work, reader: &Reader, what: &What, zone: &TimeZone) -> Result<Self, Failure> {
        let id = match what {
            What::Web { address, title } => return Ok(Self::Web { address: address.clone(), title: title.clone() }),
            What::Id(id) => *id,
        };
        if let FileId::Id(id) = id
            && let Some(found) = found(work, reader, id).await?
        {
            return Ok(Self::There(found));
        }
        let is_here = !work.is_elsewhere() && !work.is_tidying();
        // The search knows single emails, and the AI also the conversations that they are in.
        if let FileId::Id(id) = id
            && is_here
            && has_mail(&work.account)
            && let Some(newest) = mail::newest(work, id).await?
            && let Some(found) = found(work, reader, newest).await?
        {
            return Ok(Self::There(found));
        }
        let loose = if is_here { loose::find(work, id, zone).await? } else { None };
        let loose = loose.ok_or_else(|| Failure(format!("There is nothing with the id {id}")))?;
        if !matches!(work.account.works_for, WorksFor::Person { .. }) {
            let why = "is not saved in the hub yet. Whoever wants to attach it saves it first";
            return Err(Failure(format!("“{}” {why}", shortened(&loose.name, LONGEST_NAME))));
        }
        Ok(Self::Loose(id, loose))
    }

    fn name(&self) -> String {
        let name = match self {
            Self::There(found) => &found.title,
            Self::Loose(_, found) => &found.name,
            Self::Web { address, title } if title.is_empty() => return shortened(address, LONGEST_NAME),
            Self::Web { address, title } => {
                return format!("“{}” ({})", shortened(title, LONGEST_NAME), shortened(address, LONGEST_NAME));
            }
        };
        format!("“{}”", shortened(name, LONGEST_NAME))
    }

    /// Who will see it on something that these people see.
    fn audience(&self, place: Audience) -> Audience {
        match self {
            Self::There(found) => place.and(found.audience),
            // It is saved where only they see it.
            Self::Loose(..) => Audience::Private,
            Self::Web { .. } => place,
        }
    }
}

/// What somebody wants to have attached.
#[derive(Default)]
pub struct Wanted(Vec<Item>);

impl Wanted {
    pub async fn find(work: &Work, all: &[What]) -> Result<Self, Failure> {
        if all.is_empty() {
            return Ok(Self::default());
        }
        let (reader, zone) = (find::reader(work).await?, mail::zone(work).await?);
        let mut items = Vec::new();
        for what in all {
            items.push(Item::find(work, &reader, what, &zone).await?);
        }
        Ok(Self(items))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The names of those that others will see on something that is for these people. That there is something else is
    /// nobody's business.
    pub fn seen_by_others(&self, place: Audience) -> Vec<String> {
        let others = self.0.iter().filter(|item| item.audience(place) != Audience::Private);
        others.map(Item::name).collect()
    }

    pub fn names(&self) -> Vec<String> {
        self.0.iter().map(Item::name).collect()
    }

    /// Saves what is not in the hub yet. Returns what to attach, and what the AI has to know about it.
    pub async fn saved(self, work: &Work) -> Result<(ChangeAttachments, Vec<String>), Failure> {
        let (mut add, mut said) = (Vec::new(), Vec::new());
        for item in self.0 {
            add.push(match item {
                Item::There(found) => Attachable::Thing(Named { source: found.source, id: found.id }),
                Item::Web { address, title } => Attachable::Web { address, title },
                Item::Loose(id, found) => {
                    let kept = loose::keep(work, id, &found).await?;
                    said.push(loose::said_of(&found.name, &kept));
                    Attachable::file(kept.file.id)
                }
            });
        }
        Ok((ChangeAttachments::add(add), said))
    }
}

/// Something that the AI can find, by its id.
async fn found(work: &Work, reader: &Reader, id: Uuid) -> Result<Option<Found>, Failure> {
    let index = &work.account.hub.index;
    let Some(key) = index.named(reader, id).await else { return Ok(None) };
    Ok(index.shown(reader, std::slice::from_ref(&key)).await?.remove(&key))
}

/// Lets people undo it together with everything else that the conversation did.
pub async fn can_go_back(work: &Work, attached: Vec<(Key, ChangeAttachments)>) -> Result<(), Failure> {
    for (to, change) in attached.into_iter().filter(|(_, change)| !change.is_empty()) {
        let to = Named { source: to.source.to_string(), id: to.id };
        // Activity knows it from the attachments themselves.
        work.can_go_back(Back::Attachments { to, change }, vec![]).await?;
    }
    Ok(())
}

/// What is attached to something, for the AI, and who else may know.
pub fn listed(all: &[Attachment], names: &Names) -> (Vec<String>, Secrecy) {
    let line = |one: &Attachment| {
        let who = match one.audience {
            Audience::Home => String::new(),
            Audience::Private => ", private".into(),
            circle => format!(", only for {}", names.of(circle)),
        };
        match &one.what {
            Attached::Thing(found) => format!("{}{who}", in_short(found)),
            Attached::Web { address, title } if title.is_empty() => format!("{address}{who}"),
            Attached::Web { address, title } => format!("“{}” ({address}){who}", shortened(title, LONGEST_NAME)),
        }
    };
    (all.iter().map(line).collect(), all.iter().map(|one| one.audience).collect())
}

fn in_short(found: &Found) -> String {
    format!("“{}” ({}, id {})", shortened(&found.title, LONGEST_NAME), found.kind, found.id)
}

/// What is attached to something, and what it is attached to, for whoever opens it. Nothing if there is nothing.
pub async fn around(work: &Work, id: Uuid) -> Result<Option<(String, Secrecy)>, Failure> {
    let account = &work.account;
    let reader = find::reader(work).await?;
    let Some(key) = account.hub.index.named(&reader, id).await else { return Ok(None) };
    let Attachments { attachments, attached_to } = account.hub.linked.attachments.around(&reader, &key).await?;
    let mut lines = Vec::new();
    let (attached, mut secrecy) = listed(&attachments, &account.groups.names().await?);
    if !attached.is_empty() {
        lines.push(format!("[Attached to it: {}]", attached.join("; ")));
    }
    if !attached_to.is_empty() {
        let zone = mail::zone(work).await?;
        let line = |found: &Found| {
            let at = found.at.map(|at| format!(", {}", clock::written(at, &zone))).unwrap_or_default();
            in_short(found) + &at
        };
        secrecy = secrecy.and(attached_to.iter().map(|found| found.audience).collect());
        lines.push(format!("[It is attached to: {}]", attached_to.iter().map(line).collect::<Vec<_>>().join("; ")));
    }
    Ok((!lines.is_empty()).then(|| (lines.join("\n"), secrecy)))
}

#[derive(Deserialize, JsonSchema)]
pub struct AttachInput {
    /// The id of what it belongs to: an event, a contact, a file, an email, a wiki page or anything else that has one.
    to: Uuid,
    /// What that is called.
    title: String,
    /// Each is an id from another tool, also of a file in an email or a chat, or the address of a web page, which can have a
    /// name: [Check in](https://…).
    #[serde(default)]
    add: Vec<What>,
    /// The same way. It stays where it is and is only not attached any more.
    #[serde(default)]
    remove: Vec<What>,
}

/// What is about to happen.
struct Plan {
    reader: Reader,
    to: Found,
    add: Wanted,
    remove: Vec<Attachment>,
}

impl Plan {
    async fn new(work: &Work, input: &AttachInput) -> Result<Self, Failure> {
        if input.add.is_empty() && input.remove.is_empty() {
            return Err(Failure("Say in add or remove what to change".into()));
        }
        let reader = find::reader(work).await?;
        let to = found(work, &reader, input.to).await?;
        let to = to.ok_or_else(|| Failure(format!("There is nothing with the id {}", input.to)))?;
        let mut remove = Vec::new();
        if !input.remove.is_empty() {
            let attachments = &work.account.hub.linked.attachments;
            let there = attachments.to(&reader, &Key::new(to.source.clone(), to.id)).await?;
            for what in &input.remove {
                let is_it = |one: &&Attachment| match (what, &one.what) {
                    (What::Id(FileId::Id(id)), Attached::Thing(found)) => found.id == *id,
                    (What::Web { address, .. }, Attached::Web { address: other, .. }) => {
                        address.trim_end_matches('/') == other.trim_end_matches('/')
                    }
                    _ => false,
                };
                let Some(one) = there.iter().find(is_it) else {
                    let (all, _) = listed(&there, &work.account.groups.names().await?);
                    let all = if all.is_empty() { "nothing".into() } else { all.join("; ") };
                    return Err(Failure(format!("One of these is not attached to it. This is: {all}")));
                };
                remove.push(one.clone());
            }
        }
        Ok(Self { add: Wanted::find(work, &input.add).await?, reader, to, remove })
    }

    /// Everybody who will see that something is different.
    fn spots(&self) -> Vec<Spot> {
        let add = self.add.0.iter().map(|item| item.audience(self.to.audience));
        let mut spots: Vec<Spot> = Vec::new();
        for audience in add.chain(self.remove.iter().map(|one| one.audience)) {
            if !spots.contains(&audience.into()) {
                spots.push(audience.into());
            }
        }
        spots
    }
}

pub struct Attach;

impl Job for Attach {
    type Input = AttachInput;
    const NAME: &'static str = "attach";
    const ABOUT: &'static str = "Attaches files, photos, emails, wiki pages, anything else with an id, and web pages to \
        something in the hub, or removes them from it, so that people find them where they need them. Nothing is copied, \
        and nobody gets to see more than before: a private file on an event of the family is only there for whoever can \
        see the file. A file from an email or a chat is saved for the person first. For one time of an event that repeats, \
        use save_event with attachments.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Plans);

    fn title(input: &Self::Input) -> String {
        let title = shortened(&input.title, 80);
        match (&input.add[..], &input.remove[..]) {
            ([], _) => format!("Removing attachments from “{title}”"),
            ([_], []) => format!("Attaching something to “{title}”"),
            (_, []) => format!("Attaching {} items to “{title}”", input.add.len()),
            _ => format!("Changing the attachments of “{title}”"),
        }
    }

    fn cannot_undo(work: &Work, input: &Self::Input) -> Option<String> {
        let replaces = !input.remove.is_empty() && (work.talk.from_outside || !work.may_replace(Area::Plans));
        replaces.then(|| "This removes what someone attached".into())
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let plan = Plan::new(work, input).await?;
        let title = shortened(&plan.to.title, LONGEST_NAME);
        let mut details = plan.add.seen_by_others(plan.to.audience);
        let gone = plan.remove.iter().filter(|one| one.audience != Audience::Private);
        details.extend(gone.map(|one| format!("Remove “{}”", shortened(one.what.name(), LONGEST_NAME))));
        let question = |who: &str| match plan.add.is_empty() {
            true => format!("Remove this from “{title}” for {who}?"),
            false => format!("Attach this to “{title}”, where {who} can see it?"),
        };
        sharing(work, &plan.spots(), question, details.join("\n")).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let Plan { reader, to, add, remove } = Plan::new(work, &input).await?;
        let attachments = &account.hub.linked.attachments;
        let (mut change, mut said) = add.saved(work).await?;
        change.remove = remove.iter().map(|one| one.what.itself()).collect();
        let place = Key::new(to.source.clone(), to.id);
        // The times of an event that are different have attachments of their own.
        let is_event = place == thing(to.id) && to.kind == EVENT;
        let back = match is_event {
            true => event::change_attachments(work, &reader, to.id, &change).await?,
            false => {
                let done = attachments.change(&reader, account.user(), &place, &change).await?;
                vec![(place.clone(), done.back())]
            }
        };
        can_go_back(work, back).await?;
        let there = attachments.to(&reader, &place).await?;
        let (lines, secrecy) = listed(&there, &account.groups.names().await?);
        said.push(match lines.is_empty() {
            true => format!("Nothing is attached to “{}” any more.", to.title),
            false => format!("Attached to “{}” now:\n- {}", to.title, lines.join("\n- ")),
        });
        Ok(Output::new(said.join("\n"), secrecy.and(to.audience.into())))
    }
}
