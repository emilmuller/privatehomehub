//! Two complete hubs that connect with each other.

mod common;

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use common::{TestHub, family, form, owner, refusal};
use futures::future::BoxFuture;
use hub_client::{
    Error, Hub as FoundHub, Session,
    protocol::{
        Audience, ProblemCode,
        homes::{Access, HOMES, HomeState, Homes, OtherHome, PEOPLE},
    },
};
use hub_homes::{HomeNews, Outsider, Share, Shareable, Sharer, Thing};
use tokio::sync::{Semaphore, mpsc};
use uuid::Uuid;

async fn sees<T>(session: &Session, what: &str, look: impl Fn(&Homes) -> Option<T>) -> T {
    for _ in 0..400 {
        let homes = session.homes().await.unwrap();
        if let Some(found) = look(&homes) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never saw {what}: {:#?}", session.homes().await)
}

fn only(homes: &Homes) -> Option<&OtherHome> {
    homes.homes.first()
}

async fn is_here(session: &Session) -> Uuid {
    sees(session, "the other home", |homes| only(homes).filter(|home| home.state == HomeState::Here).map(|it| it.id))
        .await
}

/// Kari, who lives alone.
async fn neighbour(hub: &TestHub) -> Session {
    let link = hub.setup_link();
    let form = hub_client::SignUp { hub_name: Some("Kari's place".into()), ..form("kari", "Kari", "horse correct") };
    FoundHub::from_link(&link).await.unwrap().sign_up(&link, form).await.unwrap()
}

async fn two() -> (TestHub, TestHub) {
    tokio::join!(TestHub::start(), TestHub::start())
}

fn refuses(answer: Result<impl std::fmt::Debug, Error>) -> ProblemCode {
    refusal(answer.unwrap_err())
}

#[tokio::test]
async fn homes_connect_and_see_what_people_share() {
    let (hub, other) = two().await;
    let ((emil, anna), kari) = tokio::join!(family(&hub), neighbour(&other));
    let me = emil.me().await.unwrap().person.id;
    let anna_person = anna.me().await.unwrap().person.id;

    // Only administrators connect homes.
    assert_eq!(refuses(anna.invite_home(vec![]).await), ProblemCode::NotAllowed);
    // Emil can let himself be found, but does not decide for Anna.
    let invitation = emil.invite_home(vec![me, anna_person]).await.unwrap();
    assert_eq!(emil.homes().await.unwrap().invitations.len(), 1);
    assert_eq!(anna.homes().await.unwrap().invitations.len(), 0);
    assert_eq!(refuses(emil.connect_home(invitation.link.clone(), vec![]).await), ProblemCode::Refused);
    assert_eq!(refuses(kari.connect_home("https://example.com".into(), vec![]).await), ProblemCode::Refused);

    let mut news = hub.running.homes().news();
    let message = format!("Hi Kari! Connect with us: {}", invitation.link);
    let theirs = kari.connect_home(message, vec![]).await.unwrap();
    assert_eq!(theirs.name, "The Müllers");
    let (here, there) = tokio::join!(is_here(&emil), is_here(&kari));
    assert_eq!(there, theirs.id);
    let ours = sees(&emil, "Kari's place", |homes| only(homes).cloned()).await;
    assert_eq!((ours.name.as_str(), ours.people.len(), ours.shares.len()), ("Kari's place", 0, 1));
    assert_eq!(ours.number, kari.homes().await.unwrap().number);
    assert!(emil.homes().await.unwrap().invitations.is_empty());

    // Kari finds Emil and nobody else.
    let found =
        sees(&kari, "Emil", |homes| only(homes).map(|home| home.people.clone()).filter(|p| !p.is_empty())).await;
    assert_eq!(found.iter().map(|person| person.name.as_str()).collect::<Vec<_>>(), ["Emil Müller"]);
    assert_eq!(found[0].account, Some(emil.me().await.unwrap().user_id));
    // Anna decides for herself, and nobody else does.
    assert_eq!(refuses(emil.let_find(here, anna_person, true).await), ProblemCode::NotAllowed);
    anna.let_find(here, anna_person, true).await.unwrap();
    sees(&kari, "Anna", |homes| only(homes).filter(|home| home.people.len() == 2).map(drop)).await;
    let shares = emil.homes().await.unwrap().homes[0].shares.clone();
    let hers = shares.iter().find(|share| share.item == anna_person.to_string()).unwrap();
    assert!(!hers.is_mine);
    assert_eq!(refuses(emil.stop_sharing_with_home(here, hers.id).await), ProblemCode::NotAllowed);
    anna.stop_sharing_with_home(here, hers.id).await.unwrap();
    sees(&kari, "only Emil", |homes| only(homes).filter(|home| home.people.len() == 1).map(drop)).await;

    // What Anna shares alone is nobody else's business, not even that she does.
    let homes = hub.running.homes();
    let secret = Share {
        area: "calendar",
        item: "42",
        label: "Surprise party",
        by: anna.me().await.unwrap().user_id,
        audience: Audience::Private,
        shows: &[],
        access: Access::Read,
    };
    homes.share(here, secret).await.unwrap();
    assert!(homes.may(here, "calendar", "42").await.unwrap());
    assert!(!homes.may(here, "calendar", "43").await.unwrap());
    let labels = async |session: &Session| {
        let homes = session.homes().await.unwrap();
        homes.homes[0].shares.iter().any(|share| share.label == "Surprise party")
    };
    assert!(labels(&anna).await && !labels(&emil).await);

    // The hub hears that they came, which other parts of the hub build on. News from there can be faster.
    let came = async { while news.recv().await.unwrap() != HomeNews::Came(here) {} };
    tokio::time::timeout(Duration::from_secs(20), came).await.expect("they came");

    // Ending it ends everything, on both sides.
    emil.end_home(here).await.unwrap();
    assert!(emil.homes().await.unwrap().homes.is_empty());
    assert!(!homes.may(here, "calendar", "42").await.unwrap());
    let ended = |homes: &Homes| only(homes).filter(|home| matches!(home.state, HomeState::Ended { .. })).cloned();
    let ended = sees(&kari, "the end", ended).await;
    assert!(ended.people.is_empty() && ended.shares.is_empty());
    // The same link does not bring it back.
    emil.invite_home(vec![]).await.unwrap();
    assert_eq!(refuses(kari.connect_home(invitation.link, vec![]).await), ProblemCode::LinkNotValid);
    kari.end_home(there).await.unwrap();
    assert!(kari.homes().await.unwrap().homes.is_empty());
    tokio::join!(async { hub.running.stop().await.unwrap() }, async { other.running.stop().await.unwrap() });
}

/// Things that take a while to look at.
struct Slow {
    looks: mpsc::UnboundedSender<()>,
    go_on: Arc<Semaphore>,
}

impl Shareable for Slow {
    fn area(&self) -> &'static str {
        "slow"
    }

    fn thing<'a>(&'a self, _: Sharer, _: &'a str) -> BoxFuture<'a, anyhow::Result<Option<Thing>>> {
        Box::pin(async {
            _ = self.looks.send(());
            self.go_on.acquire().await?.forget();
            Ok(Some(Thing {
                name: "Holiday".into(),
                icon: None,
                ways: vec![Access::Busy, Access::Read, Access::Edit],
                audience: Audience::Home,
                can_move: false,
                state: String::new(),
                shows: vec![],
            }))
        })
    }
}

#[tokio::test]
async fn what_somebody_takes_back_stays_taken_back() {
    let (hub, other) = two().await;
    let (emil, kari) = tokio::join!(owner(&hub), neighbour(&other));
    let invitation = emil.invite_home(vec![]).await.unwrap();
    kari.connect_home(invitation.link, vec![]).await.unwrap();
    let here = is_here(&emil).await;
    let by = emil.me().await.unwrap().user_id;
    // It would ask what it may see, and the hub looks at the things for that too.
    other.running.stop().await.unwrap();

    let homes = hub.running.homes();
    let (looks, mut looked) = mpsc::unbounded_channel();
    let go_on = Arc::new(Semaphore::new(0));
    homes.offers(vec![Arc::new(Slow { looks, go_on: go_on.clone() })]);
    let share = async |access| {
        let shows = &[];
        let audience = Audience::Home;
        homes
            .share(here, Share { area: "slow", item: "1", label: "Holiday", by, audience, shows, access })
            .await
            .unwrap();
    };
    share(Access::Edit).await;
    // The hub is about to follow what became of the thing, and only then the other home may do less with it.
    looked.recv().await.unwrap();
    share(Access::Busy).await;
    go_on.add_permits(1);
    // When it looks again, it is done with the first time.
    looked.recv().await.unwrap();
    let given = homes.given(Outsider::Home(here), "slow", "1").await.unwrap().unwrap();
    assert_eq!(given.access, Access::Busy);
    go_on.add_permits(1000);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn homes_find_each_other_after_both_were_off() {
    let (hub, other) = two().await;
    let (emil, kari) = tokio::join!(owner(&hub), neighbour(&other));
    let invitation = emil.invite_home(vec![]).await.unwrap();
    kari.connect_home(invitation.link.clone(), vec![]).await.unwrap();
    let here = is_here(&emil).await;

    // An invitation works for one home. Somebody who found it later gets nothing.
    let third = TestHub::start().await;
    let eve = owner(&third).await;
    assert_eq!(refuses(eve.connect_home(invitation.link, vec![]).await), ProblemCode::LinkNotValid);
    third.running.stop().await.unwrap();

    // One is off, and what is sent to it waits.
    let mut config = other.config.clone();
    config.listen = other.running.address;
    other.running.stop().await.unwrap();
    sees(&emil, "that they are away", |homes| {
        only(homes).filter(|home| matches!(home.state, HomeState::Away { since: Some(_) })).map(drop)
    })
    .await;
    let homes = hub.running.homes();
    assert!(homes.get::<()>(here, "/people").await.unwrap_err().is_away());
    let changes = |topic: &str| serde_json::json!({ "topics": [topic] });
    homes.post_later(here, "/nonsense", &changes("lost")).await.unwrap();
    for topic in ["first", "second"] {
        homes.post_later(here, "/changed", &changes(topic)).await.unwrap();
    }
    let hub = hub.restart().await;
    let back = hub_server::Hub::start(&config).await.unwrap();
    let mut news = back.homes().news();
    let heard = async {
        let mut heard = Vec::new();
        while heard.len() < 2 {
            if let HomeNews::Changed(_, topic) = news.recv().await.unwrap()
                && topic != PEOPLE
            {
                heard.push(topic);
            }
        }
        heard
    };
    assert_eq!(tokio::time::timeout(Duration::from_secs(20), heard).await.unwrap(), ["first", "second"]);

    // Apps hear about it live, and a new name arrives without anybody asking.
    let emil = emil_again(&hub).await;
    is_here(&emil).await;
    use futures::StreamExt;
    let mut live = std::pin::pin!(emil.changes());
    live.next().await;
    kari.rename_hub("Kari and Leo").await.unwrap();
    assert!(common::hears(&mut live, HOMES).await);
    sees(&emil, "the new name", |homes| only(homes).filter(|home| home.name == "Kari and Leo").map(drop)).await;
    hub.running.stop().await.unwrap();
    back.stop().await.unwrap();
}

async fn emil_again(hub: &TestHub) -> Session {
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    found.sign_in("Emil", "correct horse").await.unwrap()
}

#[tokio::test]
async fn no_news_gets_lost_between_homes() {
    let (hub, other) = two().await;
    let (emil, kari) = tokio::join!(owner(&hub), neighbour(&other));
    let invitation = emil.invite_home(vec![]).await.unwrap();
    let mut heard = other.running.homes().news();
    kari.connect_home(invitation.link, vec![]).await.unwrap();
    let here = is_here(&emil).await;
    let homes = hub.running.homes();

    // Far more than fits into one go.
    let mut topics: std::collections::HashSet<String> = (0..350).map(|topic| format!("topic {topic}")).collect();
    for topic in &topics {
        homes.tell(here, topic);
    }
    let all = async {
        while !topics.is_empty() {
            if let HomeNews::Changed(_, topic) = heard.recv().await.unwrap() {
                topics.remove(&topic);
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), all).await.unwrap();

    // Something fails twice, and is looked at once more because of news in the middle, but never twice at a time.
    let (busy, looks) = (Arc::new(tokio::sync::Mutex::new(())), Arc::new(AtomicUsize::new(0)));
    let look = |busy: &Arc<tokio::sync::Mutex<()>>, looks: &Arc<AtomicUsize>| {
        let (busy, looks) = (busy.clone(), looks.clone());
        move || {
            let (busy, looks) = (busy.clone(), looks.clone());
            async move {
                let _busy = busy.try_lock().expect("one at a time");
                tokio::time::sleep(Duration::from_millis(50)).await;
                if looks.fetch_add(1, Ordering::SeqCst) < 2 { Err(anyhow::anyhow!("not now")) } else { Ok(()) }
            }
        }
    };
    homes.learn(here, "something", look(&busy, &looks));
    let wait = async |many: usize| {
        let enough = async {
            while looks.load(Ordering::SeqCst) < many {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), enough).await.unwrap();
    };
    wait(2).await;
    tokio::time::sleep(Duration::from_millis(520)).await;
    for _ in 0..5 {
        homes.learn(here, "something", look(&busy, &looks));
    }
    wait(4).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(looks.load(Ordering::SeqCst), 4);
    tokio::join!(async { hub.running.stop().await.unwrap() }, async { other.running.stop().await.unwrap() });
}

/// What this checks is written down in `docs/between-homes.md`. Whoever has changed the hub can check a running one with
/// `cargo run -p hub-conformance`.
#[tokio::test(flavor = "multi_thread")]
async fn this_hub_follows_the_rules_between_homes() {
    let hub = TestHub::start_with(|config| config.between_homes = None).await;
    let emil = owner(&hub).await;
    let invitation = emil.invite_home(vec![]).await.unwrap();
    let rules = hub_conformance::check(&invitation.link.parse().unwrap()).await.unwrap();
    let broken: Vec<_> = rules.iter().filter(|rule| rule.problem.is_some()).collect();
    assert!(broken.is_empty(), "{broken:#?}");
    assert_eq!(rules.len(), 14);
    let home = sees(&emil, "that it is over", |homes| {
        only(homes).filter(|home| matches!(home.state, HomeState::Ended { .. })).cloned()
    });
    assert_eq!(home.await.name, "Conformance check");
    hub.running.stop().await.unwrap();
}
