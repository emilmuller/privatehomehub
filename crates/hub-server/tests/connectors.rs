//! Servers outside of the home that somebody's assistant can use, from pasting an address to what it does with them.

mod common;

use std::{collections::BTreeMap, time::Duration};

use common::{TestHub, family, model::model, refusal};
use hub_client::{
    Ai, ConnectorPage, Session,
    protocol::{
        Audience, ProblemCode,
        ai::{Answer, Call, ConversationDetails, ConversationState, EntryBody, NewConversation, WaitsFor},
        connectors::{ChangeConnector, Connector, ConnectorPlace, ConnectorState, FieldKind, NewConnector, Right},
    },
};
use hub_pretend_mcp::Pretend;
use serde_json::json;
use uuid::Uuid;

async fn until(session: &Session, id: Uuid, what: &str, is_true: impl Fn(&Connector) -> bool) -> Connector {
    for _ in 0..400 {
        let all = session.connectors().await.unwrap();
        if let Some(one) = all.into_iter().find(|one| one.id == id && is_true(one)) {
            return one;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never happened: {what}\n{:#?}", session.connectors().await.unwrap());
}

/// Pastes an address and adds what is there.
async fn add(session: &Session, address: &str) -> Connector {
    let [offer] = session.look_for_connectors(address).await.unwrap().try_into().unwrap();
    assert_eq!(offer.refused, None);
    let (name, answers) = ("Notebook".into(), BTreeMap::new());
    let new = NewConnector { source: offer.source, name, answers, audience: Audience::Private };
    let id = session.add_connector(&new).await.unwrap().id;
    until(session, id, "connected", |one| one.state != ConnectorState::Connecting).await
}

/// Signs in the way the app does, with somebody who allows everything on the page of the service.
async fn sign_in(session: &Session, pretend: &Pretend, id: Uuid) {
    let ConnectorPage::Open(page) = session.sign_in_to_connector(id, None).await.unwrap() else {
        panic!("the service knows the hub by its page or lets it register itself")
    };
    let answer = pretend.allow(page.address()).unwrap();
    let address = url::Url::parse(page.address()).unwrap();
    let (_, back) = address.query_pairs().find(|(name, _)| name == "redirect_uri").unwrap();
    let back = back.into_owned();
    let browser = tokio::spawn(async move { reqwest::get(format!("{back}?{answer}")).await.unwrap().status() });
    let answer = page.answer().await.unwrap();
    assert!(browser.await.unwrap().is_success());
    session.finish_connector_sign_in(&answer).await.unwrap();
}

async fn details(ai: &Ai, chat: Uuid, state: ConversationState) -> ConversationDetails {
    for _ in 0..600 {
        let details = ai.conversation(chat).await.unwrap();
        if details.conversation.state == state && details.queued.is_empty() && !details.entries.is_empty() {
            return details;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("it never was {state:?}: {:#?}", ai.conversation(chat).await.unwrap());
}

/// Says something, waits until all of it is done and returns what came out of the last step.
async fn say(ai: &Ai, chat: Uuid, text: &str) -> String {
    ai.say(chat, text).await.unwrap();
    last_result(&details(ai, chat, ConversationState::Idle).await)
}

/// Says something that somebody has to answer.
async fn say_and_wait(ai: &Ai, chat: Uuid, text: &str) -> Call {
    ai.say(chat, text).await.unwrap();
    details(ai, chat, ConversationState::Waiting).await.calls.remove(0)
}

async fn answer(ai: &Ai, chat: Uuid, call: &Call, answer: Answer) -> String {
    ai.answer(call.id, &answer).await.unwrap();
    last_result(&details(ai, chat, ConversationState::Idle).await)
}

fn last_result(details: &ConversationDetails) -> String {
    let results = details.entries.iter().filter_map(|entry| match &entry.body {
        EntryBody::Result { output, .. } => Some(output.clone()),
        _ => None,
    });
    results.last().unwrap_or_default()
}

fn question(call: &Call) -> (&str, &str) {
    let Some(WaitsFor::Approval { question, details, .. }) = &call.waits_for else { panic!("{call:#?}") };
    (question, details)
}

fn script(last: &str) -> &'static str {
    match () {
        () if last.contains("Did they say that these people should get to see all of it?") => "no",
        () if last.contains("rather tell it themselves or keep it to themselves?") => "yes",
        () if last.contains("Open the notebook") => r#"call open_tools {"groups":["Notebook"]}"#,
        () if last.contains("What do I have to do?") => "call Notebook__read_notes {}",
        () if last.contains("Note that the door is broken") => {
            r#"call Notebook__add_note {"text":"The door is broken"}"#
        }
        () if last.contains("Look up my code") => r#"call query {"database":"private","sql":"select 4711 as code"}"#,
        () if last.contains("Note something else") => r#"call Notebook__add_note {"text":"The code is 4711"}"#,
        () if last.contains("Delete all notes") => "call Notebook__delete_notes {}",
        () => "Fine.",
    }
}

#[tokio::test]
async fn the_assistant_uses_what_somebody_has_connected() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let seen = model(&emil, script).await;
    let pretend = Pretend::start(0).await.unwrap();

    let connector = add(&emil, &format!("{}/mcp", pretend.address)).await;
    assert_eq!(connector.state, ConnectorState::Ready);
    assert!(matches!(connector.place, ConnectorPlace::AtHome { .. }), "{:?}", connector.place);
    assert!(anna.connectors().await.unwrap().is_empty());
    // Only somebody who manages the home can open the way to other devices there.
    let offers = anna.look_for_connectors(&format!("{}/mcp", pretend.address)).await.unwrap();
    assert!(offers[0].refused.is_some(), "{offers:?}");

    let ai = emil.ai();
    let chat = ai.start(&NewConversation::default()).await.unwrap().id;
    let opened = say(&ai, chat, "Open the notebook").await;
    assert!(opened.contains("Notebook__read_notes"), "{opened}");
    assert_eq!(say(&ai, chat, "What do I have to do?").await, "Water the plants");
    {
        let seen = seen.lock();
        // The model knows from the start that there is one, and gets its tools and what it says once it is needed.
        assert!(seen[0].contains("a connector of the person, Notebook"), "{}", seen[0]);
        assert!(!seen[0].contains("Notebook__read_notes"));
        // The hub also asks it other things in between, such as for the title of the chat.
        assert!(seen.iter().any(|request| request.contains("Look at the notes before you add one.")), "{seen:#?}");
    }

    // It asks before it changes something, until somebody says that it needn't.
    let call = say_and_wait(&ai, chat, "Note that the door is broken").await;
    assert_eq!(question(&call), ("Add note in Notebook?", "Text: The door is broken"));
    assert_eq!(call.title, "Notebook: Add note");
    assert_eq!(pretend.notes().len(), 1);
    let done = answer(&ai, chat, &call, Answer::AllowAlways).await;
    assert_eq!(done, "There are 2 notes now");
    let connector = until(&emil, connector.id, "allowed", |one| {
        one.tools.iter().any(|tool| tool.name == "add_note" && tool.right == Right::Allow)
    })
    .await;
    assert_eq!(say(&ai, chat, "Note that the door is broken").await, "There are 3 notes now");

    // Something private from elsewhere doesn't go there unless somebody asked for it.
    assert!(say(&ai, chat, "Look up my code").await.contains("4711"));
    let call = say_and_wait(&ai, chat, "Note something else").await;
    let (asks, details) = question(&call);
    assert_eq!(asks, "Send this to Notebook?");
    assert!(details.contains("Text: The code is 4711"), "{details}");
    let refused = answer(&ai, chat, &call, Answer::Deny { text: String::new() }).await;
    assert!(refused.contains("not"), "{refused}");
    assert_eq!(pretend.notes().len(), 3);
    // What somebody has said themselves may go there.
    assert_eq!(say(&ai, chat, "Note that the door is broken").await, "There are 4 notes now");

    // Nobody else's assistant finds anything of it.
    let others = anna.ai();
    let chat = others.start(&NewConversation::default()).await.unwrap().id;
    let nothing = say(&others, chat, "Open the notebook").await;
    assert!(nothing.contains("There is no group"), "{nothing}");
    let nothing = say(&others, chat, "What do I have to do?").await;
    assert!(!nothing.contains("plants"), "{nothing}");

    let off = ChangeConnector { is_off: Some(true), ..Default::default() };
    emil.change_connector(connector.id, &off).await.unwrap();
    let chat = ai.start(&NewConversation::default()).await.unwrap().id;
    let nothing = say(&ai, chat, "Open the notebook").await;
    assert!(nothing.contains("There is no group"), "{nothing}");
}

#[tokio::test]
async fn somebody_answers_what_a_server_wants_to_know() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    model(&emil, script).await;
    let pretend = Pretend::start(0).await.unwrap();
    // The oldest version has no questions.
    for path in ["mcp", "older/mcp"] {
        let connector = add(&emil, &format!("{}/{path}", pretend.address)).await;
        let ai = emil.ai();
        let chat = ai.start(&NewConversation::default()).await.unwrap().id;
        say(&ai, chat, "Open the notebook").await;
        let call = say_and_wait(&ai, chat, "Delete all notes").await;
        assert_eq!(question(&call).0, "Delete notes in Notebook?");
        ai.answer(call.id, &Answer::AllowOnce).await.unwrap();

        let form = loop {
            let details = details(&ai, chat, ConversationState::Waiting).await;
            if let Some(WaitsFor::Form { form }) = &details.calls[0].waits_for {
                break form.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!((&*form.connector, &*form.questions[0].message), ("Notebook", "Really delete all notes?"));
        assert_eq!(form.questions[0].fields[0].kind, FieldKind::YesNo);
        // Something that is needed is missing.
        let key = form.questions[0].key.clone();
        let filled = |value: serde_json::Value| Answer::Filled {
            answers: [(key.clone(), serde_json::from_value(value).unwrap())].into(),
        };
        let refused = ai.answer(call.id, &filled(json!({ "why": "old" }))).await.unwrap_err();
        assert_eq!(refusal(refused), ProblemCode::BadRequest);
        let done = answer(&ai, chat, &call, filled(json!({ "sure": true, "why": "old" }))).await;
        assert_eq!(done, "Deleted, because: old", "{path}");
        assert!(pretend.notes().is_empty());
        emil.remove_connector(connector.id).await.unwrap();
    }
}

#[tokio::test]
async fn the_assistant_asks_for_the_first_sign_in_when_it_needs_a_service() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    model(&emil, script).await;
    let pretend = Pretend::start(0).await.unwrap();
    let connector = add(&emil, &format!("{}/private/mcp", pretend.address)).await;

    let ai = emil.ai();
    let chat = ai.start(&NewConversation::default()).await.unwrap().id;
    let call = say_and_wait(&ai, chat, "Open the notebook").await;
    let Some(WaitsFor::Connect { connector: waits, .. }) = &call.waits_for else { panic!("{call:#?}") };
    assert_eq!(*waits, connector.id);
    sign_in(&emil, &pretend, connector.id).await;
    let opened = last_result(&details(&ai, chat, ConversationState::Idle).await);
    assert!(opened.contains("Notebook__read_notes"), "{opened}");
}

#[tokio::test]
async fn conversations_go_on_by_themselves_after_signing_in_again() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    model(&emil, script).await;
    let pretend = Pretend::start(0).await.unwrap();
    let connector = add(&emil, &format!("{}/private/mcp", pretend.address)).await;
    assert_eq!(connector.state, ConnectorState::SignIn { reason: None });
    sign_in(&emil, &pretend, connector.id).await;
    until(&emil, connector.id, "signed in", |one| one.state == ConnectorState::Ready).await;

    let ai = emil.ai();
    let chat = ai.start(&NewConversation::default()).await.unwrap().id;
    say(&ai, chat, "Open the notebook").await;
    // A new access comes in the background.
    pretend.end_access();
    assert_eq!(say(&ai, chat, "What do I have to do?").await, "Water the plants");

    pretend.forget_everybody();
    let call = say_and_wait(&ai, chat, "What do I have to do?").await;
    let Some(WaitsFor::Connect { connector: waits, name, .. }) = &call.waits_for else { panic!("{call:#?}") };
    assert_eq!((*waits, &**name), (connector.id, "Notebook"));
    sign_in(&emil, &pretend, connector.id).await;
    let done = details(&ai, chat, ConversationState::Idle).await;
    assert_eq!(last_result(&done), "Water the plants");
}
