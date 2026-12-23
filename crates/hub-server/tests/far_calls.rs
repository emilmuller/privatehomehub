//! Calls between people of different homes: two complete hubs, and on every side what the app has, with made-up sound
//! and pictures.

mod common;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use common::{TestHub, family, form, people::Person};
use hub_calls::{CallView, Caller, Chats, Ending, Entered, Entering, From, Setup, Stage};
use hub_client::{
    Hub as FoundHub, Session,
    messenger::{ChatKind, Wish},
    protocol::chats::{Address, GoingCall, JoinCall},
};
use tokio::{runtime::Handle, sync::mpsc};
use uuid::Uuid;
use zeroize::Zeroizing;

/// What the app does between its chats and its calls.
struct Bridge {
    chats: hub_client::Chats,
    session: Session,
    online: Handle,
    signals: mpsc::UnboundedSender<(Uuid, Vec<u8>)>,
    over: Arc<Mutex<Vec<Ending>>>,
}

impl Bridge {
    fn others(&self, chat: Uuid) -> Vec<Address> {
        let view = self.chats.view().borrow().clone();
        let members = view.chat(chat).map(|it| it.members.clone()).unwrap_or_default();
        members.iter().filter(|member| !member.is_me).map(|member| member.address).collect()
    }
}

impl Chats for Bridge {
    fn signal(&self, chat: Uuid, data: Vec<u8>) {
        _ = self.signals.send((chat, data));
    }

    fn key(&self, chat: Uuid, call: Uuid) -> Option<(u64, Zeroizing<[u8; 32]>)> {
        self.chats.call_key(chat, call).ok()
    }

    fn over(&self, _: Uuid, _: bool, ending: Ending) {
        self.over.lock().unwrap().push(ending);
    }

    fn is_group(&self, chat: Uuid) -> bool {
        self.others(chat).len() > 1
    }

    fn goes_through_hub(&self, chat: Uuid) -> bool {
        self.is_group(chat) || self.others(chat).iter().any(|who| who.home != self.chats.me().home)
    }

    fn enter(&self, entering: Entering, answer: Box<dyn FnOnce(Option<Entered>) + Send>) {
        let session = self.session.clone();
        self.online.spawn(async move {
            let Entering { chat, call, video, part, terms } = entering;
            let join = JoinCall { call, video, part: part.to_vec().into(), terms };
            let joined = session.join_call(chat, &join).await.inspect_err(|error| println!("Not let in: {error}"));
            let entered = |it: hub_client::protocol::chats::JoinedCall| Entered {
                chat,
                call: it.call,
                is_first: it.others.is_empty(),
                terms: it.terms,
            };
            answer(joined.ok().map(entered));
        });
    }

    fn leave(&self, chat: Uuid, _: bool) {
        let session = self.session.clone();
        self.online.spawn(async move { session.leave_call(chat).await });
    }
}

struct Phone {
    caller: Caller,
    over: Arc<Mutex<Vec<Ending>>>,
}

impl Phone {
    fn of(person: &Person) -> Self {
        let (signals, mut open) = mpsc::unbounded_channel::<(Uuid, Vec<u8>)>();
        let telling = person.chats.clone();
        tokio::spawn(async move {
            while let Some((chat, data)) = open.recv().await {
                if let Err(error) = telling.signal(chat, &data).await {
                    println!("Not told: {error}");
                }
            }
        });
        let over = Arc::<Mutex<Vec<Ending>>>::default();
        let bridge = Bridge {
            chats: person.chats.clone(),
            session: person.session.clone(),
            online: Handle::current(),
            signals,
            over: over.clone(),
        };
        let (account, device) = (person.chats.me().mark(), person.chats.device());
        let caller = Caller::start(Setup { account, device, pretend: true, ..Setup::default() }, bridge).unwrap();
        let (mut heard, hears) = (person.chats.signals(), caller.clone());
        tokio::spawn(async move {
            while let Ok(signal) = heard.recv().await {
                let from = From { chat: signal.chat, account: signal.from.mark(), device: signal.device };
                hears.hear(from, &signal.data);
            }
        });
        let (mut view, looks) = (person.chats.view(), caller.clone());
        tokio::spawn(async move {
            while view.changed().await.is_ok() {
                view.mark_unchanged();
                looks.look_at_keys();
            }
        });
        Self { caller, over }
    }

    async fn sees(&self, what: &str, look: impl Fn(&[CallView]) -> bool) -> Vec<CallView> {
        let mut calls = self.caller.calls();
        let found = tokio::time::timeout(Duration::from_secs(20), calls.wait_for(|calls| look(calls))).await;
        match found {
            Ok(calls) => calls.unwrap().clone(),
            Err(_) => panic!("never saw {what}: {:#?}", self.caller.calls().borrow()),
        }
    }

    async fn rings(&self) -> CallView {
        self.sees("that it rings", |calls| calls.iter().any(|it| it.stage == Stage::Ringing)).await.remove(0)
    }

    async fn is_quiet(&self) {
        self.sees("that nothing goes on", <[_]>::is_empty).await;
    }

    async fn hears(&self, others: usize) -> CallView {
        let hears = |calls: &[CallView]| {
            let [call] = calls else { return false };
            matches!(call.stage, Stage::Talking { .. })
                && call.others.iter().filter(|other| other.seat.is_some() && other.speaks).count() == others
        };
        self.sees("that everybody speaks", hears).await.remove(0)
    }
}

/// Until everybody has the same key to a chat.
async fn all_in(people: &[&Person], chat: Uuid) {
    let start = Instant::now();
    loop {
        let keys: Vec<_> = people.iter().map(|person| person.chats.call_key(chat, chat).ok()).collect();
        if keys[0].is_some() && keys.iter().all(|key| *key == keys[0]) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "not everybody came in");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn goes_on(person: &Person, what: &str, look: impl Fn(&[GoingCall]) -> bool) {
    for _ in 0..400 {
        if look(&person.session.going_calls().await.unwrap()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never saw {what}: {:?}", person.session.going_calls().await);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_homes_call_each_other() {
    let folder = tempfile::tempdir().unwrap();
    let (hub, other) = tokio::join!(TestHub::start(), TestHub::start());
    let (emil, anna) = family(&hub).await;
    let link = other.setup_link();
    let place = hub_client::SignUp { hub_name: Some("Kari's place".into()), ..form("kari", "Kari", "horse correct") };
    let kari = FoundHub::from_link(&link).await.unwrap().sign_up(&link, place).await.unwrap();
    let invitation = emil.invite_home(vec![emil.me().await.unwrap().person.id]).await.unwrap();
    kari.connect_home(invitation.link, vec![kari.me().await.unwrap().person.id]).await.unwrap();
    let [emil, anna, kari] = [&emil, &anna, &kari].map(|session| Person::open(session, folder.path()));
    let (emil, anna, kari) = tokio::join!(emil, anna, kari);
    for (one, two) in [(&emil, &kari), (&kari, &emil), (&emil, &anna)] {
        one.sees("somebody to write to", |view| {
            view.contacts.iter().find(|it| it.address == two.address && it.identity.is_some()).map(drop)
        })
        .await;
    }
    let phones = [&emil, &anna, &kari].map(Phone::of);
    let [at_emil, at_anna, at_kari] = &phones;

    // Between two people. Only one of the hubs keeps the chat, so each of them calls once.
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[kari.address], false).unwrap();
    emil.chats.say(chat, "Can I call?").unwrap();
    all_in(&[&emil, &kari], chat).await;
    for (one, two, name) in [(at_emil, at_kari, "Emil"), (at_kari, at_emil, "Kari")] {
        one.caller.call(chat, false);
        two.caller.hang_up(two.rings().await.id);
        one.is_quiet().await;
        assert_eq!(one.over.lock().unwrap().drain(..).collect::<Vec<_>>(), [Ending::Declined]);

        let start = Instant::now();
        one.caller.call(chat, true);
        let ring = two.rings().await;
        println!("{name}: rings after {:?}", start.elapsed());
        assert!(ring.video && !ring.group);
        let start = Instant::now();
        two.caller.answer(ring.id, true);
        let talks = |calls: &[CallView]| matches!(calls[0].stage, Stage::Talking { .. });
        tokio::join!(one.sees("that they talk", talks), two.sees("that they talk", talks));
        println!("{name}: connected after {:?}", start.elapsed());
        tokio::join!(one.hears(1), two.hears(1));
        println!("{name}: both hear each other after {:?}", start.elapsed());
        tokio::time::sleep(Duration::from_secs(3)).await;
        for phone in [one, two] {
            let quality = phone.hears(1).await.quality;
            println!("{name}: {quality:?}");
            assert!(quality.made_up < 0.15 && quality.round_trip < Duration::from_millis(60), "{quality:?}");
        }
        two.caller.hang_up(ring.id);
        tokio::join!(one.is_quiet(), two.is_quiet());
        let over: Vec<Ending> = one.over.lock().unwrap().drain(..).collect();
        assert!(matches!(over[..], [Ending::Done { .. }]), "{over:?}");
        assert!(two.over.lock().unwrap().is_empty());
        goes_on(&emil, "that it is over", <[_]>::is_empty).await;
        goes_on(&kari, "that it is over", <[_]>::is_empty).await;
    }

    // Groups, kept by either hub. Whoever is in it sees who talks, also from the other home.
    for (starts, other) in [(&emil, &kari), (&kari, &emil)] {
        let chat = starts.chats.start(ChatKind::Group, "Garden", "🌻", &[other.address], false).unwrap();
        starts.chats.say(chat, "Let us talk").unwrap();
        other.reads(chat, "Let us talk").await;
        // Kari cannot find Anna, so it is Emil who brings her along.
        if starts.address != emil.address {
            starts.chats.change(chat, Wish::MakeAdmin(emil.address)).unwrap();
        }
        while emil.chats.change(chat, Wish::Add(vec![anna.address])).is_err() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        all_in(&[&emil, &anna, &kari], chat).await;
        at_anna.caller.call(chat, true);
        let ring = at_kari.rings().await;
        assert!(ring.group);
        for person in [&emil, &kari] {
            let anna_alone = |all: &[GoingCall]| all.len() == 1 && all[0].people == [anna.address];
            goes_on(person, "that Anna calls", anna_alone).await;
        }
        at_kari.caller.answer(ring.id, true);
        at_emil.caller.answer(at_emil.rings().await.id, true);
        for phone in &phones {
            phone.hears(2).await;
        }
        goes_on(&kari, "all three", |all| all.len() == 1 && all[0].people.len() == 3 && all[0].video).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        for phone in &phones {
            let quality = phone.hears(2).await.quality;
            println!("In the group: {quality:?}");
            assert!(quality.made_up < 0.15, "{quality:?}");
        }
        at_kari.caller.hang_up(ring.id);
        goes_on(&kari, "the other two", |all| all.len() == 1 && all[0].people.len() == 2).await;
        at_emil.hears(1).await;
        at_emil.caller.hang_up(ring.id);
        at_anna.is_quiet().await;
        goes_on(&kari, "that it is over", <[_]>::is_empty).await;
    }

    // Kari's hub goes off in the middle of a call. Nobody waits for somebody who cannot come back.
    at_emil.caller.call(chat, true);
    at_kari.caller.answer(at_kari.rings().await.id, true);
    tokio::join!(at_emil.hears(1), at_kari.hears(1));
    let start = Instant::now();
    other.running.stop().await.unwrap();
    // Depending on whose hub keeps the chat, one of them only loses the other, and one the whole call.
    let is_broken = |calls: &[CallView]| calls[0].interrupted || calls[0].others.iter().any(|it| it.lost);
    tokio::join!(at_emil.sees("that Kari is lost", is_broken), at_kari.sees("that Emil is lost", is_broken));
    println!("Emil knows after {:?}", start.elapsed());
    // They may come back for half a minute.
    tokio::time::sleep(Duration::from_secs(15)).await;
    at_emil.is_quiet().await;
    println!("It is over after {:?}", start.elapsed());
    goes_on(&emil, "that it is over", <[_]>::is_empty).await;
    drop((phones, emil, anna, kari));
    hub.running.stop().await.unwrap();
}
