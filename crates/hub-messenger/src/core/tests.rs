//! What devices of different versions make of the same chat, without a hub and without a network.

use hub_crypto::account::AccountKey;
use hub_protocol::{
    Extra,
    chats::{ChatMember, LetterKind, Sealed},
};
use serde_json::json;

use super::*;
use crate::{
    content::{LONGEST_OPTION, MOST_OPTIONS, POLL, Poll, Text},
    state::ChatKind,
    view::{Body, ChatView, PollView},
};

/// As much of a hub as a single chat needs.
struct Office {
    chat: Uuid,
    keeper: HubKey,
    letters: Vec<Letter>,
    epoch: u64,
    door: Sealed,
    members: Vec<Address>,
    devices: Vec<(Address, Uuid)>,
}

impl Office {
    fn open(starts: &mut Core, chat: Uuid) -> Self {
        let NewChat { change, keeper, .. } = starts.row(chat).unwrap().start.clone().unwrap();
        starts.started(chat).unwrap();
        let devices = vec![(starts.me(), starts.device.certificate.device)];
        Self { chat, keeper, letters: vec![], epoch: 0, door: change.door, members: change.members, devices }
    }

    fn last(&self) -> i64 {
        self.letters.last().map_or(0, |letter| letter.number)
    }

    fn chat(&self) -> Chat {
        let devices = |who| self.devices.iter().filter(|(of, _)| *of == who).map(|(_, device)| *device).collect();
        let members = self.members.iter().map(|who| ChatMember { address: *who, read: 0, devices: devices(*who) });
        Chat {
            id: self.chat,
            epoch: self.epoch,
            last: self.last(),
            keeper: self.keeper,
            era: None,
            seed: None,
            away: vec![],
            is_locked: false,
            members: members.collect(),
            options: ChatOptions::default(),
        }
    }

    fn post(&mut self, from: &Core, letter: &NewLetter) -> Option<Posted> {
        if let Some(earlier) = self.letters.iter().find(|earlier| earlier.id == letter.id) {
            return Some(Posted { number: earlier.number, at: earlier.at });
        }
        if letter.epoch != self.epoch {
            return None;
        }
        let device = from.device.certificate.device;
        let (number, at) = (self.last() + 1, Timestamp::now());
        let kind = if letter.change.is_some() { LetterKind::Change } else { LetterKind::Message };
        self.letters.push(Letter {
            number,
            previous: Some(number - 1),
            id: letter.id,
            kind,
            device,
            at,
            data: letter.data.clone(),
            again: None,
            more: letter.more.clone(),
        });
        if let Some(change) = &letter.change {
            self.epoch = number as u64;
            self.door = change.door.clone();
            self.members.clone_from(&change.members);
            self.devices.push((from.me(), device));
            self.devices.retain(|(_, device)| change.devices.contains(device));
        }
        Some(Posted { number, at })
    }

    /// What a messenger does until there is nothing left to do. Answers how often the device lost track.
    fn catch_up(&mut self, core: &mut Core) -> usize {
        let (chat, me) = (self.chat, core.me());
        let mut lost = 0;
        for _ in 0..30 {
            let chats = self.members.contains(&me).then(|| self.chat());
            core.set_chats(chats.into_iter().collect()).unwrap();
            let Some(row) = core.row(chat).filter(|row| !row.gone).cloned() else { return lost };
            if let Some(letter) = &row.joining {
                match self.post(core, letter) {
                    Some(posted) => core.joined(chat, posted).unwrap(),
                    None => core.forget(chat).unwrap(),
                }
            } else if !core.is_in(chat) {
                let key = self.door.keys.iter().find(|key| key.address == me).unwrap().key.clone();
                let door = ChatDoor { epoch: self.epoch, last: self.last(), data: self.door.data.clone(), key };
                core.join(chat, &door).unwrap();
            } else if row.changing.as_ref().is_some_and(|letter| self.post(core, letter).is_none()) {
                core.discard_change(chat).unwrap();
            } else if row.cursor < self.last() {
                let letters = self.letters.iter().filter(|letter| letter.number > row.cursor).cloned().collect();
                if core.take(chat, letters).is_err() {
                    lost += 1;
                    core.lose_track(chat).unwrap();
                }
            } else if !core.tidy(chat).unwrap() {
                return lost;
            }
        }
        panic!("this never ends");
    }

    fn say(&mut self, core: &mut Core, content: Content) {
        let id = core.add_job(self.chat, Task::Say(content)).unwrap();
        let number = *core.jobs.iter().find(|(_, job)| job.id == id).unwrap().0;
        let sealed = core.seal(number).unwrap();
        self.post(core, &sealed).unwrap();
        self.catch_up(core);
    }

    /// Changes the chat the way an app would that asks nobody whether that is allowed.
    fn force(&mut self, core: &mut Core, change: impl FnOnce(&mut ChatState)) {
        self.catch_up(core);
        let mut state = core.row(self.chat).unwrap().state.clone();
        change(&mut state);
        core.change(self.chat, &state).unwrap();
        self.catch_up(core);
    }
}

/// People who know each other, each with one device.
fn people(names: &[&str]) -> Vec<Core> {
    // The files stay open, which is all that they are needed for.
    let folder = tempfile::tempdir().unwrap();
    let mut cores: Vec<Core> = names
        .iter()
        .zip(1..)
        .map(|(name, home)| {
            let me = Address { home: HubKey([home; 32]), account: Uuid::new_v4() };
            Core::open(&folder.path().join(name), me, Uuid::new_v4(), &AccountKey::generate()).unwrap()
        })
        .collect();
    let contacts: Vec<Contact> = names
        .iter()
        .zip(&cores)
        .map(|(name, core)| Contact {
            address: core.me(),
            home: format!("Home of {name}"),
            person: Some(Uuid::new_v4()),
            name: (*name).into(),
            identity: Some(core.identity()),
        })
        .collect();
    for core in &mut cores {
        core.set_contacts(contacts.clone()).unwrap();
    }
    cores
}

/// A group that the first of them has started, with everybody in it.
fn group<const N: usize>(names: [&str; N]) -> (Office, [Core; N]) {
    let mut all = people(&names);
    let others: Vec<Address> = all[1..].iter().map(Core::me).collect();
    let chat = all[0].start(ChatKind::Group, "Friends", "", &others, false).unwrap();
    let mut office = Office::open(&mut all[0], chat);
    for _ in 0..2 {
        all.iter_mut().for_each(|core| _ = office.catch_up(core));
    }
    (office, all.try_into().ok().unwrap())
}

fn role(core: &Core, chat: Uuid, who: &Core) -> MemberRole {
    core.row(chat).unwrap().state.member(who.me()).unwrap().role
}

fn core_chat(core: &mut Core) -> Arc<ChatView> {
    core.view(true).chats[0].clone()
}

fn bodies(core: &mut Core) -> Vec<Body> {
    core.view(true).chats[0].messages.iter().map(|message| message.body.clone()).collect()
}

#[test]
fn a_change_by_somebody_who_may_not_is_undone() {
    let (mut office, [mut bob, mut kari, mut eve]) = group(["Bob", "Kari", "Eve"]);
    let chat = office.chat;
    let kari_is = kari.me();
    office.force(&mut kari, |state| {
        state.title = "Kari's friends".into();
        for member in state.members.iter_mut().filter(|member| member.address == kari_is) {
            member.role = MemberRole::Admin;
        }
        // Nobody can make sure that they have the last word.
        state.changed = Timestamp::MAX;
    });

    // Eve sees what happened, but it is not up to her.
    assert_eq!(office.catch_up(&mut eve), 1);
    assert_eq!(role(&eve, chat, &kari), MemberRole::Admin);
    let not_allowed = |body: &Body| matches!(body, Body::Event(Event::NotAllowed { who, .. }) if *who == kari_is);
    assert!(bodies(&mut eve).iter().any(not_allowed));

    // Bob's app puts it back, and everybody follows without losing track.
    assert_eq!(office.catch_up(&mut bob), 1);
    assert_eq!((office.catch_up(&mut eve), office.catch_up(&mut kari), office.catch_up(&mut bob)), (0, 0, 0));
    for core in [&bob, &kari, &eve] {
        let state = &core.row(chat).unwrap().state;
        assert_eq!(state.title, "Friends");
        assert_eq!((role(core, chat, &bob), role(core, chat, &kari)), (MemberRole::Admin, MemberRole::Member));
    }

    // It stays like that, and everything still works.
    office.say(&mut kari, "Sorry".into());
    for core in [&mut bob, &mut eve] {
        assert_eq!(office.catch_up(core), 0);
        assert!(matches!(bodies(core).last(), Some(Body::Text { text, .. }) if text == "Sorry"));
    }
    bob.grant(chat, &Wish::Rename("Best friends".into())).unwrap();
    assert_eq!((office.catch_up(&mut bob), office.catch_up(&mut eve)), (0, 0));
    assert_eq!(eve.row(chat).unwrap().state.title, "Best friends");
}

#[test]
fn rules_that_only_newer_apps_know() {
    let (mut office, [mut bob, mut kari, mut eve, mut per]) = group(["Bob", "Kari", "Eve", "Per"]);
    let chat = office.chat;
    // Only an admin can say that there are other rules.
    office.force(&mut kari, |state| state.needs = vec!["io.github.anna.moderators".into()]);
    assert_eq!(office.catch_up(&mut bob), 1);
    office.catch_up(&mut eve);
    assert!(eve.row(chat).unwrap().state.has_known_rules());

    let kari_is = kari.me();
    office.force(&mut bob, |state| {
        state.needs = vec!["io.github.anna.moderators".into()];
        for member in state.members.iter_mut().filter(|member| member.address == kari_is) {
            member.newer.insert("io.github.anna.moderator".into(), true.into());
        }
    });
    office.catch_up(&mut kari);
    // Kari is no admin, but with these rules she may do this. Eve's app cannot know, so it goes along.
    let per_is = per.me();
    office.force(&mut kari, |state| state.members.retain(|member| member.address != per_is));
    assert_eq!(office.catch_up(&mut eve), 0);
    office.catch_up(&mut per);
    assert!(per.row(chat).unwrap().gone);

    // It changes nothing itself, except for what is always possible.
    assert!(matches!(eve.grant(chat, &Wish::Rename("Eve's".into())), Err(Error::OtherRules)));
    assert!(eve.view(true).chats[0].has_other_rules);
    let changes = eve.device.changes(chat).unwrap();
    assert!(eve.grant(chat, &Wish::NewKey(changes)).unwrap());
    assert_eq!((office.catch_up(&mut eve), office.catch_up(&mut bob)), (0, 0));
    let state = &bob.row(chat).unwrap().state;
    assert_eq!(state.member(kari_is).unwrap().newer["io.github.anna.moderator"], json!(true));

    // Whatever the rules are, nobody lets an AI in that not every home agreed to.
    let mut after = state.clone();
    let ai = Member {
        role: MemberRole::Ai,
        address: Address { account: Uuid::new_v4(), ..kari_is },
        ..state.members[0].clone()
    };
    after.members.push(ai);
    assert!(state.may_become(&after, kari_is, &[]).is_err());
}

#[test]
fn what_nobody_here_knows_is_there_in_words() {
    let (mut office, [mut bob, mut eve]) = group(["Bob", "Eve"]);
    let poll = json!({ "type": "io.github.bob.poll", "text": "Poll: pizza or fish?", "options": ["pizza", "fish"] });
    office.say(&mut bob, Content::Unknown(poll));
    // A vote changes the poll. There is nothing to see for everybody else.
    office.say(&mut bob, Content::Unknown(json!({ "type": "io.github.bob.vote", "text": "", "for": 1 })));
    let extra = json!({ "name": "io.github.bob.polls", "text": "Poll: red or blue?", "data": { "options": 2 } });
    office.say(&mut bob, Content::Unknown(json!({ "type": "text", "text": "And", "extras": [extra, 5], "mood": 1 })));
    office.say(&mut bob, Content::Unknown(json!({ "type": "io.github.bob.ink", "lines": [] })));
    office.catch_up(&mut eve);

    let said = bodies(&mut eve);
    let [.., poll, and, ink] = said.as_slice() else { panic!("{said:?}") };
    assert!(
        matches!(poll, Body::Text { text, unknown, .. } if text.is_empty() && *unknown == ["Poll: pizza or fish?"])
    );
    assert!(matches!(and, Body::Text { text, unknown, .. } if text == "And" && *unknown == ["Poll: red or blue?"]));
    assert_eq!(*ink, Body::Unknown);
    // Another device of Eve may know more, so nothing is lost on the way there.
    let exact = eve.items[&office.chat].values().filter_map(|item| item.exact.as_ref());
    assert!(exact.into_iter().any(|all| all["mood"] == 1 && all["extras"][1] == 5));
}

#[test]
fn everybody_has_one_vote_and_can_change_it() {
    let (mut office, [mut bob, mut eve]) = group(["Bob", "Eve"]);
    let ask = |several| Poll { options: vec!["Pizza".into(), "Tacos".into(), "Fish".into()], several };
    office.say(&mut bob, Content::Text(Text::poll("What do we eat?".into(), &ask(false))));
    office.catch_up(&mut eve);
    let poll = |core: &mut Core| {
        let message = core.view(true).chats[0].messages.last().unwrap().clone();
        let Body::Text { text, poll: Some(poll), unknown, .. } = message.body else { panic!("{:?}", message.body) };
        assert_eq!((text.as_str(), unknown.len()), ("What do we eat?", 0));
        (message.id, poll)
    };
    let chosen = |poll: &PollView| poll.options.iter().map(|(_, people)| people.len()).collect::<Vec<_>>();
    let vote = |message, options: Vec<usize>| Content::Vote { message, options, text: String::new() };

    let (message, before) = poll(&mut eve);
    assert_eq!((chosen(&before), before.voters()), (vec![0, 0, 0], 0));
    assert_eq!(before.after_click(eve.me(), 1), [1]);
    office.say(&mut eve, vote(message, vec![1]));
    office.catch_up(&mut bob);
    office.say(&mut bob, vote(message, vec![1]));
    let both = poll(&mut bob).1;
    assert_eq!((chosen(&both), both.voters()), (vec![0, 2, 0], 2));
    assert_eq!(both.in_words(&core_chat(&mut bob)), "• Pizza\n• Tacos: Eve, Bob\n• Fish");

    // Another one takes the place of the first, and nobody gets two by asking for them, or one that there is not.
    office.say(&mut bob, vote(message, vec![0, 2, 7]));
    assert_eq!(chosen(&poll(&mut bob).1), [1, 1, 0]);
    // The same again takes it away.
    let none = poll(&mut bob).1.after_click(bob.me(), 0);
    office.say(&mut bob, vote(message, none));
    assert_eq!(chosen(&poll(&mut bob).1), [0, 1, 0]);

    office.say(&mut bob, Content::Text(Text::poll("What do we eat?".into(), &ask(true))));
    let (message, before) = poll(&mut bob);
    office.say(&mut bob, vote(message, vec![0]));
    assert_eq!(before.after_click(bob.me(), 2), [2]);
    let two = poll(&mut bob).1.after_click(bob.me(), 2);
    office.say(&mut bob, vote(message, two));
    let after = poll(&mut bob).1;
    assert_eq!((chosen(&after), after.voters()), (vec![1, 0, 1], 1));
}

#[test]
fn a_poll_that_makes_no_sense_is_only_words() {
    let extra = |options: serde_json::Value| Extra {
        name: POLL.into(),
        text: "Poll".into(),
        data: json!({ "options": options }),
    };
    assert!(Poll::read(&extra(json!(["Yes", "No"]))).is_some());
    let many: Vec<String> = (0..=MOST_OPTIONS).map(|n| n.to_string()).collect();
    for nonsense in [
        json!([]),
        json!(["Yes"]),
        json!(["Yes", " "]),
        json!("Yes"),
        json!(many),
        json!(["Yes", "x".repeat(LONGEST_OPTION + 1)]),
    ] {
        assert_eq!(Poll::read(&extra(nonsense)), None);
    }
    // The longest one still fits into what other versions read.
    let options = (0..MOST_OPTIONS).map(|n| format!("{n:0>width$}", width = LONGEST_OPTION)).collect();
    let longest = Text::poll("Which?".into(), &Poll { options, several: true });
    assert_eq!(Extra::checked(longest.extras.clone()).len(), 1);
}

/// A child can be in a chat that it needs permission for, and has to know which one it asks about.
#[test]
fn a_chat_says_who_is_in_it_before_the_device_is() {
    let mut all = people(&["Bob", "Kari", "Eve"]);
    let [bob, kari, eve] = [0, 1, 2].map(|one: usize| all[one].me());
    let show = |office: &Office, core: &mut Core| {
        let chat = Chat { is_locked: true, ..office.chat() };
        core.set_chats(vec![chat]).unwrap();
        core_chat(core)
    };

    let two = all[0].start(ChatKind::Direct, "", "", &[eve], false).unwrap();
    let office = Office::open(&mut all[0], two);
    let chat = show(&office, &mut all[2]);
    assert_eq!((chat.kind, chat.title.as_str(), chat.locked.clone()), (ChatKind::Direct, "Bob", Some(vec![bob])));

    // What the group is called is only said in the chat.
    let friends = all[0].start(ChatKind::Group, "Friends", "", &[kari, eve], false).unwrap();
    let mut office = Office::open(&mut all[0], friends);
    let chat = show(&office, &mut all[2]);
    assert_eq!((chat.kind, chat.title.as_str(), chat.members.len()), (ChatKind::Group, "Bob, Kari", 3));
    office.catch_up(&mut all[2]);
    assert_eq!(core_chat(&mut all[2]).title, "Friends");
}
