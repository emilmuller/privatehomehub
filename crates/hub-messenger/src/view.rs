//! What a person gets to see: letters put together into messages with their edits, reactions and answers.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use hub_protocol::{
    Circle, Extra, HubKey,
    ai::ChatAnswer,
    chats::{ChatOptions, Contact, PublicIdentity},
};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    content::{AiMark, AiModels, Attachment, CallEnd, Content, Event, Item, Poll, What},
    core::{ChatRow, Job, Task},
    growing::Growing,
    identity::Address,
    state::{ChatKind, Emblem, MeetingLink, Member, MemberRole},
    whereabouts::{Shares, Sharing},
};

/// Everything there is to see at one moment. Cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct View {
    /// Everybody on this hub, also those who are not in any chat.
    pub contacts: Arc<Vec<Contact>>,
    /// The newest first.
    pub chats: Vec<Arc<ChatView>>,
    /// False until the hub has answered for the first time, and while it is out of reach.
    pub online: bool,
}

impl View {
    pub fn chat(&self, id: Uuid) -> Option<&Arc<ChatView>> {
        self.chats.iter().find(|chat| chat.id == id)
    }

    /// Everybody who shares where they are at this moment, in any chat.
    pub fn sharing(&self, now: Timestamp) -> impl Iterator<Item = (&Arc<ChatView>, &Message, &Sharing)> {
        self.chats.iter().flat_map(move |chat| {
            chat.messages.iter().filter_map(move |message| match &message.body {
                Body::Location { sharing, .. } if !sharing.is_over(now) => Some((chat, message, sharing)),
                _ => None,
            })
        })
    }

    /// How many messages this person has not seen, in all chats that are not muted.
    pub fn unread(&self) -> usize {
        self.unread_in_each().map(|(_, unread)| unread).sum()
    }

    /// The same for each of those chats.
    pub fn unread_in_each(&self) -> impl Iterator<Item = (Uuid, usize)> {
        let now = Timestamp::now();
        self.chats.iter().filter(move |chat| !chat.options.is_muted(now)).map(|chat| (chat.id, chat.unread))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChatView {
    pub id: Uuid,
    pub kind: ChatKind,
    /// The name of the group, of the other person, or of those in a group without a name.
    pub title: String,
    pub emblem: Emblem,
    /// The group at home that shares more than this chat.
    pub group: Option<GroupView>,
    /// The other home whose group it is. Only the people there can give it another name.
    pub guest_of: Option<HubKey>,
    /// The person who looks at this comes last.
    pub members: Vec<MemberView>,
    /// The homes with people in the chat. That of the person who looks at this comes first.
    pub homes: Vec<HomeView>,
    /// With this, people without an account can ask to join the calls of the chat.
    pub link: Option<MeetingLink>,
    pub messages: Arc<Vec<Message>>,
    /// The memos that somebody here took back.
    pub forgotten: Vec<Uuid>,
    /// Which models the AIs use here, as they said themselves.
    pub ai_models: HashMap<Address, AiModels>,
    /// What the AIs are writing right now. Each of these messages gets the same id. AIs also see it when another one is
    /// thinking about whether to say something, and then there is no answer in it.
    pub growing: Vec<Message>,
    /// How many messages this person has not seen.
    pub unread: usize,
    /// The number of the newest letter this person has seen.
    pub read: i64,
    /// Whether this person has pinned or muted it.
    pub options: ChatOptions,
    /// This person is not in the chat any more and can only look back.
    pub gone: bool,
    /// It was started on this device, and the hub does not know it yet.
    pub is_new: bool,
    /// An admin with a newer app gave the group rules that this version does not know, so it cannot be changed here.
    pub has_other_rules: bool,
    /// The home that keeps the chat. Only people of this one, of that one, and whom it knows can come in.
    pub keeper: HubKey,
    /// The home that keeps the chat does not answer, so what is written waits on this device. Its name.
    pub waits_for: Option<String>,
    /// This person is a child and needs permission to chat with these. Until then, nothing goes out or comes in.
    pub locked: Option<Vec<Address>>,
    /// When something last happened.
    pub at: Timestamp,
}

impl ChatView {
    pub fn has_ai(&self) -> bool {
        self.ais().next().is_some()
    }

    /// That of the home of the person who looks at this comes first.
    pub fn ais(&self) -> impl Iterator<Item = &MemberView> {
        self.homes.iter().filter_map(|home| match home.ai {
            HomeAi::Here(ai) => self.member(ai),
            _ => None,
        })
    }

    /// The home of the person who looks at this. `None` if they are not in the chat any more.
    pub fn my_home(&self) -> Option<&HomeView> {
        self.homes.iter().find(|home| home.is_mine)
    }

    /// The homes whose AI somebody wants in the chat, and which wait for the home of the person who looks at this.
    pub fn asks_me(&self) -> impl Iterator<Item = &HomeView> {
        let mine = self.my_home().map(|home| home.key).filter(|_| !self.gone);
        self.homes.iter().filter(move |home| match &home.ai {
            HomeAi::Asked { missing, .. } => mine.is_some_and(|mine| missing.contains(&mine)),
            _ => false,
        })
    }

    pub fn member(&self, address: Address) -> Option<&MemberView> {
        self.members.iter().find(|member| member.address == address)
    }

    /// Whether anybody lives in another home than the person who looks at this.
    pub fn has_guests(&self) -> bool {
        self.homes.len() > 1
    }

    /// Whether this person can change anything about the chat itself from here.
    pub fn can_be_changed(&self) -> bool {
        !self.gone && !self.has_other_rules
    }

    pub fn me(&self) -> Option<&MemberView> {
        self.members.iter().find(|member| member.is_me)
    }
}

/// The group at the home of the person who looks at a chat, for which the chat is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupView {
    pub id: Uuid,
    /// People of the group whom nobody in the chat has let in. That happens if somebody added them without an app that knows
    /// the chat, such as through the AI.
    pub missing: Vec<Uuid>,
    /// People who come in as soon as they have opened the app for the first time.
    pub waiting: Vec<Uuid>,
}

/// A home with people in the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeView {
    pub key: HubKey,
    pub name: String,
    pub is_mine: bool,
    pub ai: HomeAi,
}

/// How it is with the AI of a home in a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeAi {
    Not,
    /// It comes in as soon as somebody of each of the `missing` homes has agreed.
    Asked {
        by: Address,
        missing: Vec<HubKey>,
    },
    Here(Address),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemberView {
    pub address: Address,
    /// What this hub knows the person by. `None` for the AI, and for people of homes that this one is not connected with.
    pub person: Option<Uuid>,
    pub name: String,
    /// What their home is called, if it is another one.
    pub home: Option<String>,
    pub reach: Reach,
    pub role: MemberRole,
    pub is_me: bool,
    /// The number of the newest letter this person has seen.
    pub read: i64,
    pub identity: PublicIdentity,
}

/// Whether something that is sent gets to somebody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Here,
    /// The hub of their home does not answer at the moment. It gets everything once it is back.
    Away,
    /// Their home is not connected any more.
    Cut,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: Uuid,
    /// `None` while it is on its way to the hub.
    pub number: Option<i64>,
    pub at: Timestamp,
    pub from: Address,
    /// `None` for the AI, and for people of homes that this one is not connected with.
    pub person: Option<Uuid>,
    /// Who that is, by the name they have now.
    pub name: String,
    /// What their home is called, if it is another one.
    pub home: Option<String>,
    pub is_mine: bool,
    pub is_ai: bool,
    /// Sent a second time, because the hub was restored from a backup that did not have it.
    pub again: bool,
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Text {
        text: String,
        edited: bool,
        answers: Option<Quote>,
        files: Vec<Attachment>,
        /// Set for what an AI said, with everything it showed on the way. Its words are in `text`, too.
        answer: Option<Arc<ChatAnswer>>,
        /// Every emoji with those who chose it.
        reactions: Vec<(String, Vec<Address>)>,
        /// What people can choose, if it asks them.
        poll: Option<PollView>,
        /// What the AIs keep of it.
        kept: Vec<Kept>,
        /// What is said in its voice messages, by the id of the file, once an AI has written it down.
        heard: Vec<(Uuid, String)>,
        /// What else is in it that this version does not know, in the words of whoever sent it.
        unknown: Vec<String>,
        delivery: Delivery,
    },
    /// Somebody shares, or shared, where they are.
    Location {
        sharing: Sharing,
        delivery: Delivery,
    },
    /// Somebody called, and it is over.
    Call {
        video: bool,
        end: CallEnd,
    },
    TakenBack,
    /// Something that happened to the chat.
    Event(Event),
    /// An AI uses other models than before, because somebody has chosen one or because others get to read something now.
    AiModels {
        models: AiModels,
        /// The name of the person who has chosen it.
        by: Option<String>,
    },
    /// Sealed with keys this device never had.
    Unreadable,
    /// Something that this version does not know, and its app did not say what it is.
    Unknown,
}

/// A poll as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollView {
    /// Each with those who chose it.
    pub options: Vec<(String, Vec<Address>)>,
    /// Whether everybody can choose more than one.
    pub several: bool,
}

impl PollView {
    fn new(Poll { options, several }: Poll) -> Self {
        Self { options: options.into_iter().map(|option| (option, Vec::new())).collect(), several }
    }

    /// The places of what somebody chose.
    pub fn chosen_by(&self, who: Address) -> Vec<usize> {
        let mine = self.options.iter().enumerate().filter(|(_, (_, people))| people.contains(&who));
        mine.map(|(place, _)| place).collect()
    }

    /// What somebody has chosen after a click on one of the options. The same one again takes it away.
    pub fn after_click(&self, who: Address, place: usize) -> Vec<usize> {
        let mut chosen = self.chosen_by(who);
        match chosen.iter().position(|other| *other == place) {
            Some(at) => drop(chosen.remove(at)),
            None if self.several => chosen.push(place),
            None => chosen = vec![place],
        }
        chosen
    }

    /// How many people have voted.
    pub fn voters(&self) -> usize {
        self.options.iter().flat_map(|(_, people)| people).collect::<HashSet<_>>().len()
    }

    /// A line for each option, with who chose it.
    pub fn in_words(&self, chat: &ChatView) -> String {
        let name = |who: &Address| chat.member(*who).map_or("someone who left", |member| member.name.as_str());
        let lines = self.options.iter().map(|(option, people)| match people.as_slice() {
            [] => format!("• {option}"),
            people => format!("• {option}: {}", people.iter().map(name).collect::<Vec<_>>().join(", ")),
        });
        lines.collect::<Vec<_>>().join("\n")
    }

    fn vote(&mut self, who: Address, options: &[usize]) {
        let most = if self.several { options.len() } else { 1 };
        for (place, (_, people)) in self.options.iter_mut().enumerate() {
            people.retain(|person| *person != who);
            if options.iter().take(most).any(|option| *option == place) {
                people.push(who);
            }
        }
    }
}

/// Something that an AI has made a memo of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub memo: Uuid,
    /// The AI that keeps it, for the people of its home.
    pub by: Address,
    pub text: String,
}

/// The beginning of the message that another one answers.
#[derive(Debug, Clone, PartialEq)]
pub struct Quote {
    pub message: Uuid,
    pub name: String,
    pub text: String,
}

/// How far one's own message has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    OnItsWay,
    Failed,
    Sent,
    /// Everybody has seen it.
    Read,
}

/// Names people by what the hub calls them now, and those it does not know by what they are called in the chat.
pub(crate) struct Names<'a> {
    pub contacts: &'a [Contact],
    pub row: &'a ChatRow,
    pub me: Address,
    /// The group at this home whose chat it is, as the hub knows it.
    pub group: Option<&'a Circle>,
    /// People of the group whom this device is about to let in.
    pub coming: Vec<Uuid>,
}

impl Names<'_> {
    fn contact(&self, address: Address) -> Option<&Contact> {
        self.contacts.iter().find(|contact| contact.address == address)
    }

    /// What the home of a member is called, if it is another one.
    fn other_home_of(&self, member: &Member) -> Option<String> {
        let home = || self.contact(member.address).map_or(&member.home, |contact| &contact.home).clone();
        (member.address.home != self.me.home).then(home)
    }

    fn group(&self) -> Option<GroupView> {
        let known = self.row.state.group.as_ref().filter(|group| group.home == self.me.home)?;
        let persons = |address| self.contact(address).and_then(|contact| contact.person);
        let here: Vec<Uuid> = self.row.state.members.iter().filter_map(|member| persons(member.address)).collect();
        // Without a name, it is always about the same people.
        let named = self.group.filter(|group| group.name.is_some());
        let mut missing = named.map(|group| group.people.clone()).unwrap_or_default();
        missing.retain(|person| ![&here, &known.waiting, &self.coming].iter().any(|others| others.contains(person)));
        Some(GroupView { id: known.id, missing, waiting: known.waiting.clone() })
    }

    /// The homes with people in the chat, this one first.
    fn homes(&self) -> Vec<HomeView> {
        let state = &self.row.state;
        let all = state.homes();
        let ai = |home: HubKey| match (state.ai_of(home), state.asked_for(home)) {
            (Some(ai), _) => HomeAi::Here(ai.address),
            (None, Some(asked)) => {
                let missing = all.iter().filter(|home| !asked.agreed.contains(home)).copied().collect();
                HomeAi::Asked { by: asked.by, missing }
            }
            (None, None) => HomeAi::Not,
        };
        let mut homes: Vec<_> = all
            .iter()
            .map(|&key| HomeView {
                key,
                name: self.home_with(key).unwrap_or_default(),
                is_mine: key == self.me.home,
                ai: ai(key),
            })
            .collect();
        homes.sort_by_cached_key(|home| (!home.is_mine, home.name.to_lowercase(), home.key));
        homes
    }

    fn home_with(&self, key: HubKey) -> Option<String> {
        let contact = self.contacts.iter().find(|contact| contact.address.home == key);
        let member = || self.row.state.members.iter().find(|member| member.address.home == key);
        contact.map(|contact| contact.home.clone()).or_else(|| member().map(|member| member.home.clone()))
    }

    pub fn of(&self, address: Address) -> String {
        match (self.contact(address), self.row.state.member(address)) {
            (Some(contact), _) => contact.name.clone(),
            (None, Some(member)) => member.name.clone(),
            (None, None) => "Someone".into(),
        }
    }
}

pub(crate) fn chat<'a>(
    names: &Names<'_>,
    items: &BTreeMap<(i64, Uuid), Item>,
    jobs: impl Iterator<Item = &'a Job>,
    shares: &Shares,
) -> ChatView {
    let (row, me) = (names.row, names.me);
    let hub_member = |address: Address| {
        row.hub.as_ref().and_then(|chat| chat.members.iter().find(|member| member.address == address))
    };
    let mut members: Vec<MemberView> = row
        .state
        .members
        .iter()
        .map(|member| MemberView {
            address: member.address,
            person: names.contact(member.address).and_then(|contact| contact.person),
            name: names.of(member.address),
            home: names.other_home_of(member),
            reach: match &row.hub {
                Some(hub) if hub.away.contains(&member.address.home) => Reach::Away,
                Some(_) if hub_member(member.address).is_none() && !row.gone => Reach::Cut,
                _ => Reach::Here,
            },
            role: member.role,
            is_me: member.address == me,
            read: hub_member(member.address).map_or(0, |member| member.read),
            identity: member.identity.clone(),
        })
        .collect();
    members.sort_by_key(|member| (member.is_me, member.role == MemberRole::Ai, member.name.to_lowercase()));

    let title = if row.state.title.is_empty() {
        let others = members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai);
        let others: Vec<&str> = others
            .map(|member| match row.state.kind {
                ChatKind::Direct => member.name.as_str(),
                ChatKind::Group => member.name.split(' ').next().unwrap_or_default(),
            })
            .collect();
        if others.is_empty() { "Just you".into() } else { others.join(", ") }
    } else {
        row.state.title.clone()
    };

    // AIs answer at once or never, so they do not count.
    let read_by_all = members
        .iter()
        .filter(|member| !member.is_me && member.role != MemberRole::Ai)
        .map(|member| member.read)
        .min()
        .unwrap_or(i64::MAX);
    let read = members.iter().find(|member| member.is_me).map_or(0, |member| member.read).max(row.read);
    let Folded { messages, forgotten, ai_models } = messages(names, items, jobs, shares, read_by_all);
    let is_new = |message: &&Message| {
        !message.is_mine
            && message.number.is_some_and(|number| number > read)
            && matches!(
                message.body,
                Body::Text { .. }
                    | Body::Location { .. }
                    | Body::Call { end: CallEnd::Missed, .. }
                    | Body::Unreadable
                    | Body::Unknown
            )
    };
    // The same on all devices, also on one that has only now come in. Before it is in, it doesn't know better.
    let quiet_since = Some(row.state.changed).filter(|changed| *changed != Timestamp::default()).unwrap_or(row.since);
    ChatView {
        id: row.id,
        kind: row.state.kind,
        title,
        emblem: row.state.emblem(),
        link: row.state.link.clone().filter(|_| !row.gone),
        group: names.group(),
        guest_of: row.state.group.as_ref().map(|group| group.home).filter(|home| *home != me.home),
        members,
        homes: names.homes(),
        unread: if row.gone { 0 } else { messages.iter().filter(is_new).count() },
        read,
        options: row.hub.as_ref().filter(|_| !row.gone).map(|hub| hub.options).unwrap_or_default(),
        gone: row.gone,
        is_new: row.start.is_some(),
        has_other_rules: !row.state.has_known_rules(),
        keeper: match (&row.hub, &row.start) {
            (Some(hub), _) => hub.keeper,
            (None, start) => start.as_ref().map_or(me.home, |start| start.keeper),
        },
        locked: row.locked_for(me),
        waits_for: (row.hub.as_ref().filter(|hub| hub.is_out_of_reach()))
            .and_then(|hub| names.home_with(hub.keeper))
            .filter(|_| !row.gone),
        at: messages.last().map_or(quiet_since, |message| message.at),
        messages: messages.into(),
        forgotten,
        ai_models,
        growing: Vec::new(),
    }
}

struct Folded {
    messages: Vec<Message>,
    forgotten: Vec<Uuid>,
    ai_models: HashMap<Address, AiModels>,
}

fn messages<'a>(
    names: &Names<'_>,
    items: &BTreeMap<(i64, Uuid), Item>,
    jobs: impl Iterator<Item = &'a Job>,
    shares: &Shares,
    read_by_all: i64,
) -> Folded {
    let mut all = Folding {
        names,
        shares,
        read_by_all,
        ais: ais_that_were_here(items),
        messages: Vec::new(),
        places: HashMap::new(),
        forgotten: Vec::new(),
        ai_models: HashMap::new(),
    };
    for item in items.values() {
        match &item.what {
            What::Said(content) => {
                all.add(item.letter, Some(item.number), item.at, item.from, content, false);
            }
            What::Happened(events) => {
                for event in events {
                    all.push(item.letter, Some(item.number), item.at, item.from, Body::Event(event.clone()));
                }
            }
            What::Unreadable => all.push(item.letter, Some(item.number), item.at, item.from, Body::Unreadable),
            What::Unknown(_) => all.push(item.letter, Some(item.number), item.at, item.from, Body::Unknown),
        }
    }
    for message in &mut all.messages {
        message.again = message.number.is_some_and(|number| items[&(number, message.id)].again);
    }
    for job in jobs {
        if let Task::Say(content) = &job.task {
            all.add(job.id, None, job.at, names.me, content, job.failed);
        }
    }
    Folded { messages: all.messages, forgotten: all.forgotten, ai_models: all.ai_models }
}

struct Folding<'a> {
    names: &'a Names<'a>,
    shares: &'a Shares,
    read_by_all: i64,
    /// Also those that are not in the chat any more.
    ais: HashMap<Address, &'a AiMark>,
    messages: Vec<Message>,
    /// Where each message is, for those that come later and are about it.
    places: HashMap<Uuid, usize>,
    forgotten: Vec<Uuid>,
    ai_models: HashMap<Address, AiModels>,
}

impl Folding<'_> {
    fn is_ai(&self, who: Address) -> bool {
        self.names.row.state.is_ai(who)
            || self.ais.contains_key(&who)
            || self.names.contact(who).is_some_and(Contact::is_ai)
    }

    fn push(&mut self, id: Uuid, number: Option<i64>, at: Timestamp, from: Address, body: Body) {
        let is_ai = self.is_ai(from);
        let person = self.names.contact(from).and_then(|contact| contact.person);
        let (member, mark) = (self.names.row.state.member(from), self.ais.get(&from));
        let (name, home) = match (member, mark) {
            (None, Some(ai)) if from.home != self.names.me.home => (ai.name.clone(), Some(ai.home.clone())),
            _ => (self.names.of(from), member.and_then(|member| self.names.other_home_of(member))),
        };
        let is_mine = from == self.names.me;
        self.places.insert(id, self.messages.len());
        self.messages.push(Message { id, number, at, from, person, name, home, is_mine, is_ai, again: false, body });
    }

    fn add(&mut self, id: Uuid, number: Option<i64>, at: Timestamp, from: Address, content: &Content, failed: bool) {
        let delivery = match number {
            None if failed => Delivery::Failed,
            None => Delivery::OnItsWay,
            Some(number) if number <= self.read_by_all => Delivery::Read,
            Some(_) => Delivery::Sent,
        };
        match content {
            Content::Text(said) => {
                let answers = said.answers.and_then(|message| self.quote(message));
                let mut extras = Extra::checked(said.extras.clone());
                let place = extras.iter().position(|extra| Poll::read(extra).is_some());
                let poll = place.and_then(|place| Poll::read(&extras.remove(place))).map(PollView::new);
                let body = Body::Text {
                    text: said.text.clone(),
                    edited: false,
                    answers,
                    files: said.files.clone(),
                    answer: None,
                    reactions: Vec::new(),
                    poll,
                    kept: Vec::new(),
                    heard: Vec::new(),
                    unknown: extras.into_iter().map(|extra| extra.text).collect(),
                    delivery,
                };
                self.push(id, number, at, from, body);
            }
            Content::Reply { answers, reply } => {
                let answers = answers.and_then(|message| self.quote(message));
                self.push(id, number, at, from, replied(answers, reply, delivery));
            }
            Content::Edit { message, text: new } => {
                if let Some(Body::Text { text, edited, .. }) = self.body_of(*message, Some(from)) {
                    text.clone_from(new);
                    *edited = true;
                }
            }
            Content::TakeBack { message } => {
                if let Some(body) = self.body_of(*message, Some(from)) {
                    *body = Body::TakenBack;
                }
            }
            Content::React { message, emoji } => {
                if let Some(Body::Text { reactions, .. }) = self.body_of(*message, None) {
                    for (_, people) in reactions.iter_mut() {
                        people.retain(|person| *person != from);
                    }
                    if let Some(emoji) = emoji {
                        match reactions.iter_mut().find(|(other, _)| other == emoji) {
                            Some((_, people)) => people.push(from),
                            None => reactions.push((emoji.clone(), vec![from])),
                        }
                    }
                    reactions.retain(|(_, people)| !people.is_empty());
                }
            }
            Content::Vote { message, options, .. } => {
                if let Some(Body::Text { poll: Some(poll), .. }) = self.body_of(*message, None) {
                    poll.vote(from, options);
                }
            }
            Content::Location(_) => self.location(id, id, number, at, from, delivery),
            Content::LocationAgain { share, .. } => self.location(*share, id, number, at, from, delivery),
            Content::Call { video, end } => self.push(id, number, at, from, Body::Call { video: *video, end: *end }),
            Content::Kept { message, memo, text } => {
                // Nobody else can make it look as if an AI had noted something down.
                if self.is_ai(from)
                    && !self.forgotten.contains(memo)
                    && let Some(Body::Text { kept, .. }) = self.body_of(*message, None)
                    && kept.iter().all(|known| known.memo != *memo)
                {
                    kept.push(Kept { memo: *memo, by: from, text: text.clone() });
                }
            }
            Content::Heard { message, file, text } => {
                // Nobody can put words in somebody else's mouth.
                if self.is_ai(from)
                    && let Some(Body::Text { files, heard, .. }) = self.body_of(*message, None)
                    && files.iter().any(|known| known.id == *file)
                    && heard.iter().all(|(known, _)| known != file)
                {
                    heard.push((*file, text.clone()));
                }
            }
            Content::Forget { memo } => {
                for message in &mut self.messages {
                    if let Body::Text { kept, .. } = &mut message.body {
                        kept.retain(|known| known.memo != *memo);
                    }
                }
                if !self.forgotten.contains(memo) {
                    self.forgotten.push(*memo);
                }
            }
            Content::AiModels(models) => {
                if self.is_ai(from) {
                    let before = self.ai_models.insert(from, models.clone());
                    // When it comes in, it says what it uses, which everybody finds with the members.
                    let has_other_readers = before.is_some_and(|before| before.sends_to != models.sends_to);
                    if models.by.is_some() || has_other_readers {
                        let by = models.by.map(|by| self.names.of(by));
                        self.push(id, number, at, from, Body::AiModels { models: models.clone(), by });
                    }
                }
            }
            Content::LocationUntil { .. }
            | Content::LocationForAi { .. }
            | Content::LocationEnds { .. }
            | Content::Leave => {}
            Content::Unknown(all) => match all["text"].as_str() {
                Some(words) if words.trim().is_empty() => {}
                Some(words) => {
                    let body = Body::Text {
                        text: String::new(),
                        edited: false,
                        answers: None,
                        files: Vec::new(),
                        answer: None,
                        reactions: Vec::new(),
                        poll: None,
                        kept: Vec::new(),
                        heard: Vec::new(),
                        unknown: vec![words.into()],
                        delivery,
                    };
                    self.push(id, number, at, from, body);
                }
                None => self.push(id, number, at, from, Body::Unknown),
            },
        }
    }

    /// A share is in the chat once, where whoever looks has first heard of it.
    fn location(
        &mut self,
        share: Uuid,
        letter: Uuid,
        number: Option<i64>,
        at: Timestamp,
        from: Address,
        delivery: Delivery,
    ) {
        let Some(known) = self.shares.get(&share).filter(|_| !self.places.contains_key(&share)) else { return };
        self.push(letter, number, at, from, Body::Location { sharing: known.sharing.clone(), delivery });
        self.places.insert(share, self.messages.len() - 1);
    }

    /// The body of an earlier message, if `by` wrote it.
    fn body_of(&mut self, message: Uuid, by: Option<Address>) -> Option<&mut Body> {
        let message = self.messages.get_mut(*self.places.get(&message)?)?;
        by.is_none_or(|by| by == message.from).then_some(&mut message.body)
    }

    fn quote(&self, message: Uuid) -> Option<Quote> {
        quote(self.messages.get(*self.places.get(&message)?)?)
    }
}

/// By what everybody saw when they came and went.
fn ais_that_were_here(items: &BTreeMap<(i64, Uuid), Item>) -> HashMap<Address, &AiMark> {
    let events = items.values().filter_map(|item| match &item.what {
        What::Happened(events) => Some(events),
        _ => None,
    });
    let marks = events.flatten().filter_map(|event| match event {
        Event::AiCame { ai, .. } | Event::AiWent { ai, .. } => ai.as_ref(),
        _ => None,
    });
    marks.map(|ai| (ai.address, ai)).collect()
}

fn quote(original: &Message) -> Option<Quote> {
    let text = match &original.body {
        Body::Text { text, files, unknown, .. } if text.is_empty() => {
            files.first().map(|file| &file.name).or(unknown.first())?.clone()
        }
        Body::Text { text, .. } => text.chars().take(200).collect(),
        _ => return None,
    };
    Some(Quote { message: original.id, name: original.name.clone(), text })
}

fn replied(answers: Option<Quote>, reply: &ChatAnswer, delivery: Delivery) -> Body {
    Body::Text {
        text: reply.text(),
        edited: false,
        answers,
        files: Vec::new(),
        answer: Some(Arc::new(reply.clone())),
        reactions: Vec::new(),
        poll: None,
        kept: Vec::new(),
        heard: Vec::new(),
        unknown: Vec::new(),
        delivery,
    }
}

/// The same chat with what the AIs are writing.
pub(crate) fn with_growing(chat: &ChatView, growing: Vec<(Uuid, &Growing)>) -> ChatView {
    let growing = growing.into_iter().map(|(id, one)| {
        let about = one.answers.and_then(|about| chat.messages.iter().rfind(|message| message.id == about));
        let mut body = replied(about.and_then(quote), &one.reply, Delivery::OnItsWay);
        if let Body::Text { answer, .. } = &mut body {
            answer.take_if(|_| one.is_open);
        }
        Message {
            id,
            number: None,
            at: one.since,
            from: one.from,
            person: None,
            name: chat.member(one.from).map(|member| member.name.clone()).unwrap_or_default(),
            home: chat.member(one.from).and_then(|member| member.home.clone()),
            is_mine: false,
            is_ai: true,
            again: false,
            body,
        }
    });
    ChatView { growing: growing.collect(), ..chat.clone() }
}
