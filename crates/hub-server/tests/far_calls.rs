//! Calls between people of different homes: two complete hubs, and on every side what the app has, with made-up sound
//! and pictures.

mod common;

use std::{
    net::SocketAddr,
    path::Path,
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};

use common::{TestHub, family, form, people::Person};
use futures::StreamExt;
use hub_calls::{CallView, Caller, Ending, Setup, Stage};
use hub_client::{
    Hub as FoundHub, Session,
    messenger::{ChatKind, Wish},
    protocol::{HubLink, chats::GoingCall},
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    runtime::Handle,
    sync::mpsc::UnboundedReceiver,
};
use uuid::Uuid;

struct Phone {
    caller: Caller,
    ended: Mutex<UnboundedReceiver<Ending>>,
    _phone: hub_call_in::Phone,
}

impl Phone {
    fn of(person: &Person) -> Self {
        let setup = Setup { pretend: true, ..Setup::default() };
        let (session, chats) = (person.session.clone(), person.chats.clone());
        let (phone, ended) = hub_call_in::Phone::start(session, chats, setup, &Handle::current()).unwrap();
        Self { caller: phone.caller.clone(), ended: Mutex::new(ended), _phone: phone }
    }

    /// How the calls ended that began here.
    fn over(&self) -> Vec<Ending> {
        let mut ended = self.ended.lock().unwrap();
        std::iter::from_fn(|| ended.try_recv().ok()).collect()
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
        self.sees("that everyone speaks", hears).await.remove(0)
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
        assert!(start.elapsed() < Duration::from_secs(20), "not everyone came in");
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

/// Emil and Anna live in one home, and Kari in another one that is connected with it.
async fn two_homes(hub: &TestHub, link: &HubLink) -> (Session, Session, Session) {
    let (emil, anna) = family(hub).await;
    let place = hub_client::SignUp { hub_name: Some("Kari's place".into()), ..form("kari", "Kari", "horse correct") };
    let kari = FoundHub::from_link(link).await.unwrap().sign_up(link, place).await.unwrap();
    let invitation = emil.invite_home(vec![emil.me().await.unwrap().person.id]).await.unwrap();
    kari.connect_home(invitation.link, vec![kari.me().await.unwrap().person.id]).await.unwrap();
    (emil, anna, kari)
}

async fn who_know_each_other(sessions: [&Session; 3], folder: &Path) -> (Person, Person, Person) {
    let [emil, anna, kari] = sessions.map(|session| Person::open(session, folder));
    let (emil, anna, kari) = tokio::join!(emil, anna, kari);
    for (one, two) in [(&emil, &kari), (&kari, &emil), (&emil, &anna)] {
        one.sees("someone to write to", |view| {
            view.contacts.iter().find(|it| it.address == two.address && it.identity.is_some()).map(drop)
        })
        .await;
    }
    (emil, anna, kari)
}

#[tokio::test(flavor = "multi_thread")]
async fn two_homes_call_each_other() {
    let folder = tempfile::tempdir().unwrap();
    let (hub, other) = tokio::join!(TestHub::start(), TestHub::start());
    let (emil, anna, kari) = two_homes(&hub, &other.setup_link()).await;
    let (emil, anna, kari) = who_know_each_other([&emil, &anna, &kari], folder.path()).await;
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
        assert_eq!(one.over(), [Ending::Declined]);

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
        let over = one.over();
        assert!(matches!(over[..], [Ending::Done { .. }]), "{over:?}");
        assert!(two.over().is_empty());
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

/// The same device in another place, where none of the addresses at home lead anywhere.
async fn elsewhere(session: Session) -> Session {
    let changes = tokio::spawn(session.changes().for_each(|_| async {}));
    let start = Instant::now();
    let mut saved = loop {
        let saved = serde_json::to_value(session.save()).unwrap();
        if saved.get("place").is_some() {
            break saved;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "the hub does not say where it is");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    changes.abort();
    drop(session);
    saved["addresses"] = serde_json::json!(["127.0.0.1:1"]);
    let session = Session::restore(serde_json::from_value(saved).unwrap()).await.unwrap();
    assert!(session.hub().is_away());
    session
}

#[tokio::test(flavor = "multi_thread")]
async fn somebody_calls_home_from_elsewhere() {
    let folder = tempfile::tempdir().unwrap();
    let (hub, other) = tokio::join!(TestHub::start_with(|config| config.unlisted = true), TestHub::start());
    let (emil, anna, kari) = two_homes(&hub, &other.setup_link()).await;
    emil.open_from_anywhere(true).await.unwrap();
    let emil = elsewhere(emil).await;

    let (emil, anna, kari) = who_know_each_other([&emil, &anna, &kari], folder.path()).await;
    let [at_emil, at_anna, at_kari] = [&emil, &anna, &kari].map(Phone::of);
    for (who, at_other) in [(&anna, &at_anna), (&kari, &at_kari)] {
        for starts in [&emil, who] {
            // Each home keeps one of the chats with Kari.
            let kind = if starts.address == emil.address { ChatKind::Direct } else { ChatKind::Group };
            let with = if starts.address == emil.address { who } else { &emil };
            let chat = starts.chats.start(kind, "Talk", "", &[with.address], false).unwrap();
            starts.chats.say(chat, "Can I call?").unwrap();
            all_in(&[&emil, who], chat).await;
            for (one, two) in [(&at_emil, at_other), (at_other, &at_emil)] {
                one.caller.call(chat, true);
                let ring = two.rings().await;
                let start = Instant::now();
                two.caller.answer(ring.id, true);
                tokio::join!(one.hears(1), two.hears(1));
                println!("Both hear each other after {:?}", start.elapsed());
                tokio::time::sleep(Duration::from_secs(2)).await;
                for phone in [one, two] {
                    let quality = phone.hears(1).await.quality;
                    println!("{quality:?}");
                    assert!(quality.made_up < 0.15, "{quality:?}");
                }
                two.caller.hang_up(ring.id);
                tokio::join!(one.is_quiet(), two.is_quiet());
                let over = one.over();
                assert!(matches!(over[..], [Ending::Done { .. }]), "{over:?}");
                goes_on(&emil, "that it is over", <[_]>::is_empty).await;
            }
        }
    }
    drop((at_emil, at_anna, at_kari, emil, anna, kari));
    tokio::join!(async { hub.running.stop().await.unwrap() }, async { other.running.stop().await.unwrap() });
}

/// A hub as people run it, which can go off at any moment.
struct Program {
    data: TempDir,
    listen: SocketAddr,
    running: Child,
}

impl Program {
    fn command(data: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_homehub-server"));
        command.arg("--data").arg(data).env("HOMEHUB_LOG", "info,sqlx=warn");
        command
    }

    /// Answers when the hub is ready.
    async fn run(data: &Path, listen: SocketAddr) -> Child {
        let mut command = Self::command(data);
        command.args([
            "--homes-only-here",
            "--guests-only-here",
            "--unlisted",
            "--no-photo-search",
            "--no-photo-reading",
            "--no-transcription",
        ]);
        command.args(["--apps-listen", "127.0.0.1:0", "--listen", &listen.to_string()]);
        command.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut running = command.spawn().unwrap();
        let mut log = BufReader::new(running.stderr.take().unwrap()).lines();
        let mut last = String::new();
        while !last.contains("The hub is running") {
            last = log.next_line().await.unwrap().unwrap_or_else(|| panic!("the hub did not start: {last}"));
        }
        // It has to be able to say more.
        tokio::spawn(async move { while let Ok(Some(_)) = log.next_line().await {} });
        running
    }

    async fn start() -> (Self, HubLink) {
        let data = tempfile::tempdir().unwrap();
        let mut running = Self::run(data.path(), "127.0.0.1:0".parse().unwrap()).await;
        let mut says = BufReader::new(running.stdout.take().unwrap()).lines();
        let link: HubLink = loop {
            if let Ok(link) = says.next_line().await.unwrap().unwrap().parse() {
                break link;
            }
        };
        let listen = link.addresses[0].parse().unwrap();
        (Self { data, listen, running }, link)
    }

    /// Nobody hears a goodbye.
    async fn goes_off(&mut self) {
        self.running.kill().await.unwrap();
    }

    async fn is_back(&mut self) {
        self.running = Self::run(self.data.path(), self.listen).await;
    }

    async fn stop(mut self) {
        assert!(Self::command(self.data.path()).arg("stop").status().await.unwrap().success());
        self.running.wait().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_rings_again_in_a_home_whose_hub_went_off() {
    let folder = tempfile::tempdir().unwrap();
    let (hub, (mut other, link)) = tokio::join!(TestHub::start(), Program::start());
    let (emil, anna, kari) = two_homes(&hub, &link).await;
    let (emil, anna, kari) = who_know_each_other([&emil, &anna, &kari], folder.path()).await;
    let (at_emil, at_kari) = (Phone::of(&emil), Phone::of(&kari));
    // Each home keeps one of the chats.
    for (starts, with) in [(&emil, &kari), (&kari, &emil)] {
        let kind = if starts.address == emil.address { ChatKind::Direct } else { ChatKind::Group };
        let chat = starts.chats.start(kind, "Talk", "", &[with.address], false).unwrap();
        starts.chats.say(chat, "Can I call?").unwrap();
        all_in(&[&emil, &kari], chat).await;
        at_emil.caller.call(chat, true);
        at_kari.rings().await;
        other.goes_off().await;
        at_kari.is_quiet().await;
        tokio::time::sleep(Duration::from_secs(6)).await;
        other.is_back().await;
        let start = Instant::now();
        let ring = at_kari.rings().await;
        println!("Rings again {:?} after the hub is back", start.elapsed());
        assert!(start.elapsed() < Duration::from_secs(5));
        let calls = at_emil.caller.calls().borrow().clone();
        assert!(matches!(calls[..], [CallView { stage: Stage::Calling, .. }]), "{calls:?}");
        at_kari.caller.answer(ring.id, true);
        tokio::join!(at_emil.hears(1), at_kari.hears(1));
        println!("Both hear each other {:?} after the hub is back", start.elapsed());
        at_kari.caller.hang_up(ring.id);
        tokio::join!(at_emil.is_quiet(), at_kari.is_quiet());
    }
    drop((at_emil, at_kari, emil, anna, kari));
    tokio::join!(async { hub.running.stop().await.unwrap() }, other.stop());
}
