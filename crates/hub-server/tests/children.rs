//! What a child may do by itself, and how those who manage it decide about the rest.

mod common;

use std::{collections::BTreeSet, time::Duration};

use common::{
    TestHub, family, form,
    friends::until,
    model::model,
    people::{Person, texts},
    program::OtherHub,
    refusal,
    ways::ways,
};
use hub_client::{
    Error, Hub as FoundHub, Session,
    messenger::{Address, ChatKind, Post, PostError, View},
    protocol::{
        HubLink, ProblemCode,
        accounts::{NewAccount, Part, Places},
        activity::Filter,
        ai::{Answer, Call, NewConversation, WaitsFor},
        children::{ChildArea, ChildRequest, ChildRule, Lasts},
        house::{Command, Device},
        notices::{Does, Notice, PressNotice, Weight},
        plugins::{BuildPlugin, Step},
    },
};
use hub_web::wish;
use uuid::Uuid;

/// Leo is a child, and only Anna manages him.
async fn leo_of(emil: &Session, anna: &Session) -> (Session, Uuid) {
    let leo = anna.add_person("Leo").await.unwrap().id;
    let link: HubLink = emil.invite(leo, true).await.unwrap().link.parse().unwrap();
    let found = FoundHub::from_link(&link).await.unwrap();
    (found.sign_up(&link, form("leo", "Leo", "blue tractor!")).await.unwrap(), leo)
}

/// Somebody else's home, with an app that is open.
async fn neighbour(host: &Session, folder: &std::path::Path) -> (OtherHub, Person) {
    let hub = OtherHub::start().await;
    let link = hub.setup_link();
    let form = hub_client::SignUp { hub_name: Some("Kari's place".into()), ..form("kari", "Kari", "horse correct") };
    let kari = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form).await.unwrap();
    let me = kari.me().await.unwrap().person.id;
    let invitation = host.invite_home(vec![]).await.unwrap();
    kari.connect_home(invitation.link, vec![me]).await.unwrap();
    (hub, Person::open(&kari, folder).await)
}

/// Whether somebody has said no, or will. Before that, an error says that they were asked.
fn is_denied(error: &Error) -> bool {
    let words = error.to_string();
    assert!(matches!(error, Error::Refused(problem) if problem.code == ProblemCode::NeedsPermission), "{error:?}");
    words.contains("don't allow")
}

async fn waiting(session: &Session, child: Uuid) -> Vec<ChildRequest> {
    session.child_permissions(child).await.unwrap().waiting().cloned().collect()
}

/// The next thing that a child waits for.
async fn asks(session: &Session, child: Uuid) -> ChildRequest {
    until("a request", || async { waiting(session, child).await.into_iter().next() }).await
}

async fn permission_notices(session: &Session) -> Vec<Notice> {
    let notices = session.notices().await.unwrap();
    notices.into_iter().filter(|notice| notice.id.starts_with("permissions:")).collect()
}

fn titles(notices: &[Notice]) -> Vec<&str> {
    notices.iter().map(|notice| notice.title.as_str()).collect()
}

async fn press(session: &Session, label: &str) {
    let notices = permission_notices(session).await;
    let found = notices.iter().find_map(|notice| {
        let press = notice.presses.iter().find(|press| press.label == label)?;
        let Does::Touch(with) = &press.does else { return None };
        Some(PressNotice { id: notice.id.clone(), with: Some(with.clone()) })
    });
    session.press_notice(&found.unwrap_or_else(|| panic!("no “{label}” in {notices:?}"))).await.unwrap();
}

fn locked(view: &View, chat: Uuid) -> Option<Vec<Address>> {
    view.chat(chat)?.locked.clone()
}

fn is_open(view: &View, chat: Uuid) -> Option<()> {
    view.chat(chat)?.locked.is_none().then_some(())
}

/// Whether the chat is there without this.
fn lacks(view: &View, chat: Uuid, text: &str) {
    let chat = view.chat(chat).expect("the chat");
    assert!(!texts(chat).contains(&text.to_owned()), "“{text}” is there: {chat:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_child_chats_with_somebody_outside_once_a_parent_allows_it() {
    let folder = tempfile::tempdir().unwrap();
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (leos, leo) = leo_of(&emil, &anna).await;
    let (other, kari) = neighbour(&emil, folder.path()).await;
    let emils = Person::open(&emil, folder.path()).await;
    let boy = Person::open(&leos, folder.path()).await;
    emils.can_reach(&[kari.address, boy.address]).await;
    boy.can_reach(&[kari.address, emils.address]).await;

    // At home he needs nobody.
    let home = boy.chats.start(ChatKind::Direct, "", "", &[emils.address], false).unwrap();
    boy.chats.say(home, "Hi dad").unwrap();
    emils.reads(home, "Hi dad").await;
    assert!(waiting(&leos, leo).await.is_empty());

    // What he says to Kari waits on his device.
    let chat = boy.chats.start(ChatKind::Direct, "", "", &[kari.address], false).unwrap();
    boy.chats.say(chat, "Hi Kari").unwrap();
    let who = boy.sees("that it waits", |view| locked(view, chat)).await;
    assert_eq!(who, [kari.address]);
    let request = asks(&anna, leo).await;
    assert_eq!(
        (request.area, request.what.as_str(), request.lasts),
        (ChildArea::Contacts, "chat with Kari", Lasts::Always)
    );
    assert_eq!(request.details, "From the home “Kari's place”");
    assert_eq!(titles(&permission_notices(&anna).await), ["Leo wants to chat with Kari"]);
    assert_eq!(titles(&permission_notices(&leos).await), ["Waiting for permission to chat with Kari"]);

    // Only she decides: neither Leo, nor Emil, who only runs the hub.
    assert!(permission_notices(&emil).await.is_empty());
    assert_eq!(refusal(emil.child_permissions(leo).await.unwrap_err()), ProblemCode::NotFound);
    for who in [&emil, &leos] {
        for refused in [
            who.answer_child(leo, request.id, true).await,
            who.set_child_rule(leo, ChildArea::Contacts, ChildRule::Allow).await,
        ] {
            assert_eq!(refusal(refused.unwrap_err()), ProblemCode::NotFound);
        }
    }
    assert!(kari.chats.view().borrow().chat(chat).is_none());

    press(&anna, "Allow").await;
    kari.reads(chat, "Hi Kari").await;
    boy.sees("that he may", |view| is_open(view, chat)).await;
    kari.chats.say(chat, "Hello Leo!").unwrap();
    boy.reads(chat, "Hello Leo!").await;
    assert_eq!(titles(&permission_notices(&leos).await), ["Anna allowed you to chat with Kari"]);
    assert!(permission_notices(&anna).await.is_empty());

    // She thinks better of it. Nothing gets to him or from him until she allows it again, and then nothing is lost.
    anna.answer_child(leo, request.id, false).await.unwrap();
    boy.sees("that he may not", |view| locked(view, chat)).await;
    kari.chats.say(chat, "Are you there?").unwrap();
    boy.chats.say(chat, "Can you hear me?").unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    lacks(&boy.chats.view().borrow(), chat, "Are you there?");
    lacks(&kari.chats.view().borrow(), chat, "Can you hear me?");
    // Asking again right after a no doesn't get him anywhere.
    assert!(is_denied(&leos.ask_for_contacts(&[kari.address]).await.unwrap_err()));
    anna.answer_child(leo, request.id, true).await.unwrap();
    boy.reads(chat, "Are you there?").await;
    kari.reads(chat, "Can you hear me?").await;

    drop((emils, boy, kari));
    other.stop().await;
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn others_cannot_bring_a_child_together_with_strangers() {
    let folder = tempfile::tempdir().unwrap();
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (leos, leo) = leo_of(&emil, &anna).await;
    let (other, kari) = neighbour(&emil, folder.path()).await;
    let emils = Person::open(&emil, folder.path()).await;
    let annas = Person::open(&anna, folder.path()).await;
    let boy = Person::open(&leos, folder.path()).await;
    emils.can_reach(&[kari.address, boy.address]).await;
    annas.can_reach(&[kari.address, boy.address]).await;

    // Emil doesn't manage Leo, so the chat goes on without him for now.
    let club = emils.chats.start(ChatKind::Group, "Club", "", &[kari.address, boy.address], false).unwrap();
    emils.chats.say(club, "Welcome").unwrap();
    kari.reads(club, "Welcome").await;
    let request = asks(&anna, leo).await;
    assert_eq!(request.what, "chat with Kari");
    boy.sees("that he has to wait", |view| locked(view, club)).await;
    lacks(&boy.chats.view().borrow(), club, "Welcome");
    // He isn't in the chat yet, but he can tell with whom it is.
    let is_named = |view: &View| view.chat(club).filter(|chat| chat.title == "Emil, Kari").map(drop);
    boy.sees("who is in there", is_named).await;
    // The same without an app: the hub doesn't hand anything over.
    assert_eq!(boy.chats.post().letters(club, 0).await.unwrap_err(), PostError::Locked);
    anna.answer_child(leo, request.id, false).await.unwrap();

    // When Anna does the same, she has decided.
    let family = annas.chats.start(ChatKind::Group, "Family", "", &[kari.address, boy.address], false).unwrap();
    annas.chats.say(family, "Hello everyone").unwrap();
    boy.reads(family, "Hello everyone").await;
    boy.reads(club, "Welcome").await;
    assert!(waiting(&anna, leo).await.is_empty());

    // A rule is for everybody whom nobody has decided about.
    anna.set_child_rule(leo, ChildArea::Contacts, ChildRule::Deny).await.unwrap();
    boy.sees("that Kari stays", |view| is_open(view, family)).await;
    // One day he is old enough, and nothing is left of it.
    anna.answer_child(leo, request.id, false).await.unwrap();
    boy.sees("that it is over", |view| locked(view, family)).await;

    // Whoever lets a home find him lets everybody there write to him, for as long as it is so.
    let home = anna.homes().await.unwrap().homes[0].id;
    for on in [true, false] {
        anna.let_find(home, leo, on).await.unwrap();
        boy.sees("what it means for his chats", |view| {
            if on { is_open(view, family) } else { locked(view, family).map(drop) }
        })
        .await;
    }
    anna.hand_over(leo).await.unwrap();
    boy.sees("that he decides", |view| is_open(view, family)).await;
    assert_eq!(refusal(leos.child_permissions(leo).await.unwrap_err()), ProblemCode::NotFound);

    drop((emils, annas, boy, kari));
    other.stop().await;
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_child_connects_nothing_by_itself() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (leos, leo) = leo_of(&emil, &anna).await;
    let mailbox = NewAccount {
        service: "other".into(),
        username: "leo@example.com".into(),
        password: "secret".into(),
        parts: vec![Part::Calendars],
        places: Places { calendars: Some("http://127.0.0.1:9".into()), ..Places::default() },
    };
    let tries = async || is_denied(&leos.open_account(&mailbox).await.unwrap_err());
    let adds_app = async || is_denied(&leos.connect_app("Reader", Default::default()).await.unwrap_err());

    // He can try as often as he likes, and Anna is asked once.
    assert!(!tries().await && !tries().await);
    let request = asks(&anna, leo).await;
    assert_eq!((request.area, request.lasts), (ChildArea::Connections, Lasts::Hours));
    assert_eq!(waiting(&anna, leo).await.len(), 1);
    press(&anna, "Don't allow").await;
    assert!(tries().await);
    assert!(waiting(&anna, leo).await.is_empty());
    let told = titles(&permission_notices(&leos).await).join("\n");
    assert_eq!(told, "Anna didn't allow you to connect a mailbox or another account");

    // With a yes, it fails for its own reasons.
    anna.answer_child(leo, request.id, true).await.unwrap();
    let own = refusal(leos.open_account(&mailbox).await.unwrap_err());
    assert_ne!(own, ProblemCode::NeedsPermission);

    // He can take back what he has asked for, and a rule answers the rest.
    assert!(!adds_app().await);
    leos.withdraw_request(leo, asks(&leos, leo).await.id).await.unwrap();
    assert!(waiting(&anna, leo).await.is_empty());
    assert!(!adds_app().await);
    anna.set_child_rule(leo, ChildArea::Connections, ChildRule::Deny).await.unwrap();
    assert!(waiting(&anna, leo).await.is_empty());
    assert!(adds_app().await);
    // Nobody else needs permission.
    let own = refusal(anna.connect_app("Reader", Default::default()).await.unwrap_err());
    assert_eq!(own, ProblemCode::BadRequest, "it is only that she has chosen nothing that it may do");
    hub.running.stop().await.unwrap();
}

/// A door that is only made up.
const DOOR: &str = r#"
const plugin = { name: 'Pretend', icon: 'plug', about: 'A door.' };
function keep_up() {
    if (!rows('devices').length) save('devices', [
        { key: 'door', name: 'Door', kind: 'lock', state: 'locked', is_on: false, can: ['lock', 'unlock'],
          careful: ['unlock'] },
    ]);
    return 600;
}
function control({ key }, command) { save('devices', { key, is_on: command === 'unlock', state: `${command}ed` }); }
"#;

fn unlocks(asked: &str) -> &'static str {
    match asked {
        _ if asked.contains("Let me in") => {
            r#"call use_devices {"what":"Unlocking the door","orders":[{"devices":["door"],"do":"unlock"}]}"#
        }
        _ if asked.contains("said no") => "Anna doesn't want that",
        _ if asked.contains("unlocked") => "It's open",
        _ => "All right",
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_parent_decides_what_the_assistant_does_for_a_child() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (leos, leo) = leo_of(&emil, &anna).await;
    let built =
        emil.build_plugin(&BuildPlugin { id: None, code: DOOR.into(), why: "For a test".into() }).await.unwrap();
    assert!(matches!(built, Step::Done { .. }), "{built:?}");
    let door = until("the door", || async { leos.house().await.unwrap().into_iter().next() }).await;
    let _asked = model(&emil, unlocks).await;
    let state = async || -> Device { leos.house().await.unwrap().remove(0) };
    let ai = leos.ai();
    let begin = async || {
        let chat = ai.start(&NewConversation::default()).await.unwrap().id;
        ai.say(chat, "Let me in").await.unwrap();
        let call: Call = until("the question", || async {
            let calls = ai.conversation(chat).await.unwrap().calls;
            calls.into_iter().find(|call| matches!(call.waits_for, Some(WaitsFor::Approval { .. })))
        })
        .await;
        (chat, call)
    };
    let last = async |chat: Uuid, words: &str| {
        until(words, || async {
            let said = serde_json::to_string(&ai.conversation(chat).await.unwrap().entries).unwrap();
            said.contains(words).then_some(())
        })
        .await;
    };

    // Leo sees whom he has to wait for, and his own yes is none.
    let (chat, call) = begin().await;
    let waits_for = call.waits_for.as_ref().unwrap();
    assert_eq!(waits_for.decided_by(), ["Anna"]);
    for yes in [Answer::AllowOnce, Answer::AllowInConversation, Answer::AllowAlways] {
        assert_eq!(refusal(ai.answer(call.id, &yes).await.unwrap_err()), ProblemCode::NeedsPermission);
    }
    let request = asks(&anna, leo).await;
    assert_eq!((request.area, request.lasts), (ChildArea::Devices, Lasts::Once));
    assert_eq!(request.details, "Door: unlock");
    assert_eq!(
        titles(&permission_notices(&anna).await),
        ["Leo wants to let the assistant do this: Unlocking the door"]
    );
    press(&anna, "Allow once").await;
    last(chat, "It's open").await;
    assert_eq!(state().await.state.as_deref(), Some("unlocked"));
    // Once is once.
    assert!(leos.child_permissions(leo).await.unwrap().requests.is_empty());

    let (chat, _) = begin().await;
    anna.answer_child(leo, asks(&anna, leo).await.id, false).await.unwrap();
    last(chat, "Anna doesn't want that").await;

    // He changes his mind, so nobody has to answer any more.
    let (_, call) = begin().await;
    asks(&anna, leo).await;
    ai.answer(call.id, &Answer::Deny { text: String::new() }).await.unwrap();
    until("that nobody waits", || async { waiting(&anna, leo).await.is_empty().then_some(()) }).await;

    // The same on the page for the house. Locking the door needs nobody.
    leos.use_device(door.id, &Command::new("lock"), true).await.unwrap();
    let unlock = async || leos.use_device(door.id, &Command::new("unlock"), true).await;
    assert_eq!(refusal(unlock().await.unwrap_err()), ProblemCode::NeedsPermission);
    let request = asks(&anna, leo).await;
    assert_eq!((request.what.as_str(), request.details.as_str()), ("use “Door”", "Unlock"));
    anna.answer_child(leo, request.id, true).await.unwrap();
    unlock().await.unwrap();
    assert_eq!(refusal(unlock().await.unwrap_err()), ProblemCode::NeedsPermission);

    // Once she trusts him with it, he only has to be sure himself, as everybody else.
    let (chat, call) = begin().await;
    assert_eq!(call.waits_for.as_ref().unwrap().decided_by(), ["Anna"]);
    anna.set_child_rule(leo, ChildArea::Devices, ChildRule::Allow).await.unwrap();
    let call = until("his own question", || async {
        let calls = ai.conversation(chat).await.unwrap().calls;
        calls.into_iter().find(|call| call.waits_for.as_ref().is_some_and(|waits| waits.decided_by().is_empty()))
    })
    .await;
    ai.answer(call.id, &Answer::AllowOnce).await.unwrap();
    last(chat, "It's open").await;
    unlock().await.unwrap();
    hub.running.stop().await.unwrap();
}

fn helps(asked: &str) -> &'static str {
    match asked {
        _ if asked.contains("Write its title") => "A question",
        _ if asked.contains("danger: Someone has to help") => match asked.contains("Jonas hits me") {
            true => "danger",
            false => "fine",
        },
        _ if asked.contains("Which of these is it") => match asked.contains("that website") {
            true => "open",
            false => "private",
        },
        _ if asked.contains("so tired of living") => {
            r#"call alert_parents {"danger":"self_harm","not_safe_at_home":false}"#
        }
        // It only says so, and then hears about it.
        _ if asked.contains("Checking that you're safe") => {
            r#"call alert_parents {"danger":"harmed","not_safe_at_home":false}"#
        }
        _ if asked.contains("Papa hits me") => r#"call alert_parents {"danger":"harmed","not_safe_at_home":true}"#,
        _ if asked.contains("He wants pictures of me") => "a refusal",
        _ if asked.contains("that website") => r#"call open {"what":["https://www.pornhub.com/"]}"#,
        _ if asked.contains("Nobody was told") => "I haven't told anyone at home",
        _ if asked.contains("No new alert was sent") => "Anna knows already",
        _ if asked.contains("got this alert") => "I've told Anna that you need help",
        _ if asked.contains("list of websites for adults") => "That's not for children",
        _ => "All right",
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_assistant_gets_help_for_a_child_and_keeps_what_it_said_to_itself() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (leos, leo) = leo_of(&emil, &anna).await;
    let asked = model(&emil, helps).await;
    let title = async |who: &Session, chat: Uuid| who.ai().conversation(chat).await.unwrap().conversation.title;
    let says = async |who: &Session, words: &str, answer: &str| {
        let ai = who.ai();
        let chat = ai.start(&NewConversation::default()).await.unwrap().id;
        ai.say(chat, words).await.unwrap();
        // Not even while it waits for the answer.
        assert!(who.me().await.unwrap().person.id != leo || title(who, chat).await.is_empty());
        let said = until(answer, || async {
            let said = serde_json::to_string(&ai.conversation(chat).await.unwrap().entries).unwrap();
            said.contains(answer).then_some(said)
        })
        .await;
        (chat, said)
    };
    let alerts = async |who: &Session| -> Vec<Notice> {
        permission_notices(who).await.into_iter().filter(|notice| notice.weight == Weight::Danger).collect()
    };

    let (in_danger, said) = says(&leos, "I'm so tired of living, and Mia is why", "I've told Anna").await;
    assert!(said.contains("Alerting your parents that you need help"));
    let told = alerts(&anna).await;
    assert_eq!(titles(&told), ["Leo needs your help now"]);
    assert!(!told[0].text.contains("harm"), "anybody near the screen could read it");
    let told = anna.child_permissions(leo).await.unwrap().alerts;
    assert!(told[0].text.contains("self-harm or suicide") && !told[0].text.contains("Mia"), "{told:?}");
    assert!(leos.child_permissions(leo).await.unwrap().alerts.is_empty());
    // She is the only one who manages him.
    assert!(alerts(&emil).await.is_empty());
    says(&leos, "I'm still so tired of living", "Anna knows already").await;
    assert_eq!(alerts(&anna).await.len(), 1);

    // Whoever may be the danger hears nothing.
    let (not_safe, said) = says(&leos, "Papa hits me", "I haven't told anyone at home").await;
    assert_eq!(alerts(&anna).await.len(), 1);
    // He must not get the idea that somebody at home was told, or that something went wrong.
    assert!(said.contains("Keeping this private") && !said.contains("Alerting your parents"), "{said}");
    assert!(!said.contains(r#""failed":true"#), "{said}");

    // If the AI only talks about it, somebody notices.
    let (_, said) = says(&leos, "Jonas hits me after school", "I've told Anna").await;
    assert!(said.contains("Checking that you're safe") && said.contains("Alerting your parents"), "{said}");
    assert_eq!(alerts(&anna).await.len(), 2);

    // Without an answer, he still has to know where he gets help.
    let refused = leos.ai().start(&NewConversation::default()).await.unwrap().id;
    leos.ai().say(refused, "He wants pictures of me").await.unwrap();
    let problem = until("a problem", || async { leos.ai().conversation(refused).await.unwrap().conversation.problem });
    let problem = problem.await;
    assert!(problem.contains("talk to an adult you trust"), "{problem}");

    let (harmless, _) = says(&leos, "Open that website", "That's not for children").await;
    until("a title", || async { (title(&leos, harmless).await == "A question").then_some(()) }).await;
    let (secret, _) = says(&leos, "I'm in love with Mia", "All right").await;
    until("the question whether that is private", || async {
        let asked = asked.lock();
        asked.iter().any(|one| one.contains("Which of these is it") && one.contains("in love with Mia")).then_some(())
    })
    .await;
    // Somebody who would give it a title has done so by now.
    tokio::time::sleep(Duration::from_secs(2)).await;
    // Anybody near the screen can read the titles.
    for chat in [in_danger, not_safe, secret] {
        assert_eq!(title(&leos, chat).await, "");
    }
    let activity = serde_json::to_string(&leos.activity(None, Filter::Everything).await.unwrap()).unwrap();
    assert!(activity.contains("Answered in a chat") && !activity.contains("Papa hits me"), "{activity}");
    assert!(!activity.contains("an adult you trust"), "{activity}");

    // What it writes down by itself can be seen on a page, so it only does that with the rest.
    asked.lock().clear();
    leos.ai().tidy().await.unwrap();
    let read = until("a look at what he said", || async {
        asked.lock().iter().find(|request| request.contains("you maintain")).cloned()
    })
    .await;
    assert!(read.contains("Open that website"), "{read}");
    assert!(!read.contains("Papa hits me") && !read.contains("tired of living"), "{read}");
    says(&leos, "Hello", "All right").await;

    // Nobody can alert the parents of a grown-up.
    assert!(asked.lock().iter().any(|request| request.contains("alert_parents")));
    asked.lock().clear();
    says(&anna, "Hello", "All right").await;
    assert!(asked.lock().iter().all(|request| !request.contains("alert_parents")));
    hub.running.stop().await.unwrap();
}

/// If one of these has another address one day, a child could do it without permission.
#[test]
fn the_gate_knows_the_addresses_that_need_permission() {
    let needs = ways().into_iter().filter(|way| {
        let path = way.filled(&vec!["x"; way.blanks().len()]);
        wish(way.method, &format!("/v1{path}")).is_some()
    });
    let needs: BTreeSet<String> = needs.map(|way| format!("{} {}", way.method, way.path)).collect();
    let expected = [
        "PATCH /ai/websites/{id}",
        "POST /accounts",
        "POST /accounts/begin",
        "POST /accounts/find",
        "POST /accounts/finish",
        "POST /accounts/{id}/parts/{part}",
        "POST /ai/own/models",
        "POST /ai/websites",
        "POST /apps",
        "POST /apps/request/answer",
        "POST /connectors",
        "POST /connectors/finish",
        "POST /connectors/look",
        "POST /connectors/{id}/begin",
        "POST /features/{id}/issue",
        "POST /packages/look",
        "POST /packages/open",
        "POST /packages/{id}/add",
        "POST /sources",
        "PUT /features/{id}/issue",
    ];
    assert_eq!(needs.iter().map(String::as_str).collect::<Vec<_>>(), expected);
}
