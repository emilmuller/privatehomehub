//! Chats of the family, and people who answer.
//!
//! Emma and Rose always have their app open. They read what they get, and write back when somebody writes only to
//! them. They also share where they are with the family. Alice does not, so that a second app can be her.

use std::{collections::HashSet, net::SocketAddr, path::Path, sync::Arc, time::Duration};

use anyhow::Context;
use bytes::Bytes;
use hub_client::{
    Chats, Prepared, Session, Source,
    messenger::{Address, Body, ChatKind, ChatView, Content, Poll, Position, Text, View, Wish},
    protocol::Circle,
};
use jiff::{SignedDuration, Timestamp};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::{
    family::{Family, sign_in, sign_in_again},
    fork,
};

/// Somebody with an open app.
struct Phone {
    session: Session,
    chats: Chats,
    app: JoinHandle<()>,
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.app.abort();
    }
}

impl Phone {
    async fn open(session: &Session, folder: &Path) -> anyhow::Result<Self> {
        let session = session.clone();
        let chats = session.chats(folder).await?;
        let app = tokio::spawn({
            let (session, chats) = (session.clone(), chats.clone());
            async move { session.keep_up(&chats).await }
        });
        Ok(Self { session, chats, app })
    }

    /// The app that somebody is signed in with here. It goes on where it was, as long as the test home runs.
    async fn of(session: &Session, data: &Path) -> anyhow::Result<Self> {
        let folder = data.join("phones").join(session.me().await?.device_id.to_string());
        tokio::fs::create_dir_all(&folder).await?;
        Self::open(session, &folder).await
    }

    /// The phone that somebody had the last time as well, with everything it remembers. Otherwise a new one.
    async fn keep(hub: SocketAddr, name: &str, folder: &Path) -> anyhow::Result<Self> {
        tokio::fs::create_dir_all(folder).await?;
        let file = folder.join("device.json");
        let known = tokio::fs::read(&file).await.ok().and_then(|saved| serde_json::from_slice(&saved).ok());
        let session = match known {
            Some(saved) => sign_in_again(hub, &saved).await?,
            None => sign_in(hub, name).await?,
        };
        // By this the hub recognises the phone. Nobody gets in with it without the password.
        tokio::fs::write(&file, serde_json::to_vec(&session.save().locked())?).await?;
        Self::open(&session, folder).await
    }

    fn address(&self) -> Address {
        self.chats.me()
    }

    /// A group with everything that a group at home has. `guests` live in other homes and are only in its chat.
    async fn start_group(
        &self,
        name: &str,
        emoji: &str,
        people: &[&Phone],
        guests: &[Address],
        with_ai: bool,
    ) -> anyhow::Result<Uuid> {
        let mut persons = Vec::new();
        for phone in people {
            persons.push(phone.session.me().await?.person.id);
        }
        let group = self.session.add_group(name.into(), persons).await?;
        Ok(self.chats.start_group(&group, emoji, guests, with_ai)?)
    }

    async fn sees(&self, look: impl Fn(&View) -> bool) -> anyhow::Result<()> {
        // Normally this takes a moment, but on GitHub's Windows computers 30 seconds were not always enough.
        let mut view = self.chats.view();
        let found = tokio::time::timeout(Duration::from_secs(120), view.wait_for(|view| look(view))).await;
        found
            .with_context(|| format!("the chats do not get on: {:#?}", self.chats.view().borrow().chats.first()))??;
        Ok(())
    }

    /// Says something that everybody sees after what was said before.
    async fn say(&self, chat: Uuid, content: impl Into<Content>) -> anyhow::Result<Uuid> {
        self.sees(|view| view.chat(chat).is_some()).await?;
        let message = self.chats.say(chat, content)?;
        self.sees(|view| view.chat(chat).is_some_and(|chat| is_there(chat, message))).await?;
        Ok(message)
    }

    async fn react(&self, chat: Uuid, message: Uuid, emoji: &str) -> anyhow::Result<()> {
        self.sees(|view| view.chat(chat).is_some_and(|chat| is_there(chat, message))).await?;
        self.chats.say(chat, Content::React { message, emoji: Some(emoji.into()) })?;
        let is_shown = |view: &View| {
            let chat = view.chat(chat).is_some_and(|chat| {
                let found = chat.messages.iter().find(|other| other.id == message);
                found.is_some_and(|m| matches!(&m.body, Body::Text { reactions, .. } if !reactions.is_empty()))
            });
            chat && view.online
        };
        self.sees(is_shown).await
    }

    /// Asks everybody to choose something, and `votes` says what these people do.
    async fn ask(&self, chat: Uuid, question: &str, options: &[&str], votes: &[(&Phone, usize)]) -> anyhow::Result<()> {
        let poll = Poll { options: options.iter().map(|option| (*option).to_owned()).collect(), several: false };
        let message = self.say(chat, Content::Text(Text::poll(question.into(), &poll))).await?;
        for (phone, option) in votes {
            phone.sees(|view| view.chat(chat).is_some_and(|chat| is_there(chat, message))).await?;
            phone.chats.say(chat, Content::Vote { message, options: vec![*option], text: String::new() })?;
        }
        Ok(())
    }

    async fn show(&self, chat: Uuid, sources: Vec<Source>, text: &str) -> anyhow::Result<Uuid> {
        self.sees(|view| view.chat(chat).is_some()).await?;
        let mut files = Vec::new();
        for source in sources {
            let prepared = Prepared::new(&source)?;
            files.push(self.session.attach(chat, source, prepared, |_| ()).await?);
        }
        self.say(chat, Content::Text(Text { text: text.into(), files, ..Text::default() })).await
    }

    fn read(&self, chat: Uuid) -> anyhow::Result<()> {
        let view = self.chats.view().borrow().clone();
        let last = view.chat(chat).and_then(|chat| chat.messages.iter().filter_map(|message| message.number).max());
        Ok(self.chats.read(chat, last.unwrap_or(0))?)
    }
}

/// What the friends next door talk about with this home. Their hub is another one.
pub async fn with_friends(
    bob: &Session,
    kari: &Session,
    nils: &Session,
    data: &Path,
    is_fork: bool,
) -> anyhow::Result<()> {
    let samples = data.join("samples");
    let bob = &Phone::of(bob, data).await?;
    let kari = &Phone::of(kari, data).await?;
    let nils = &Phone::of(nils, data).await?;
    let knows = |view: &View, who: Address| view.contacts.iter().any(|c| c.address == who && c.identity.is_some());
    bob.sees(|view| knows(view, kari.address()) && knows(view, nils.address())).await?;
    let view = bob.chats.view().borrow().clone();
    let alice = view.contacts.iter().find(|contact| contact.name.starts_with("Alice")).context("Alice is not there")?;

    let group = bob.session.add_group("New Year's Eve".into(), alice.person.into_iter().collect()).await?;
    let chat = bob.chats.start_group(&group, "🎆", &[kari.address(), nils.address()], false)?;
    let idea = kari.say(chat, "Shall we celebrate together this year? Our place or yours?").await?;
    bob.react(chat, idea, "🥳").await?;
    bob.say(chat, "Yes! Come to us, there is a good view of the fireworks").await?;
    nils.say(chat, "Then I bring the fondue 🫕").await?;
    kari.show(chat, pictures(&samples, &["IMG_4214.jpg"]), "And we stay until this happens again 😄").await?;
    if is_fork {
        fork::write(&kari.chats, chat)?;
    }

    at_the_cabin(bob, kari, nils).await?;

    let chat = kari.chats.start(ChatKind::Direct, "", "", &[bob.address()], false)?;
    kari.say(chat, "Did Leo leave his scarf at your place, or is it at ours?").await?;
    let scarf = bob.say(chat, "It hangs here! Blue with stars?").await?;
    kari.react(chat, scarf, "🙈").await?;
    kari.say(chat, "That's the one. Ida picks it up tomorrow").await?;
    for phone in [bob, kari, nils] {
        phone.sees(|view| view.chats.iter().all(|chat| chat.messages.iter().all(|m| m.number.is_some()))).await?;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}

/// Rose brings Emma together with somebody from the home next door. Emma can't read along before a parent allows it.
pub async fn with_a_child(rose: &Session, emma: &Session, nils: &Session, data: &Path) -> anyhow::Result<()> {
    let rose = &Phone::of(rose, data).await?;
    let emma = &Phone::of(emma, data).await?;
    let nils = &Phone::of(nils, data).await?;
    let knows = |view: &View, who: Address| view.contacts.iter().any(|c| c.address == who && c.identity.is_some());
    rose.sees(|view| knows(view, emma.address()) && knows(view, nils.address())).await?;
    let chat = rose.start_group("Ida's recital", "🎻", &[emma], &[nils.address()], false).await?;
    rose.say(chat, "Emma, would you like to come along to Ida's recital on Friday?").await?;
    nils.say(chat, "There are still two seats next to us 🎶").await?;
    emma.sees(|view| view.chat(chat).is_some_and(|chat| chat.locked.is_some())).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}

/// Both homes have their assistant in this chat, and these take turns.
async fn at_the_cabin(bob: &Phone, kari: &Phone, nils: &Phone) -> anyhow::Result<()> {
    let friends = [kari.address(), nils.address()];
    let chat = bob.start_group("Weekend at the cabin", "🏔️", &[], &friends, true).await?;
    bob.say(chat, "I added our assistant. Let's have yours here too").await?;
    let theirs = kari.address().home;
    bob.chats.change(chat, Wish::Ai { home: theirs, on: true })?;
    let count = |view: &View| view.chat(chat).map_or(0, |chat| chat.ais().count());
    kari.sees(|view| view.chat(chat).is_some_and(|chat| chat.asks_me().next().is_some())).await?;
    kari.chats.change(chat, Wish::Ai { home: theirs, on: true })?;
    nils.sees(|view| count(view) == 2).await?;
    nils.say(chat, "How much snow is there right now?").await?;
    let answers = |view: &View| {
        view.chat(chat).map_or(0, |chat| chat.messages.iter().filter(|it| it.is_ai && it.number.is_some()).count())
    };
    bob.sees(|view| answers(view) == 2).await
}

/// Without the internet there are no pictures, and then only the words are sent.
fn pictures(samples: &Path, names: &[&str]) -> Vec<Source> {
    names.iter().map(|name| samples.join(name)).filter(|path| path.exists()).map(Source::File).collect()
}

fn is_there(chat: &ChatView, message: Uuid) -> bool {
    chat.messages.iter().any(|other| other.id == message && other.number.is_some())
}

fn answer(message: Uuid, text: &str) -> Content {
    Content::Text(Text { text: text.into(), answers: Some(message), ..Text::default() })
}

pub async fn fill(family: &Family, data: &Path) -> anyhow::Result<()> {
    let samples = data.join("samples");
    let bob = &Phone::of(&family.bob, data).await?;
    let alice = &Phone::of(&family.alice, data).await?;
    let emma = &Phone::of(&family.emma, data).await?;
    let rose = &Phone::of(&family.rose, data).await?;
    for phone in [bob, alice, emma, rose] {
        let is_known = |view: &View| view.contacts.iter().filter(|contact| contact.identity.is_some()).count() >= 5;
        phone.sees(is_known).await?;
    }

    let all = [alice, emma, rose];
    let chat = bob.start_group("Summer house", "🏡", &all, &[], false).await?;
    bob.say(chat, "I made a chat for the summer house, so that we don't lose track again").await?;
    let photos = ["IMG_4211.jpg", "IMG_4212.jpg", "IMG_4213.jpg", "IMG_4214.jpg"];
    let photos = rose.show(chat, pictures(&samples, &photos), "Look what I found! Two summers ago").await?;
    emma.react(chat, photos, "😍").await?;
    alice.react(chat, photos, "❤️").await?;
    bob.react(chat, photos, "❤️").await?;
    emma.say(chat, "Can Mia come along this year? 🙏").await?;
    alice.say(chat, "If her parents are fine with it, of course").await?;
    rose.say(chat, "There is always room for one more").await?;
    let options = ["Swimming in the lake", "Hike to the tower", "Board games"];
    let votes = [(emma, 0), (rose, 2), (bob, 0)];
    emma.ask(chat, "What do we do on the first day?", &options, &votes).await?;

    let chat = bob.start_group("Family", "🎄", &all, &[], true).await?;
    bob.sees(|view| view.chat(chat).is_some_and(|chat| chat.has_ai())).await?;
    alice.show(chat, pictures(&samples, &["IMG_4349.jpg"]), "This morning ❄️").await?;
    let snow =
        Source::Memory { name: "VID_0112.mp4".into(), content: Bytes::from_static(include_bytes!("videos/snow.mp4")) };
    let snow = emma.show(chat, vec![snow], "It finally stays!!").await?;
    rose.react(chat, snow, "⛄").await?;
    rose.say(chat, "Lovely. Who takes the sledges up from the cellar?").await?;
    let sledges = bob.say(chat, "I'll do it tonight").await?;
    alice.react(chat, sledges, "👍").await?;
    emma.react(chat, sledges, "👍").await?;
    alice.say(chat, "When was Leo's dentist appointment again?").await?;
    let is_answered = |view: &View| {
        let chat = view.chat(chat);
        chat.is_some_and(|chat| chat.messages.iter().any(|m| m.is_ai && matches!(m.body, Body::Text { .. })))
    };
    bob.sees(is_answered).await?;
    let thanks = alice.say(chat, "Perfect, thank you!").await?;
    let bring = bob.say(chat, "I can bring him, I'm home early that day").await?;
    alice.react(chat, bring, "❤️").await?;
    emma.say(chat, answer(thanks, "Remembers more than all of us together 😄")).await?;
    alice.say(chat, "By the way, no strawberry cake on Monday. Mia can't have strawberries, she gets a rash").await?;

    let chat = bob.chats.start(ChatKind::Direct, "", "", &[rose.address()], false)?;
    rose.say(chat, "Bob, what does Leo wish for? I still need something for under the tree").await?;
    bob.say(chat, "He talks about nothing but space at the moment").await?;
    bob.say(chat, "A book about the planets would be perfect 🪐").await?;
    let idea = rose.say(chat, "Wonderful! I saw a beautiful one at the bookshop").await?;
    bob.react(chat, idea, "🚀").await?;
    rose.say(chat, "I'll go there tomorrow").await?;

    let chat = bob.chats.start(ChatKind::Direct, "", "", &[emma.address()], false)?;
    emma.say(chat, "Dad").await?;
    emma.say(chat, "Daaad").await?;
    bob.say(chat, "Yes? 😄").await?;
    let sleep = emma.say(chat, "Can I sleep at Mia's on Monday? Her mom said yes").await?;
    bob.say(chat, answer(sleep, "It's in the calendar already. Have fun!")).await?;
    emma.say(chat, "🎉").await?;

    let chat = bob.chats.start(ChatKind::Direct, "", "", &[alice.address()], false)?;
    alice.say(chat, "Are you still at the shop?").await?;
    bob.say(chat, "Just leaving. Do we need anything else?").await?;
    alice.say(chat, "Milk and something green for tonight").await?;
    let done = bob.say(chat, "Got both, and the good chocolate").await?;
    alice.react(chat, done, "😍").await?;
    bob.read(chat)?;
    alice.show(chat, pictures(&samples, &["IMG_4351.jpg"]), "").await?;
    alice.say(chat, "Hurry up, it's cosy here 🕯️").await?;

    for phone in [bob, alice, emma, rose] {
        // What they did last also has to leave the house.
        phone.sees(|view| view.chats.iter().all(|chat| chat.messages.iter().all(|m| m.number.is_some()))).await?;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}

/// Those who plan the birthday of Rose talk about it in their group.
pub async fn about_the_party(family: &Family, group: &Circle, data: &Path) -> anyhow::Result<()> {
    let bob = &Phone::of(&family.bob, data).await?;
    let alice = &Phone::of(&family.alice, data).await?;
    let emma = &Phone::of(&family.emma, data).await?;
    let knows_all = |view: &View| view.contacts.iter().filter(|contact| contact.identity.is_some()).count() >= 3;
    bob.sees(knows_all).await?;
    let chat = bob.chats.start_group(group, "🎂", &[], false)?;
    bob.say(chat, "Rose isn't in this group, so we can plan everything here 🤫").await?;
    let list = emma.say(chat, "I added the guest list, please check if anyone is missing").await?;
    alice.react(chat, list, "❤️").await?;
    alice.say(chat, "Perfect! I'll order the cake on Tuesday").await?;
    bob.sees(|view| view.chats.iter().all(|chat| chat.messages.iter().all(|m| m.number.is_some()))).await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}

/// Emma and Rose are there for as long as the test home runs. Somebody may have tried what happens when their account is
/// removed, or chosen another password, and then the home goes on without them.
pub async fn stay(hub: SocketAddr, data: &Path) {
    for (name, words, way) in [("emma", EMMA, TO_THE_PALACE), ("rose", ROSE, AT_THE_CAFE)] {
        let phone = match Phone::keep(hub, name, &data.join("phones").join(name)).await {
            Ok(phone) => Arc::new(phone),
            Err(error) => {
                tracing::warn!("{name} is not in the chats: {error:#}");
                continue;
            }
        };
        tokio::spawn({
            let phone = phone.clone();
            async move { phone.answer(words).await }
        });
        tokio::spawn(async move {
            if let Err(error) = phone.walk(way).await {
                tracing::warn!("{name} does not share a position: {error}");
            }
        });
    }
}

const EMMA: &[&str] = &["Okay! 😄", "Can we talk about it at dinner?", "Haha yes", "On my way", "🙈", "Mia says hi!"];
const ROSE: &[&str] = &[
    "How nice to hear from you!",
    "I'll think about it and call you tonight",
    "That sounds lovely ❤️",
    "Give the children a hug from me",
    "I have some cake left, by the way 🍰",
];

/// Up the main street of Oslo. Both are made up.
const TO_THE_PALACE: &[(f64, f64)] =
    &[(59.91105, 10.74905), (59.91193, 10.74530), (59.91290, 10.74150), (59.91395, 10.73720), (59.91560, 10.73100)];
const AT_THE_CAFE: &[(f64, f64)] = &[(59.92935, 10.71420)];

impl Phone {
    /// Shares where somebody is with the family, who goes up and down a way on foot.
    async fn walk(&self, way: &[(f64, f64)]) -> anyhow::Result<()> {
        const STEP: Duration = Duration::from_secs(4);
        const PACE: f64 = 1.4;
        const DEGREE: f64 = 111_320.;
        let metres =
            |a: (f64, f64), b: (f64, f64)| ((b.0 - a.0) * DEGREE, (b.1 - a.1) * DEGREE * a.0.to_radians().cos());
        let length = |a, b| {
            let (north, east) = metres(a, b);
            north.hypot(east)
        };
        self.sees(|view| view.online && view.chats.iter().any(|chat| chat.title == "Family")).await?;
        let view = self.chats.view().borrow().clone();
        let family = view.chats.iter().find(|chat| chat.title == "Family").context("there is no chat of the family")?;
        let until = Some(Timestamp::now() + SignedDuration::from_hours(8));
        // What the phone shared before the test home was started again goes on, so that nobody gets a message each time.
        let mut goes_on = false;
        for (chat, message, sharing) in view.sharing(Timestamp::now()) {
            if !message.is_mine {
                continue;
            }
            if chat.id == family.id && sharing.is_from_here && !goes_on {
                self.chats.share_location_until(chat.id, sharing.id, until)?;
                goes_on = true;
            } else {
                self.chats.stop_sharing_location(chat.id, sharing.id)?;
            }
        }
        if !goes_on {
            self.chats.share_location(family.id, until, true)?;
        }

        let back: Vec<_> = way.iter().rev().skip(1).copied().collect();
        let round: Vec<_> = way.iter().copied().chain(back).collect();
        let whole: f64 = round.windows(2).map(|leg| length(leg[0], leg[1])).sum();
        let mut gone = 0.;
        loop {
            let mut rest = gone;
            let leg = round.windows(2).find(|leg| {
                let is_here = rest <= length(leg[0], leg[1]);
                if !is_here {
                    rest -= length(leg[0], leg[1]);
                }
                is_here
            });
            let ((latitude, longitude), heading) = match leg {
                Some(&[a, b]) => {
                    let (share, (north, east)) = (rest / length(a, b), metres(a, b));
                    let place = (a.0 + (b.0 - a.0) * share, a.1 + (b.1 - a.1) * share);
                    (place, Some(east.atan2(north).to_degrees().rem_euclid(360.)))
                }
                _ => (round[0], None),
            };
            self.chats.be_at(Position {
                latitude,
                longitude,
                accuracy: Some(9.),
                heading,
                speed: heading.map(|_| PACE),
                at: Timestamp::now(),
            });
            tokio::time::sleep(STEP).await;
            gone = if whole > 0. { (gone + PACE * STEP.as_secs_f64()) % whole } else { 0. };
        }
    }

    async fn answer(&self, words: &[&str]) {
        let phone = self;
        let mut words = words.iter().cycle();
        let mut view = phone.chats.view();
        let known = |view: &View| view.chats.iter().flat_map(|chat| chat.messages.iter()).map(|m| m.id).collect();
        // Whatever was said before does not get an answer any more.
        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut heard: HashSet<Uuid> = known(&view.borrow_and_update());
        while view.changed().await.is_ok() {
            let now = view.borrow_and_update().clone();
            for chat in now.chats.iter().filter(|chat| !chat.gone) {
                let is_new = |heard: &HashSet<Uuid>| {
                    let mut said =
                        chat.messages.iter().filter(|message| !message.is_mine && !heard.contains(&message.id));
                    said.any(|message| matches!(message.body, Body::Text { .. }))
                };
                if !is_new(&heard) {
                    continue;
                }
                tokio::time::sleep(Duration::from_millis(900)).await;
                let _ = phone.read(chat.id);
                if chat.kind == ChatKind::Direct && !chat.has_ai() {
                    for _ in 0..3 {
                        phone.chats.tell_writing(chat.id).await;
                        tokio::time::sleep(Duration::from_millis(700)).await;
                    }
                    let _ = phone.chats.say(chat.id, *words.next().expect("goes on forever"));
                }
            }
            heard.extend(known(&now));
        }
    }
}
