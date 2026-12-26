//! What devices of different versions make of the same chat, without a hub and without a network.

use hub_crypto::account::AccountKey;
use hub_protocol::chats::{ChatMember, LetterKind, Sealed};
use serde_json::json;

use super::*;
use crate::{state::ChatKind, view::Body};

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
