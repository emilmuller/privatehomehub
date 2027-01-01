//! The AI as a member of chats.
//!
//! Chats are end-to-end encrypted, and the AI is no exception: it has an identity and a device of its own, everybody
//! sees it among the members, and it can only read chats it was let into. Its device runs on the hub, so in those
//! chats the hub can read along, and in all others it cannot.
//!
//! This crate brings two things together: `hub-messenger`, which opens and seals letters, and `hub-agent`, which
//! decides whether there is something to say.

mod models;
mod post;
mod routes;
mod shared;
mod turns;
mod voices;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context;
use hub_agent::{Agents, Amends, Happening, Kind, Located, Member, Minute, OtherAi, Room, Said, Shown, Spoken};
use hub_crypto::account::AccountKey;
use hub_live::{Live, To};
use hub_map::Spot;
use hub_messages::{AiRoom, AiWish, Messages, PositionForAi, Sender};
use hub_messenger::{Address, Body, ChatKind, ChatView, Content, Event, MemberRole, MemberView, Message, Messenger};
use hub_protocol::{
    Changed, Circle, HubKey,
    ai::{AnswerPart, ChatAnswer},
    chats::{CHATS, CONTACTS, POSITIONS, Writing},
};
use hub_vault::Vault;
use parking_lot::{Mutex, MutexGuard};
use tokio::{
    sync::{
        Mutex as Slow,
        broadcast::{Receiver, error::RecvError},
        watch,
    },
    task::JoinSet,
};
use uuid::Uuid;

use post::InHouse;
pub use routes::router;

/// People often send a thought in several pieces. The AI lets them finish.
const PAUSE: Duration = Duration::from_millis(900);
/// Even when somebody keeps writing, it does not wait any longer than this.
const LONGEST_PAUSE: Duration = Duration::from_secs(12);
const STILL_WRITING: Duration = Duration::from_secs(2);

/// An AI of another home that is not heard of for this long does not hold up the others any more. Between homes it can take
/// a moment until everybody has a message.
const PATIENCE: Duration = Duration::from_secs(8);
/// And neither does one that thinks for this long about whether there is anything to say.
const LONGEST_THOUGHT: Duration = Duration::from_secs(60);
const LOOK_AGAIN: Duration = Duration::from_secs(1);

const NO_ANSWER: &str = "Sorry, I can't answer right now. Something went wrong.";

/// Cheap to clone.
#[derive(Clone)]
pub struct ChatAi(Arc<Inner>);

struct Inner {
    messenger: Messenger<InHouse>,
    messages: Messages,
    /// What it is to those who keep the chats.
    me: Sender,
    agents: Agents,
    vault: Vault,
    live: Live,
    /// Chats in which it is listening or answering right now.
    busy: Mutex<HashSet<Uuid>>,
    turns: Mutex<JoinSet<()>>,
    rooms: Slow<HashMap<Uuid, AiRoom>>,
    /// Which model people want in each chat, where somebody has chosen one, and what the AI has told them about its models.
    wishes: Slow<HashMap<Uuid, AiWish>>,
    /// What each chat showed of what is kept from it, the last time that was compared with what is.
    shown: Slow<HashMap<Uuid, Shown>>,
    /// Voice messages that it is listening to right now.
    ears: Mutex<HashSet<Uuid>>,
}

impl ChatAi {
    /// `folder` holds what the AI's device remembers. If it is lost, a new device takes its place.
    pub async fn open(
        messages: Messages,
        agents: Agents,
        vault: Vault,
        live: Live,
        home: HubKey,
        key: AccountKey,
        folder: &Path,
    ) -> anyhow::Result<Self> {
        let account = account_of(&key);
        let device = device_in(folder)?;
        let address = Address { home, account };
        let me = Sender { address, device };
        let post = InHouse { messages: messages.clone(), me };
        let file = folder.join(format!("{device}.letters"));
        let messenger =
            Messenger::open(post, &file, address, device, &key).context("the AI's chats cannot be opened")?;
        let rooms = Slow::new(messages.ai_rooms().await?.into_iter().map(|room| (room.chat, room)).collect());
        let wishes = Slow::new(messages.ai_wishes().await?.into_iter().collect());
        let (busy, turns, shown, ears) = (Mutex::default(), Mutex::default(), Slow::default(), Mutex::default());
        let inner = Inner { messenger, messages, me, agents, vault, live, busy, turns, rooms, wishes, shown, ears };
        let this = Self(Arc::new(inner));
        this.0.agents.join(Arc::new(shared::SharedChats::new(&this)));
        Ok(this)
    }

    /// Takes part in chats, for as long as the hub runs.
    pub async fn work(self) {
        let (spoken, kept) = (self.0.agents.spoken(), self.0.agents.hear_what_is_kept());
        self.resume().await;
        let (letters, spoken, kept) = (self.0.messenger.run(), self.pass_on(spoken), self.minutes(kept));
        tokio::join!(letters, self.keep_up(), self.listen(), spoken, kept, self.catch_up());
    }

    async fn keep_up(&self) {
        let mut changes = self.0.live.listen(self.0.messenger.me().account, None);
        while let Some(changed) = changes.next().await {
            let changed = match changed {
                hub_live::Changed::Topics(topics) => Changed {
                    topics: Some(topics.iter().map(|topic| topic.to_string()).collect()),
                    measured: topics.measured().iter().map(|topic| topic.to_string()).collect(),
                },
                hub_live::Changed::Everything => Changed::EVERYTHING,
            };
            self.0.messenger.hear(&changed);
            if changed.concerns(&[POSITIONS, CHATS, CONTACTS])
                && let Err(error) = self.follow().await
            {
                tracing::error!("The AI does not know where people are: {error:#}");
            }
        }
    }

    /// Passes on where those are who let the AI know, and who may hear of it.
    async fn follow(&self) -> anyhow::Result<()> {
        let sealed = self.0.messages.positions_for_ai().await?;
        if sealed.is_empty() {
            self.0.agents.set_whereabouts(Vec::new());
            return Ok(());
        }
        let contacts = self.0.messages.contacts().await?;
        // Nobody from another home counts as somebody the AI works for, whatever they can see.
        let home = self.0.messenger.me().home;
        let person = |who: Address| contacts.iter().find(|contact| contact.address == who && who.home == home);
        let shared = sealed.into_iter().filter_map(|PositionForAi { chat, share, from, members, sealed }| {
            let opened = self.0.messenger.open_for_ai(chat, share, &sealed);
            let opened =
                opened.inspect_err(|error| tracing::warn!("A position for the AI does not open: {error}")).ok()?;
            let who = person(from)?;
            // Whoever left the chat since then does not count any more.
            let seen_by = opened.seen_by.iter().filter(|who| members.contains(who));
            let position = opened.position;
            Some(Located {
                who: who.person?,
                name: who.name.clone(),
                seen_by: seen_by.filter_map(|who| person(*who)?.person).collect(),
                until: opened.until,
                spot: Spot { latitude: position.latitude, longitude: position.longitude },
                accuracy: position.accuracy,
                speed: position.speed,
                at: position.at,
            })
        });
        self.0.agents.set_whereabouts(shared.collect());
        Ok(())
    }

    /// The AI goes on with what it planned in its chats.
    async fn resume(&self) {
        let view = self.0.messenger.view().borrow().clone();
        let mut rooms = Vec::new();
        for (chat, known) in self.0.rooms.lock().await.iter() {
            if let Some(chat) = view.chat(*chat).filter(|chat| !chat.gone && may_know(known, chat)) {
                match self.room(chat, known).await {
                    Ok(room) => rooms.push(room),
                    Err(error) => tracing::error!("The AI cannot go on in a chat: {error:#}"),
                }
            }
        }
        self.0.agents.resume_rooms(rooms).await;
    }

    async fn listen(&self) {
        let mut view = self.0.messenger.view();
        loop {
            let chats = view.borrow_and_update().chats.clone();
            for chat in chats {
                if chat.gone {
                    self.forget(chat.id).await;
                } else if last_number(&chat) > self.heard(chat.id).await {
                    self.attend(chat.id);
                }
            }
            if view.changed().await.is_err() {
                return;
            }
        }
    }

    async fn heard(&self, chat: Uuid) -> i64 {
        self.0.rooms.lock().await.get(&chat).map_or(0, |room| room.heard)
    }

    fn busy(&self) -> MutexGuard<'_, HashSet<Uuid>> {
        self.0.busy.lock()
    }

    fn turns(&self) -> MutexGuard<'_, JoinSet<()>> {
        self.0.turns.lock()
    }

    /// Stops in the middle of whatever it is doing. [`ChatAi::work`] has to be over already. Afterwards the file with
    /// its chats is closed, so that the next hub can open it.
    pub async fn stop(self) {
        let mut turns = std::mem::take(&mut *self.turns());
        turns.shutdown().await;
    }

    /// Listens to one chat until there is nothing new in it. The other chats do not wait for that.
    fn attend(&self, chat: Uuid) {
        if !self.busy().insert(chat) {
            return;
        }
        let this = self.clone();
        let mut turns = self.turns();
        while turns.try_join_next().is_some() {}
        turns.spawn(async move {
            loop {
                if let Err(error) = this.turn(chat).await {
                    tracing::warn!("The AI could not follow a chat: {error:#}");
                }
                // Somebody may have taken back what they said just when it was written down.
                this.agree(chat).await;
                let is_done = {
                    let heard = this.heard(chat).await;
                    let mut busy = this.busy();
                    let view = this.0.messenger.view().borrow().clone();
                    let is_done = view.chat(chat).is_none_or(|chat| chat.gone || last_number(chat) <= heard);
                    // While `busy` is locked, `listen` cannot find it busy and leave something for a turn that never
                    // comes.
                    if is_done {
                        busy.remove(&chat);
                    }
                    is_done
                };
                if is_done {
                    return;
                }
            }
        });
    }

    /// Lets people finish what they are writing.
    async fn pause(&self, chat: Uuid) {
        let start = Instant::now();
        tokio::time::sleep(PAUSE).await;
        while start.elapsed() < LONGEST_PAUSE {
            let is_writing = self.0.messenger.writing().borrow().iter().any(|(writing, until)| {
                let Writing { chat: other, .. } = writing;
                *other == chat && *until > Instant::now() + STILL_WRITING
            });
            if !is_writing {
                return;
            }
            tokio::time::sleep(PAUSE / 3).await;
        }
    }

    fn chat(&self, chat: Uuid) -> Option<Arc<ChatView>> {
        self.0.messenger.view().borrow().chat(chat).filter(|chat| !chat.gone).cloned()
    }

    /// Waits until the AIs of other homes that go first are done, and returns the chat as it is then, with the number
    /// up to which it is the turn of this one. `None` if it is not in the chat any more.
    async fn wait_for_turn(&self, id: Uuid, after: i64) -> Option<(Arc<ChatView>, i64)> {
        let me = self.0.messenger.me();
        let start = Instant::now();
        let mut view = self.0.messenger.view();
        let mut heard_of: HashMap<Address, Instant> = HashMap::new();
        let mut given_up = HashSet::new();
        loop {
            view.mark_unchanged();
            let chat = self.chat(id)?;
            if chat.ais().count() < 2 {
                let last = last_number(&chat);
                return Some((chat, last));
            }
            // What the others said has to be here before what they have read counts.
            let whole = self.0.messenger.up_to_date(id).or((start.elapsed() > LONGEST_THOUGHT).then_some(chat));
            if let Some(chat) = whole {
                let turn = turns::my_turn(&chat, me, after, &given_up);
                if turn.waits_for.is_empty() || turn.has_words {
                    return Some((chat, turn.until));
                }
                for ai in turn.waits_for {
                    let growing = chat.growing.iter().find(|message| message.from == ai);
                    let last = heard_of.entry(ai).or_insert_with(Instant::now);
                    if growing.is_some() {
                        *last = Instant::now();
                    }
                    let is_writing =
                        growing.is_some_and(|message| matches!(message.body, Body::Text { answer: Some(_), .. }));
                    if last.elapsed() > PATIENCE || (!is_writing && start.elapsed() > LONGEST_THOUGHT) {
                        given_up.insert(ai);
                        view.mark_changed();
                    }
                }
            }
            _ = tokio::time::timeout(LOOK_AGAIN, view.changed()).await;
        }
    }

    /// Listens to what is new in a chat and says something if there is something to say.
    async fn turn(&self, id: Uuid) -> anyhow::Result<()> {
        // The message that comes of it. Everybody sees it grow under the same id.
        let letter = Uuid::now_v7();
        if let Some(chat) = self.chat(id)
            && chat.ais().count() > 1
        {
            self.0.messenger.think(id, letter);
        }
        self.pause(id).await;
        if let Some(chat) = self.chat(id) {
            let after = self.know(&chat).await?.1;
            self.write_down(&chat, after).await;
        }
        let done = self.listen_and_answer(id, letter).await;
        // Nothing, if it has said something.
        self.0.messenger.drop_reply(id, letter);
        // Last, because the AIs of other homes go on from here.
        if let Some(until) = done? {
            self.0.messenger.read(id, until)?;
        }
        Ok(())
    }

    /// Returns up to where it has listened.
    async fn listen_and_answer(&self, id: Uuid, letter: Uuid) -> anyhow::Result<Option<i64>> {
        let after = match self.chat(id) {
            Some(chat) => self.know(&chat).await?.1,
            None => return Ok(None),
        };
        let Some((chat, until)) = self.wait_for_turn(id, after).await else { return Ok(None) };
        // Somebody may have come in meanwhile.
        let (known, after) = self.know(&chat).await?;
        // Before anything else: whatever goes wrong with these, hearing them twice would be worse.
        let known = AiRoom { heard: until, ..known };
        self.remember(known.clone()).await?;
        self.say_who_reads(&chat, &known).await?;

        let is_new = |message: &&Message| message.number.is_some_and(|number| number > after && number <= until);
        let me = self.0.messenger.me();
        let said: Vec<Said> =
            chat.messages.iter().filter(is_new).filter_map(|message| said(&chat, message, me)).collect();
        if said.is_empty() || chat.me().is_none() {
            return Ok(Some(until));
        }
        self.pass_to_people(&chat, &said).await;
        let room = self.room(&chat, &known).await?;
        let is_called = said.iter().any(|said| said.calls_you);

        // By now people may be talking about something else.
        let answers = || self.chat(id).filter(|now| said_since(now, until)).and_then(|_| last_said(&chat, until));
        let (tell, so_far) = watch::channel(ChatAnswer::default());
        let show = async |mut so_far: watch::Receiver<ChatAnswer>| {
            while so_far.changed().await.is_ok() {
                let answer = so_far.borrow_and_update().clone();
                // Nobody asked, so it may still decide to say nothing.
                let says = |part: &AnswerPart| !matches!(part, AnswerPart::Step { .. } | AnswerPart::Thought { .. });
                if is_called || answer.parts.iter().any(says) {
                    self.show(&known, letter, answers(), &answer);
                }
            }
            std::future::pending::<()>().await;
        };
        let answer = tokio::select! {
            answer = self.0.agents.hear(room, said, |answer| drop(tell.send(answer))) => answer,
            () = show(so_far) => return Ok(Some(until)),
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => {
                tracing::warn!("The AI has no answer: {error:#}");
                is_called.then(|| NO_ANSWER.to_owned().into())
            }
        };
        if let Some(answer) = answer {
            self.say(&known, letter, answer, answers())?;
        }
        Ok(Some(until))
    }

    /// The AI may wait for this elsewhere, because somebody who is in this chat asked it to.
    async fn pass_to_people(&self, chat: &ChatView, said: &[Said]) {
        let home = self.0.messenger.me().home;
        for member in people(chat).filter(|member| member.address.home == home) {
            let title = shared::title_for(chat, member.address);
            let words = said.iter().filter(|said| said.kind == Kind::Words).map(|said| Happening {
                kind: "message".into(),
                text: format!("{} wrote in the chat “{title}”: {}", said.name, said.in_full()),
                chat: Some(chat.id),
                thing: None,
                private: true,
                is_new: true,
            });
            self.0.agents.happened(To::User(member.address.account), words.collect()).await;
        }
    }

    /// The chat, unless somebody came in who was not there for everything that an answer may rest on.
    fn chat_that_may_know(&self, known: &AiRoom) -> Option<Arc<ChatView>> {
        self.chat(known.chat).filter(|chat| may_know(known, chat))
    }

    /// Lets everybody in the chat see how far an answer is.
    fn show(&self, known: &AiRoom, letter: Uuid, answers: Option<Uuid>, answer: &ChatAnswer) {
        match self.chat_that_may_know(known) {
            Some(chat) => self.0.messenger.tell_reply(chat.id, letter, answers, answer),
            None => self.0.messenger.drop_reply(known.chat, letter),
        }
    }

    fn say(&self, known: &AiRoom, letter: Uuid, reply: ChatAnswer, answers: Option<Uuid>) -> anyhow::Result<()> {
        match self.chat_that_may_know(known) {
            Some(chat) => self.0.messenger.say_as(chat.id, letter, Content::Reply { answers, reply })?,
            None => self.0.messenger.drop_reply(known.chat, letter),
        }
        Ok(())
    }

    /// What it says by itself, such as reminders.
    async fn pass_on(&self, mut spoken: Receiver<Spoken>) {
        loop {
            let Spoken { memory, answer } = match spoken.recv().await {
                Ok(spoken) => spoken,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            let known = self.0.rooms.lock().await.values().find(|room| room.memory == memory).cloned();
            if let Some(Err(error)) = known.map(|known| self.say(&known, Uuid::now_v7(), answer, None)) {
                tracing::warn!("The AI could not say something: {error:#}");
            }
        }
    }

    /// Looks at once for what is worth keeping in a chat, without waiting until it is quiet.
    pub async fn look_over(&self, chat: Uuid) -> anyhow::Result<()> {
        let known = self.0.rooms.lock().await.get(&chat).cloned();
        let (Some(chat), Some(known)) = (self.chat(chat), known) else { return Ok(()) };
        self.0.agents.look_over(self.room(&chat, &known).await?).await
    }

    /// Lets everybody in a chat see what is kept from it, and forgets what they take back.
    async fn minutes(&self, mut kept: Receiver<Uuid>) {
        let mut view = self.0.messenger.view();
        let mut seen: HashMap<Uuid, Arc<ChatView>> = HashMap::new();
        loop {
            let chats = view.borrow_and_update().chats.clone();
            for chat in chats {
                let is_new = seen.get(&chat.id).is_none_or(|seen| !Arc::ptr_eq(seen, &chat));
                // Mostly nothing of that has changed.
                if is_new && self.0.shown.lock().await.get(&chat.id) != Some(&shown(&chat, self.0.messenger.me())) {
                    self.agree(chat.id).await;
                }
                seen.insert(chat.id, chat);
            }
            tokio::select! {
                changed = view.changed() => if changed.is_err() { return },
                chat = kept.recv() => match chat {
                    Ok(chat) => self.agree(chat).await,
                    Err(RecvError::Lagged(_)) => {
                        self.0.shown.lock().await.clear();
                        seen.clear();
                        view.mark_changed();
                    }
                    Err(RecvError::Closed) => return,
                },
            }
        }
    }

    async fn agree(&self, chat: Uuid) {
        if let Err(error) = self.try_to_agree(chat).await {
            tracing::error!("What is kept from a chat is not what people see there: {error:#}");
        }
    }

    async fn try_to_agree(&self, id: Uuid) -> anyhow::Result<()> {
        // One after the other, so that nothing is said twice.
        let mut all = self.0.shown.lock().await;
        let known = self.0.rooms.lock().await.get(&id).cloned();
        let (Some(chat), Some(known)) = (self.chat(id), known) else { return Ok(()) };
        if chat.me().is_none() || !may_know(&known, &chat) {
            return Ok(());
        }
        let now = shown(&chat, self.0.messenger.me());
        let Amends { new, gone } = self.0.agents.agree(&self.room(&chat, &known).await?, &now).await?;
        all.insert(id, now);
        for memo in gone {
            self.0.messenger.say(id, Content::Forget { memo })?;
        }
        for Minute { message, memo, text } in new {
            // It may be so old that it is not there any more.
            if chat.messages.iter().any(|known| known.id == message) {
                self.0.messenger.say(id, Content::Kept { message, memo, text })?;
            }
        }
        Ok(())
    }

    /// Under which ids the AI keeps what it remembers of its chats.
    pub async fn memories(&self) -> Vec<Uuid> {
        self.0.rooms.lock().await.values().map(|room| room.memory).collect()
    }

    /// What the AI remembers of a chat, for somebody with an account here who is in it. Nobody gets it while somebody is
    /// in the chat who was not there for all of it.
    async fn memory_for(&self, chat: Uuid, account: Uuid) -> Option<Uuid> {
        let chat = self.chat(chat)?;
        let address = Address { account, ..self.0.messenger.me() };
        people(&chat).find(|member| member.address == address)?;
        let rooms = self.0.rooms.lock().await;
        rooms.get(&chat.id).filter(|known| may_know(known, &chat)).map(|known| known.memory)
    }

    // What it knows about each chat

    /// The chat as the AI knows it, and the number of the last letter it is not told about. With somebody new in the
    /// chat it starts afresh, so that it cannot tell them what was said before they came.
    async fn know(&self, chat: &ChatView) -> anyhow::Result<(AiRoom, i64)> {
        let people = people(chat).map(|member| member.address).collect();
        let known = self.0.rooms.lock().await.get(&chat.id).cloned();
        Ok(match known {
            Some(known) if may_know(&known, chat) => {
                let heard = known.heard;
                (AiRoom { people, ..known }, heard)
            }
            before => {
                if let Some(before) = &before {
                    self.0.agents.forget_all_of(before.memory).await?;
                }
                // The AI too: when it was here before, its device can still open what was said without it.
                let me = self.0.messenger.me();
                let came = chat.messages.iter().rfind(|message| match &message.body {
                    Body::Event(Event::Added { .. }) => true,
                    Body::Event(Event::AiCame { ai, .. }) => ai.as_ref().is_some_and(|ai| ai.address == me),
                    _ => false,
                });
                // Whoever comes in has read everything that was said before, and that holds for an AI that comes back.
                let heard = before.map_or(chat.read, |before| before.heard);
                let after = came.and_then(|message| message.number).unwrap_or(0).max(heard);
                (AiRoom { chat: chat.id, memory: Uuid::now_v7(), people, heard }, after)
            }
        })
    }

    async fn remember(&self, room: AiRoom) -> anyhow::Result<()> {
        let mut rooms = self.0.rooms.lock().await;
        if rooms.get(&room.chat) != Some(&room) {
            self.0.messages.save_ai_room(&room).await?;
            rooms.insert(room.chat, room);
        }
        Ok(())
    }

    /// Somebody sent the AI away. It keeps nothing.
    async fn forget(&self, chat: Uuid) {
        self.0.wishes.lock().await.remove(&chat);
        let Some(room) = self.0.rooms.lock().await.remove(&chat) else { return };
        let forgotten = async {
            self.0.agents.forget_all_of(room.memory).await?;
            anyhow::Ok(self.0.messages.forget_ai_room(chat).await?)
        };
        if let Err(error) = forgotten.await {
            tracing::error!("What the AI remembers of a chat could not be deleted: {error:#}");
            // For another try.
            self.0.rooms.lock().await.insert(chat, room);
        }
    }

    async fn room(&self, chat: &ChatView, known: &AiRoom) -> anyhow::Result<Room> {
        let me = self.0.messenger.me();
        let at_home: Vec<Uuid> = self.0.vault.owners().await?.into_iter().map(|(account, _)| account).collect();
        let is_in = |account: &Uuid| people(chat).any(|member| member.address == Address { account: *account, ..me });
        Ok(Room {
            chat: chat.id,
            memory: known.memory,
            name: (chat.kind == ChatKind::Group).then(|| chat.title.clone()),
            ai_name: chat.me().map(|me| me.name.clone()).unwrap_or_default(),
            people: people(chat)
                .map(|member| Member {
                    name: member.name.clone(),
                    person: member.person.filter(|_| member.address.home == me.home),
                    account: (member.address.home == me.home).then_some(member.address.account),
                    is_guest: member.address.home != me.home,
                })
                .collect(),
            others: others(chat).map(|ai| OtherAi { name: ai.name.clone(), home: home_of(ai) }).collect(),
            is_whole_home: at_home.iter().all(is_in),
            // Whoever started the chat could say anything about it, but the id only fits the one group.
            group: chat.group.as_ref().map(|group| group.id).filter(|id| Circle::chat(*id, me.home) == chat.id),
            wish: self.wish(chat.id).await,
        })
    }
}

fn people(chat: &ChatView) -> impl Iterator<Item = &MemberView> {
    chat.members.iter().filter(|member| member.role != MemberRole::Ai)
}

/// The AIs of other homes.
fn others(chat: &ChatView) -> impl Iterator<Item = &MemberView> {
    chat.members.iter().filter(|member| member.role == MemberRole::Ai && !member.is_me)
}

fn home_of(member: &MemberView) -> String {
    member.home.clone().unwrap_or_default()
}

/// Whether everybody who is in the chat now was there for all of it.
fn may_know(known: &AiRoom, chat: &ChatView) -> bool {
    people(chat).all(|member| known.people.contains(&member.address))
}

fn last_number(chat: &ChatView) -> i64 {
    chat.messages.iter().filter_map(|message| message.number).max().unwrap_or(0)
}

fn said_since(chat: &ChatView, number: i64) -> bool {
    let mut new = chat.messages.iter().filter(|message| message.number.is_some_and(|other| other > number));
    new.any(is_said)
}

fn last_said(chat: &ChatView, until: i64) -> Option<Uuid> {
    let mut all = chat.messages.iter().filter(|message| message.number.is_some_and(|number| number <= until));
    all.rfind(|message| is_said(message)).map(|message| message.id)
}

/// Whether a person did this.
fn is_said(message: &Message) -> bool {
    !message.is_ai && matches!(message.body, Body::Text { .. } | Body::Location { .. })
}

/// What another AI says has its home with it, since many have the same name.
fn name_of(message: &Message) -> String {
    match &message.home {
        Some(home) if message.is_ai => format!("{} (the AI of {home})", message.name),
        _ => message.name.clone(),
    }
}

/// What `me` hears of a message.
fn said(chat: &ChatView, message: &Message, me: Address) -> Option<Said> {
    let (text, note, is_deed) = match &message.body {
        _ if message.is_mine => return None,
        Body::Text { text, files, answers, heard, poll, unknown, .. } => {
            let poll = poll.iter().map(|poll| format!("(asks everybody to vote)\n{}", poll.in_words(chat)));
            let answers = answers.iter().map(|quote| {
                let start: String = quote.text.chars().take(80).collect();
                let answered = chat.messages.iter().rfind(|message| message.id == quote.message);
                let name = answered.map_or_else(|| quote.name.clone(), name_of);
                format!("(replies to {name}: “{}”)", start.replace('\n', " "))
            });
            let files = files.iter().map(|file| match file {
                file if file.is_voice() => match heard.iter().find(|(id, _)| *id == file.id) {
                    Some((_, text)) if text.is_empty() => "(sent a voice message in which nobody speaks)".to_owned(),
                    Some((_, text)) => format!("(says in a voice message, which was transcribed: “{text}”)"),
                    None => format!("(sent a voice message: open the id {} to read what they say)", file.id),
                },
                file if file.is_picture() => format!("(sent a photo: {}, id {})", file.name, file.id),
                file if file.is_video() => format!("(sent a video: {}, id {})", file.name, file.id),
                file => format!("(sent a file: {}, id {})", file.name, file.id),
            });
            let unknown = unknown
                .iter()
                .map(|words| format!("(sent something from another version of the app that only shows as: “{words}”)"));
            // It was answered long ago. Only the hub does not know that any more.
            (
                text.clone(),
                answers.chain(poll).chain(files).chain(unknown).collect::<Vec<_>>().join("\n"),
                message.again,
            )
        }
        Body::Location { .. } => (String::new(), "(started sharing their live location in this chat)".into(), true),
        _ => return None,
    };
    let kind = match message.is_ai {
        true => Kind::OtherAi,
        false if is_deed => Kind::Deed,
        false => Kind::Words,
    };
    let mut said = Said {
        message: message.id,
        name: name_of(message),
        account: (message.from.home == me.home && !message.is_ai).then_some(message.from.account),
        at: message.at,
        text,
        note,
        kind,
        calls_you: false,
    };
    said.calls_you = kind == Kind::Words && turns::is_called(chat, me, message, &said.in_full());
    Some(said)
}

/// Everything in a chat that has to do with what is kept from it.
fn shown(chat: &ChatView, me: Address) -> Shown {
    let mut shown = Shown { forgotten: chat.forgotten.clone(), ..Shown::default() };
    for message in chat.messages.iter() {
        match &message.body {
            Body::Text { text, edited, kept, poll, .. } => {
                // The AIs of other homes look after theirs.
                shown.kept.extend(kept.iter().filter(|kept| kept.by == me).map(|kept| kept.memo));
                match poll.as_ref().filter(|poll| poll.voters() > 0) {
                    Some(poll) => {
                        let text = format!("{text}\n(how everybody has voted so far)\n{}", poll.in_words(chat));
                        shown.changed.push((message.id, Some(text)));
                    }
                    None if *edited => shown.changed.push((message.id, Some(text.clone()))),
                    None => {}
                }
            }
            Body::TakenBack => shown.changed.push((message.id, None)),
            _ => {}
        }
    }
    shown
}

/// The AI has no account in the vault, so its key says who it is.
fn account_of(key: &AccountKey) -> Uuid {
    let mut id = [0; 16];
    id.copy_from_slice(&key.derive("the account of the AI")[..16]);
    Uuid::new_v8(id)
}

/// The device whose file is in this folder, or a new one.
fn device_in(folder: &Path) -> anyhow::Result<Uuid> {
    std::fs::create_dir_all(folder).with_context(|| format!("{} could not be created", folder.display()))?;
    for entry in std::fs::read_dir(folder)? {
        let name = entry?.file_name();
        if let Some(device) = name.to_str().and_then(|name| name.strip_suffix(".letters")?.parse().ok()) {
            return Ok(device);
        }
    }
    Ok(Uuid::now_v7())
}
