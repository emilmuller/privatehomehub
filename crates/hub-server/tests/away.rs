//! Devices that are not at home, and come through the internet. Here the internet ends at this computer.

mod common;

use std::time::Duration;

use common::{TestHub, family, form, owner, refusal};
use futures::{Stream, StreamExt};
use hub_client::{
    Error, Hub as FoundHub, SavedSession, Session,
    protocol::{Changed, FromAnywhere, HubLink, ProblemCode},
};
use serde_json::json;

/// Waits until the device was told how to find the hub from elsewhere, or that it no longer can.
async fn told(session: &Session, on: bool) -> SavedSession {
    let learned = async {
        loop {
            let saved = serde_json::to_value(session.save()).unwrap();
            if saved.get("place").is_some() == on {
                return serde_json::from_value(saved).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), learned).await.expect("the hub says where it is")
}

/// The same device in another place, where none of the addresses at home lead anywhere.
fn elsewhere(saved: SavedSession) -> SavedSession {
    let mut saved = serde_json::to_value(saved).unwrap();
    saved["addresses"] = json!(["127.0.0.1:1"]);
    serde_json::from_value(saved).unwrap()
}

/// Keeps listening, as an open app does.
fn open(session: &Session) -> tokio::task::JoinHandle<()> {
    let changes = session.changes();
    tokio::spawn(changes.for_each(|_| async {}))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_finds_its_hub_from_elsewhere_and_only_if_the_owner_wants_that() {
    // The hub does not say on the network that it is here, because nobody at another place hears that.
    let hub = TestHub::start_with(|config| config.unlisted = true).await;
    let (emil, anna) = family(&hub).await;
    let _apps = (open(&emil), open(&anna));

    assert!(!emil.from_anywhere().await.unwrap().who.on);
    let nowhere = elsewhere(told(&anna, false).await);
    assert!(matches!(Session::restore(nowhere).await, Err(Error::Unreachable)));
    assert_eq!(
        refusal(anna.set_from_anywhere(FromAnywhere { on: true, browsers: false }).await.unwrap_err()),
        ProblemCode::NotAllowed
    );

    emil.set_from_anywhere(FromAnywhere { on: true, browsers: false }).await.unwrap();
    assert!(emil.from_anywhere().await.unwrap().who.on);
    let saved = elsewhere(told(&anna, true).await);
    assert!(serde_json::to_string(&saved).unwrap().len() < 2000, "a credential store takes it");
    drop(anna);

    let away = Session::restore(saved.clone()).await.unwrap();
    assert_eq!(away.me().await.unwrap().username, "anna");
    assert!(away.hub().address().is_none() && !away.hub().is_here());
    assert!(!serde_json::to_string(&away.save()).unwrap().contains("\"127.0.0.1:0"));
    // Changes arrive as they do at home.
    let mut changes = Box::pin(away.changes());
    assert!(changes.next().await.unwrap().topics.is_none());
    let kari = emil.add_person("Kari").await.unwrap();
    while !changes.next().await.unwrap().concerns(&["entities", "people"]) {}
    assert!(away.people().await.unwrap().iter().any(|person| person.person.id == kari.id));

    // It is as much of a sign-in as at home, and nothing else gets in.
    away.sign_out().await.unwrap();
    assert_eq!(refusal(away.people().await.unwrap_err()), ProblemCode::SignedOut);
    drop((away, changes));
    let known = FoundHub::find_again(&emil.hub().known(), None).await.unwrap().known();
    let known = hub_client::KnownHub { addresses: vec!["127.0.0.1:1".into()], ..known };
    assert!(matches!(FoundHub::find_again(&known, None).await, Err(Error::Unreachable)));

    // Whoever signed out can come back from there.
    let locked = saved.locked();
    let found = FoundHub::find_again(&known, Some(&locked)).await.unwrap();
    assert!(matches!(found.sign_in_again(&locked, "wrong horse").await, Err(Error::WrongPassword)));
    let back = found.sign_in_again(&locked, "battery staple").await.unwrap();
    assert_eq!(back.me().await.unwrap().username, "anna");

    // A device that was signed out elsewhere does not even get to the door.
    let lost = elsewhere(back.save());
    let phone = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    let phone = phone.sign_in("anna", "battery staple").await.unwrap();
    let other = phone.devices().await.unwrap().into_iter().find(|device| !device.current).unwrap();
    phone.sign_out_device(other.id).await.unwrap();
    drop((back, found));
    assert!(matches!(Session::restore(lost).await, Err(Error::Unreachable)));

    // And the owner can close it again, for those who are inside as well.
    let _phone = open(&phone);
    let away = Session::restore(elsewhere(told(&phone, true).await)).await.unwrap();
    emil.set_from_anywhere(FromAnywhere { on: false, browsers: false }).await.unwrap();
    told(&phone, false).await;
    assert!(matches!(away.people().await, Err(Error::Unreachable)));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn somebody_who_lives_elsewhere_can_use_an_invitation() {
    let hub = TestHub::start_with(|config| config.unlisted = true).await;
    let emil = owner(&hub).await;
    emil.set_from_anywhere(FromAnywhere { on: true, browsers: false }).await.unwrap();
    let kari = emil.add_person("Kari").await.unwrap();
    let link: HubLink = emil.invite(kari.id, false).await.unwrap().link.parse().unwrap();
    let link = HubLink { addresses: vec!["127.0.0.1:1".into()], ..link };

    let found = FoundHub::from_link(&link).await.unwrap();
    assert_eq!(found.inspect(&link).await.unwrap().person_name.as_deref(), Some("Kari"));
    let kari = found.sign_up(&link, form("kari", "Kari", "battery staple")).await.unwrap();
    // The link is used up, but she is known now.
    drop(found);
    assert_eq!(kari.me().await.unwrap().username, "kari");
    let _app = open(&kari);
    let again = Session::restore(elsewhere(told(&kari, true).await)).await.unwrap();
    assert_eq!(again.me().await.unwrap().username, "kari");
    assert!(matches!(FoundHub::from_link(&link).await, Err(Error::Unreachable)));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_that_was_off_is_found_again_from_elsewhere() {
    let hub = TestHub::start_with(|config| config.unlisted = true).await;
    let emil = owner(&hub).await;
    emil.set_from_anywhere(FromAnywhere { on: true, browsers: false }).await.unwrap();
    let app = open(&emil);
    let away = Session::restore(elsewhere(told(&emil, true).await)).await.unwrap();
    app.abort();
    drop(emil);

    let mut changes = Box::pin(away.changes_and_silences());
    assert!(changes.next().await.unwrap().is_ok());
    let hub = hub.restart().await;
    everything(&mut changes).await;
    assert!(away.from_anywhere().await.unwrap().who.on);
    assert!(away.hub().address().is_none());

    // This device is at home again, and hears where the hub is there. It takes the short way as soon as it notices.
    away.me().await.unwrap();
    everything(&mut changes).await;
    assert_eq!(away.hub().address(), Some(hub.running.address.to_string()));
    assert!(away.from_anywhere().await.unwrap().who.on);
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_chooses_a_relay_that_is_not_there() {
    let hub = TestHub::start_with(|config| config.unlisted = true).await;
    let (emil, anna) = family(&hub).await;
    let now = async || emil.from_anywhere().await.unwrap().relay;
    assert_eq!((now().await.address, now().await.is_fixed), (None, false), "a new hub uses the public ones");

    let nowhere = || Some("http://127.0.0.1:9".to_owned());
    assert_eq!(refusal(anna.choose_relay(nowhere()).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna.new_relay().await.unwrap_err()), ProblemCode::NotAllowed);
    // The hub itself answers there, but not like a relay.
    let page = format!("http://{}", hub.running.address);
    for wrong in [nowhere(), Some(page), Some("ftp://relay.example.com".into()), Some(String::new())] {
        assert_eq!(refusal(emil.choose_relay(wrong).await.unwrap_err()), ProblemCode::Refused);
    }
    assert_eq!(now().await.address, None);
    let new = emil.new_relay().await.unwrap();
    assert!(!new.downloads, "whoever builds the hub also builds the relay");
    assert_eq!(new.command, emil.new_relay().await.unwrap().command, "the hub knows the address of its relay already");
    hub.running.stop().await.unwrap();

    let hub = TestHub::start_with(|config| config.relays = vec!["http://127.0.0.1:9/".into()]).await;
    let emil = owner(&hub).await;
    let relay = emil.from_anywhere().await.unwrap().relay;
    assert_eq!((relay.address.as_deref(), relay.is_fixed), (Some("http://127.0.0.1:9/"), true));
    assert_eq!(refusal(emil.choose_relay(None).await.unwrap_err()), ProblemCode::Refused, "an option decides");
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_soon_knows_that_the_hub_is_gone() {
    let hub = TestHub::start_with(|config| config.unlisted = true).await;
    let emil = owner(&hub).await;
    let mut changes = Box::pin(emil.changes_and_silences());
    assert!(changes.next().await.unwrap().is_ok());
    let address = hub.running.address;
    hub.running.stop().await.unwrap();
    // Something is there that never answers, which takes longer to notice than nothing at all.
    let _silent = tokio::net::TcpListener::bind(address).await.unwrap();
    let silent = async { while changes.next().await.unwrap().is_ok() {} };
    tokio::time::timeout(Duration::from_secs(3), silent).await.expect("the app says that the hub is gone");
}

/// Waits until the app starts to listen anew.
async fn everything(changes: &mut (impl Stream<Item = Result<Changed, Error>> + Unpin)) {
    let anew = async { while !changes.next().await.unwrap().is_ok_and(|changed| changed.topics.is_none()) {} };
    tokio::time::timeout(Duration::from_secs(20), anew).await.expect("the app finds the hub again");
}
