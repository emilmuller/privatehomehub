//! Who can see something: what the hub says about it, what the assistant tells that it has saved, and when it asks. The
//! model is a small web server.

mod common;

use std::{convert::Infallible, time::Duration};

use axum::{
    Json, Router,
    response::sse::{Event, Sse},
    routing::post,
};
use common::{TestHub, family, family_with_leo, friends::upload, owner, people::photo, refusal};
use hub_client::{
    Ai, Session,
    protocol::{
        Audience, Chosen, NewAlbum, NewFolder, NewPlace, NewPost, ProblemCode, SavePlace,
        about::Fact,
        access::{AboutToShare, AfterDoubt, Better, KeptIn, Reach, Saved, Unasked},
        accounts::NewAccount,
        ai::{
            AiModel, AiProtocol, AiProvider, AiSees, AiSettings, Answer, ConversationDetails, ConversationState,
            EntryBody, LetAiSee, NewConversation, NewTask, Viewers, WaitsFor,
        },
        calendar::*,
        changes::How,
        contacts::Contact,
        mail::FindThreads,
        search::Named,
        wiki::{NewWikiMemo, SaveWikiPage},
    },
};
use hub_pretend_mail::{PretendMail, Skills};
use jiff::{Timestamp, civil::date};
use serde_json::{Value, json};
use uuid::Uuid;

enum Say {
    Text(&'static str),
    Call(&'static str, Value),
}

type Script = fn(system: &str, last: &str) -> Say;

/// Makes the hub use a model that answers like this. A second look at whether somebody wants to share something always
/// says yes.
async fn model(owner: &Session, script: Script) {
    let answer = async move |Json(request): Json<Value>| {
        let messages = request["messages"].as_array().unwrap();
        let text = |message: &Value| match &message["content"] {
            Value::String(text) => text.clone(),
            parts => parts.to_string(),
        };
        let system = text(&messages[0]);
        // What the hub tells the model on the side can come after the message that needs an answer.
        let last = messages.iter().map(text).rfind(|text| !text.starts_with("[For you to know")).unwrap();
        let say = match () {
            () if system.contains("Decide whether they have asked for that") => Say::Text("yes"),
            () => script(&system, &last),
        };
        let delta = match say {
            Say::Text(text) => json!({ "content": text }),
            Say::Call(name, input) => {
                let function = json!({ "name": name, "arguments": input.to_string() });
                json!({ "tool_calls": [{ "index": 0, "id": format!("call_{}", Uuid::now_v7().simple()), "function": function }] })
            }
        };
        let chunks = [
            json!({ "choices": [{ "delta": delta }] }),
            json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }),
        ];
        let events = chunks.map(|chunk| Ok::<_, Infallible>(Event::default().data(chunk.to_string())));
        Sse::new(futures::stream::iter(events))
    };
    let app = Router::new().route("/v1/chat/completions", post(answer));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    // The hub takes this for an address somewhere else, although it leads to this computer as well.
    let address = format!("http://0.0.0.0:{}/v1", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let settings = AiSettings {
        providers: vec![AiProvider {
            name: "Outside".into(),
            protocol: AiProtocol::OpenAiChat,
            address: Some(address),
            key: Some("secret key".into()),
            has_key: true,
            account: None,
        }],
        models: vec![AiModel {
            name: "Fake".into(),
            provider: "Outside".into(),
            model: "fake".into(),
            context_window: 100_000,
            max_output: 2000,
            effort: Default::default(),
            web_search: false,
            price: None,
        }],
        ..AiSettings::default()
    };
    owner.ai().change_settings(&settings).await.unwrap();
}

async fn until(ai: &Ai, id: Uuid, state: ConversationState) -> ConversationDetails {
    for _ in 0..600 {
        let details = ai.conversation(id).await.unwrap();
        if details.conversation.state == state && details.queued.is_empty() && !details.entries.is_empty() {
            return details;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("it never was {state:?}: {:#?}", ai.conversation(id).await.unwrap());
}

/// Says something to the assistant and waits until it has done all of it.
async fn say(ai: &Ai, chat: Uuid, text: &str) -> Vec<Saved> {
    let before = saved(&ai.conversation(chat).await.unwrap()).len();
    ai.say(chat, text).await.unwrap();
    saved(&until(ai, chat, ConversationState::Idle).await).split_off(before)
}

fn saved(details: &ConversationDetails) -> Vec<Saved> {
    let all = details.entries.iter().filter_map(|entry| match &entry.body {
        EntryBody::Result { saved, .. } => Some(saved.clone()),
        _ => None,
    });
    all.flatten().collect()
}

fn note(database: &str, name: &str) -> Say {
    let insert = format!("insert into entities (kind, name) values ('note', '{name}')");
    Say::Call("change_data", json!({ "database": database, "summary": "Keep it", "statements": [insert] }))
}

#[tokio::test]
async fn people_see_what_the_assistant_saved_and_who_can_see_it() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    model(&emil, |_, last| match last {
        _ if last.contains("keep the gift") => note("private", "A gift for Leo"),
        _ if last.contains("write down the wifi") => note("home", "The wifi password"),
        _ if last.contains("only for us two") => note("Emil", "Leo sleeps badly"),
        _ if last.contains("look around") => {
            Say::Call("query", json!({ "database": "private", "sql": "select name from entities", "purpose": "Look" }))
        }
        _ => Say::Text("Done."),
    })
    .await;
    let ai = anna.ai();
    let chat = ai.start(&NewConversation::default()).await.unwrap().id;

    let gift = say(&ai, chat, "Please keep the gift in mind").await.remove(0);
    assert_eq!((gift.name.as_str(), gift.how, gift.audience), ("A gift for Leo", How::Added, Audience::Private));
    let wifi = say(&ai, chat, "Please write down the wifi for everyone").await;
    assert_eq!(
        wifi.iter().map(|one| (one.name.as_str(), one.audience)).collect::<Vec<_>>(),
        [("The wifi password", Audience::Home)]
    );
    let both = say(&ai, chat, "This is only for us two, Emil and me").await.remove(0);
    let Audience::Circle(parents) = both.audience else { panic!("{both:?}") };
    // Looking at something saves nothing.
    assert_eq!(say(&ai, chat, "Please look around").await, []);

    // The hub says the same about each of them, and to nobody else.
    let access = anna.access(&gift.named()).await.unwrap();
    assert_eq!((access.name.as_str(), access.audience, access.homes.len()), ("A gift for Leo", Audience::Private, 0));
    assert_eq!(access.kept.place, KeptIn::Database);
    let assistant = access.assistant.unwrap();
    assert_eq!((assistant.can_read, assistant.sent_to), (true, vec!["Outside".to_owned()]));
    let added = access.added.unwrap();
    assert_eq!((added.by.unwrap().name.as_str(), added.by_assistant), ("Anna", true));
    assert_eq!(refusal(emil.access(&gift.named()).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(emil.access(&both.named()).await.unwrap().audience, Audience::Circle(parents));
    assert_eq!(refusal(leo.access(&both.named()).await.unwrap_err()), ProblemCode::NotFound);

    let all = [gift.named(), wifi[0].named(), both.named()];
    let seen =
        async |who: &Session| who.standing(&all).await.unwrap().into_iter().map(|one| one.name).collect::<Vec<_>>();
    assert_eq!(seen(&anna).await.len(), 3);
    assert_eq!(seen(&leo).await, ["The wifi password"]);

    // The chat itself is one of the things that people want to know it of.
    let of_the_chat = Named::conversation(chat);
    assert_eq!(anna.access(&of_the_chat).await.unwrap().audience, Audience::Private);
    assert_eq!(refusal(emil.access(&of_the_chat).await.unwrap_err()), ProblemCode::NotFound);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn everything_says_who_can_see_it() {
    const MAILBOX: &str = "emil@post.example";
    let mail = PretendMail::start(Skills::ALL).await.unwrap();
    mail.add_mailbox(MAILBOX, "abcd efgh");
    let service = mail.address().to_owned();
    let hub = TestHub::start_with(|config| config.mail_service = Some(service)).await;
    let (emil, anna) = family(&hub).await;
    let (home, private) = (Audience::Home, Audience::Private);
    let mut all: Vec<(&str, Named, Audience)> = Vec::new();

    let details = CalendarDetails {
        name: "Football".into(),
        description: String::new(),
        color: "#3F7AE0".into(),
        icon: None,
        people: vec![],
        content: CalendarContent::Events,
    };
    let calendar = emil.add_calendar(&NewCalendar { audience: private, details }).await.unwrap().id;
    let day = date(2026, 5, 4);
    let event = EventDetails {
        calendar,
        title: "Training".into(),
        when: When::Days { first: day, last: day },
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: vec![],
        guests: None,
        about: vec![],
        meeting: None,
    };
    let event = emil.add_event(&event).await.unwrap().id;
    all.extend([("calendar", Named::thing(calendar), private), ("event", Named::thing(event), private)]);

    let leo = emil.add_person("Leo").await.unwrap().id;
    let contact = Contact { name: "Kari Lund".into(), audience: private, ..Contact::new() };
    emil.save_contact(&contact).await.unwrap();
    let fact = Fact {
        id: Uuid::nil(),
        audience: private,
        about: leo,
        name: "Shoe size".into(),
        value: "33".into(),
        category: String::new(),
    };
    let fact = emil.save_fact(&fact).await.unwrap().id;
    let place = NewPlace {
        name: "School".into(),
        address: String::new(),
        latitude: 59.9,
        longitude: 10.7,
        icon: None,
        country: None,
    };
    let place = emil.save_place(&SavePlace { audience: home, place }).await.unwrap().id;
    all.extend([
        ("person", Named::thing(leo), home),
        ("contact", Named::thing(contact.id), private),
        ("fact", Named::thing(fact), private),
        ("place", Named::thing(place), home),
    ]);

    let folder = NewFolder { space: home, parent: None, name: "House".into(), keep_out_of_photos: false };
    let folder = emil.create_folder(&folder).await.unwrap().id;
    let file = upload(&emil, private, "diary.txt", b"nobody knows").await.id;
    let album = emil.create_album(&NewAlbum { space: home, name: "Summer".into() }).await.unwrap().id;
    let photo = upload(&emil, private, "me.jpg", &photo([200, 90, 40])).await.id;
    all.extend([
        ("folder", Named::file(folder), home),
        ("file", Named::file(file), private),
        ("album", Named::file(album), home),
    ]);

    let post = NewPost { text: "Hello".into(), ..NewPost::default() };
    let post = emil.write_post(&post).await.unwrap().id;
    let memo = emil.add_wiki_memo(&NewWikiMemo { of: private, text: "Tea, never coffee".into() }).await.unwrap().id;
    let page = SaveWikiPage {
        of: home,
        id: None,
        folder: "House".into(),
        name: "Boiler".into(),
        about: "How it works".into(),
        always: false,
        applies_to: None,
        private: false,
        text: "Serviced in May".into(),
        version: 0,
        shown: vec![],
        sources: vec![],
    };
    let page = emil.save_wiki_page(&page).await.unwrap().page.card.id;
    all.extend([
        ("post", Named::post(post), home),
        ("memory", Named::memory(memo), private),
        ("wiki page", Named::wiki_page(page), home),
    ]);

    emil.add_mailbox(&NewAccount::mailbox(MAILBOX, "abcd efgh")).await.unwrap();
    let sent = Timestamp::now().strftime("%a, %d %b %Y %H:%M:%S +0000");
    let letter = format!(
        "From: kari@friends.example\nTo: {MAILBOX}\nSubject: Dinner\nMessage-ID: <1@friends.example>\nDate: {sent}\n\nSix?\n"
    );
    mail.deliver(MAILBOX, &letter);
    let mut threads = Vec::new();
    for _ in 0..200 {
        threads = emil.mail_threads(&FindThreads::default()).await.unwrap().threads;
        if !threads.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let letter = emil.mail_thread(threads[0].id).await.unwrap().mails[0].id;
    all.push(("mail", Named::mail(letter), private));

    model(&emil, |_, _| Say::Text("Done.")).await;
    let ai = emil.ai();
    let chat = ai.start(&NewConversation::default()).await.unwrap().id;
    ai.say(chat, "Hello").await.unwrap();
    let task = NewTask { words: "Water the plants".into(), about: vec![], time_zone: None };
    let task = Named { source: "tasks".into(), id: ai.add_task(&task).await.unwrap().id };
    all.extend([("chat", Named::conversation(chat), private), ("scheduled task", task, private)]);

    let mut screens = emil.screens().await.unwrap().into_iter();
    let screen = screens.find(|screen| screen.audience == home).unwrap();
    all.push(("page of the app", Named::thing(screen.id), home));

    // What the search knows comes a moment later.
    for (what, which, audience) in &all {
        let mut answer = emil.access(which).await;
        for _ in 0..100 {
            if answer.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            answer = emil.access(which).await;
        }
        let access = answer.unwrap_or_else(|error| panic!("nobody knows who can see the {what}: {error:?}"));
        assert_eq!(access.audience, *audience, "{what}");
        assert!(!access.name.is_empty(), "{what}");
        let place = if *what == "file" { KeptIn::Files { place: None } } else { KeptIn::Database };
        assert_eq!(access.kept.place, place, "{what}");
        // Others at home get to know nothing of what is private, not even that it is there.
        let hers = anna.access(which).await.map(|access| access.audience).map_err(refusal);
        let expected = if *audience == home { Ok(home) } else { Err(ProblemCode::NotFound) };
        assert_eq!(hers, expected, "{what}");
    }
    let names: Vec<_> = all.iter().map(|(_, which, _)| which.clone()).collect();
    assert_eq!(emil.standing(&names).await.unwrap().len(), all.len());

    // Only photos are looked at without anybody asking, and only once their owner allows it.
    let unasked = async |id| emil.access(&Named::file(id)).await.unwrap().assistant.unwrap().unasked;
    assert_eq!(unasked(file).await, None);
    assert_eq!(unasked(photo).await, Some(Unasked::Off));
    ai.let_see(LetAiSee { what: AiSees::Photos, space: private, allowed: true }).await.unwrap();
    let Some(Unasked::On(model)) = unasked(photo).await else { panic!("nobody looks at it") };
    assert_eq!((model.provider.as_str(), model.at_home), ("Outside", false));
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn it_asks_who_can_see_something_when_it_cannot_tell() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    model(&emil, |_, last| match last {
        _ if last.contains("personal number") && !last.contains("chose") => Say::Call(
            "ask_who_sees",
            json!({
                "question": "Who can see Leo's personal number?",
                "why": "You didn't say who needs it.",
                "best": "Emil",
                "others": ["private", "home", "Emil"],
            }),
        ),
        _ if last.contains("chose who can see it: You and Emil") || last.contains("chose who can see it: Emil") => {
            note("Emil", "Leo has a number")
        }
        _ if last.contains("chose who can see it") => Say::Text("I don't understand who that is."),
        _ => Say::Text("Done."),
    })
    .await;
    let ai = anna.ai();
    let chat = ai.start(&NewConversation::default()).await.unwrap().id;
    ai.say(chat, "Leo's personal number is 1234").await.unwrap();
    let waiting = until(&ai, chat, ConversationState::Waiting).await;
    let Some(WaitsFor::WhoSees { question, choices, .. }) = &waiting.calls[0].waits_for else { panic!("{waiting:?}") };
    assert_eq!(question, "Who can see Leo's personal number?");
    // Nobody shares anything with Emil alone yet, and nobody has to find out that somebody thought about it.
    let of_emil = emil.me().await.unwrap().person.id;
    let expected = [
        Viewers::Chosen(Chosen::people([of_emil])),
        Viewers::Audience(Audience::Private),
        Viewers::Audience(Audience::Home),
    ];
    assert_eq!(choices, &expected);
    assert!(emil.circles().await.unwrap().is_empty());

    // Only somebody else's group is refused.
    let strangers = Answer::SeenBy { viewers: Viewers::Audience(Audience::Circle(Uuid::now_v7())) };
    let call = waiting.calls[0].id;
    assert_eq!(refusal(ai.answer(call, &strangers).await.unwrap_err()), ProblemCode::BadRequest);
    ai.answer(call, &Answer::SeenBy { viewers: choices[0].clone() }).await.unwrap();
    let details = until(&ai, chat, ConversationState::Idle).await;
    let number = saved(&details).remove(0);
    assert!(matches!(number.audience, Audience::Circle(_)), "{number:?}");
    assert_eq!(emil.access(&number.named()).await.unwrap().name, "Leo has a number");
    assert_eq!(refusal(leo.access(&number.named()).await.unwrap_err()), ProblemCode::NotFound);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn it_has_a_second_look_before_something_is_shared() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let post = |text: &str, audience| AboutToShare {
        kind: "post".into(),
        text: text.into(),
        files: vec![],
        reach: Reach { audience, homes: vec![] },
        for_some: true,
        for_nobody: true,
        instead: vec![],
    };
    // Without an AI, everything goes on.
    assert_eq!(emil.check_sharing(&post("I'm at the store", Audience::Home)).await.unwrap().doubt, None);
    model(&emil, |system, last| match () {
        () if !system.contains("about to share something") => Say::Text("OK"),
        // It knows what they chose the last time.
        () if last.contains("birthday present") && last.contains("the first surprise") => Say::Text("fits"),
        () if last.contains("birthday present") || last.contains("the first surprise") => {
            Say::Text("slip a\nThis sounds like a surprise.")
        }
        () => Say::Text("fits"),
    })
    .await;
    assert_eq!(emil.check_sharing(&post("The sun is out!", Audience::Home)).await.unwrap().doubt, None);
    let doubt = emil.check_sharing(&post("the first surprise", Audience::Home)).await.unwrap().doubt.unwrap();
    assert_eq!(doubt.reason, "This sounds like a surprise.");
    assert_eq!(doubt.better, Better::Reach(Reach { audience: Audience::Private, homes: vec![] }));
    emil.answer_doubt(doubt.id, AfterDoubt::AsItWas).await.unwrap();
    assert_eq!(emil.check_sharing(&post("A birthday present", Audience::Home)).await.unwrap().doubt, None);
    // Nobody has to be asked about what only they can see.
    assert_eq!(emil.check_sharing(&post("birthday present", Audience::Private)).await.unwrap().doubt, None);
    assert_eq!(
        refusal(emil.answer_doubt(Uuid::now_v7(), AfterDoubt::Better).await.unwrap_err()),
        ProblemCode::NotFound
    );
    hub.running.stop().await.unwrap();
}
