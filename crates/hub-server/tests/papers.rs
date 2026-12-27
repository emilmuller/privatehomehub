//! Letters, from handing them in to what comes out. The model that reads them is a small web server that gives the same
//! answer every time.

mod common;

use std::{convert::Infallible, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    response::sse::{Event, Sse},
    routing::post,
};
use common::{TestHub, family, hears, owner, refusal};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, ProblemCode,
        ai::{
            AiModel, AiProtocol, AiProvider, AiSettings, Content, ConversationState, EntryBody, NewConversation,
            NewMessage,
        },
        contacts::Is,
        notices::{Thing, ThingKind},
        papers::{Accept, Page, Paper, PaperState, ProposalState, Suggested},
        search::Named,
        to_dos::Listed,
    },
};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use uuid::Uuid;

type Seen = Arc<Mutex<Vec<Value>>>;

/// Makes the hub use a model that fills in the form like this.
async fn reader(owner: &Session, form: Value) -> Seen {
    let seen = Seen::default();
    let app = Router::new().route("/v1/chat/completions", post(answer)).with_state((form, seen.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let settings = AiSettings {
        providers: vec![AiProvider {
            name: "Test".into(),
            protocol: AiProtocol::OpenAiChat,
            address: Some(address),
            key: None,
            has_key: false,
            account: None,
            passes_on: false,
        }],
        models: vec![AiModel {
            name: "Fake".into(),
            provider: "Test".into(),
            model: "fake".into(),
            context_window: 100_000,
            max_output: 4000,
            effort: Default::default(),
            web_search: false,
            price: None,
        }],
        ..AiSettings::default()
    };
    owner.ai().change_settings(&settings).await.unwrap();
    seen
}

async fn answer(State((form, seen)): State<(Value, Seen)>, Json(request): Json<Value>) -> Sse<Events> {
    let (name, arguments) = match for_the_assistant(&request) {
        None => ("sort_letter", form),
        Some(None) => return say("The trip is on 14 January."),
        Some(Some(call)) => call,
    };
    seen.lock().await.push(request);
    let function = json!({ "name": name, "arguments": arguments.to_string() });
    stream([
        json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "call_1", "function": function }] } }] }),
        json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] }),
    ])
}

type Events = futures::stream::Iter<std::array::IntoIter<Result<Event, Infallible>, 2>>;

fn stream(events: [Value; 2]) -> Sse<Events> {
    Sse::new(futures::stream::iter(events.map(|event| Ok(Event::default().data(event.to_string())))))
}

fn say(text: &str) -> Sse<Events> {
    let events = [
        json!({ "choices": [{ "delta": { "content": text } }] }),
        json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }),
    ];
    stream(events)
}

/// What the assistant does, in contrast to the model that sorts letters: it opens the tools for letters, reads whatever
/// came with a message, and then says something about it.
fn for_the_assistant(request: &Value) -> Option<Option<(&'static str, Value)>> {
    let tools = request["tools"].as_array().map(Vec::as_slice).unwrap_or_default();
    if tools.iter().any(|tool| tool["function"]["name"] == "sort_letter") {
        return None;
    }
    let messages = request["messages"].as_array()?;
    let asked = messages.iter().rposition(|message| message["role"] == "user")?;
    let has_called = |name: &str| {
        let calls = messages[asked..].iter().filter_map(|message| message["tool_calls"].as_array()).flatten();
        calls.into_iter().any(|call| call["function"]["name"] == name)
    };
    if has_called("read_letter") || !tools.iter().any(|tool| tool["function"]["name"] == "open_tools") {
        return Some(None);
    }
    if !tools.iter().any(|tool| tool["function"]["name"] == "read_letter") {
        return Some((!has_called("open_tools")).then(|| ("open_tools", json!({ "groups": ["letters"] }))));
    }
    let words = messages[asked].to_string();
    let file = words.split_once("[Attached: ").and_then(|(_, file)| file.split_once(", id "));
    let input = match file {
        Some((_, id)) => json!({ "files": [id[..36]] }),
        None if words.contains("image_url") => json!({ "pictures": [1] }),
        None => json!({ "text": true }),
    };
    Some(Some(("read_letter", input)))
}

fn trip_and_bill() -> Value {
    json!({
        "title": "Tur til museet",
        "sender": "Bakken skole",
        "summary": "Klassen skal på tur, og den koster 150 kroner.",
        "written": { "year": 2027, "month": 1, "day": 4 },
        "things": [
            {
                "kind": "event", "title": "Tur til museet", "day": { "month": 1, "day": 14, "weekday": "thursday" },
                "starts": "08:30", "ends": "14:00", "place": "Teknisk museum", "calendar": "Family",
                "quote": "Torsdag 14. januar kl. 08.30",
            },
            {
                "kind": "reminder", "title": "Betal turen", "day": { "month": 1, "day": 11 },
                "amount": { "value": "150", "currency": "NOK" }, "quote": "Betales innen 11. januar",
            },
            {
                "kind": "chore", "title": "Merk matboksen", "day": { "month": 1, "day": 13 }, "people": ["Anna"],
                "quote": "Husk navn på matboksen",
            },
        ],
    })
}

async fn hand_in(session: &Session, name: &str, content: &[u8]) -> Paper {
    let place = session.papers_place().await.unwrap();
    assert_eq!(place, session.papers_place().await.unwrap(), "there is one folder");
    let device = tempfile::tempdir().unwrap();
    let path = device.path().join(name);
    std::fs::write(&path, content).unwrap();
    let file = session.upload(&path, place.space, place.parent, |_| {}).await.unwrap();
    session.hand_in(&[file.id]).await.unwrap()
}

async fn once_read(session: &Session, id: Uuid) -> Paper {
    for _ in 0..200 {
        let paper = session.paper(id).await.unwrap();
        if paper.state != PaperState::Reading {
            return paper;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("nobody reads it");
}

fn yes(paper: &Paper) -> Vec<Accept> {
    paper.proposals.iter().map(|proposal| Accept { proposal: proposal.id, changed: None }).collect()
}

fn thing(paper: &Paper, index: usize) -> Uuid {
    match paper.proposals[index].state {
        ProposalState::Added { thing } => thing,
        other => panic!("not added: {other:?}"),
    }
}

fn task(paper: &Paper, index: usize) -> Listed {
    paper.proposals[index].task.clone().expect("it is on a list")
}

#[tokio::test]
async fn a_letter_becomes_an_event_and_tasks() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let seen = reader(&emil, trip_and_bill()).await;

    let mut changes = Box::pin(emil.changes());
    let paper = hand_in(&emil, "tur.txt", "Hei! Torsdag 14. januar skal vi på tur.".as_bytes()).await;
    assert!(hears(&mut changes, "papers").await);
    let paper = once_read(&emil, paper.id).await;
    assert_eq!(paper.state, PaperState::Read);
    assert_eq!((paper.title.as_str(), paper.sender.as_str()), ("Tur til museet", "Bakken skole"));
    assert!(paper.waits());
    let request = seen.lock().await[0].to_string();
    assert!(request.contains("Hei! Torsdag"), "{request}");
    // The model that reads what strangers write cannot do anything but fill in the form.
    assert_eq!(seen.lock().await[0]["tools"].as_array().unwrap().len(), 1);

    let pages = emil.paper_pages(paper.id).await.unwrap();
    assert_eq!(pages, [Page::Text { text: "Hei! Torsdag 14. januar skal vi på tur.".into() }]);

    // Anna sees nothing of it.
    assert!(anna.paper_pages(paper.id).await.is_err());
    assert!(anna.papers().await.unwrap().is_empty());
    assert_eq!(refusal(anna.paper(paper.id).await.unwrap_err()), ProblemCode::NotFound);
    assert!(anna.file(paper.originals[0].file).await.is_err());
    assert!(anna.hand_in(&[paper.originals[0].file]).await.is_err());

    // Emil changes the title and says yes to both. Saying it twice adds nothing twice.
    let mut accepted = yes(&paper);
    let Suggested::Event(mut details) = paper.proposals[2].what.clone() else { panic!("{paper:?}") };
    details.title = "Museum with the class".into();
    accepted[2].changed = Some(Suggested::Event(details));
    emil.accept_proposals(paper.id, &accepted).await.unwrap();
    let paper = emil.accept_proposals(paper.id, &accepted).await.unwrap();
    assert!(!paper.waits());
    assert_eq!(anna.search_events("Museum with the class").await.unwrap().len(), 1);
    let trip = anna.event(thing(&paper, 2)).await.unwrap();
    let attached = async |session: &Session| -> Vec<Uuid> {
        let there = session.attachments(&Named::thing(trip.id)).await.unwrap().attachments;
        there.iter().filter_map(|one| Some(one.what.thing()?.id)).collect()
    };
    assert_eq!(attached(&emil).await, [paper.originals[0].file]);
    assert!(attached(&anna).await.is_empty(), "nobody else can open the letter yet");
    // What has to be paid is only for Emil until they decide otherwise.
    let pay = task(&paper, 0);
    assert_eq!((pay.task.name.as_str(), pay.audience), ("Betal turen, 150\u{a0}kr", Audience::Private));
    let from_the_letter = Thing::new(ThingKind::Paper, paper.id);
    let names = |tasks: Vec<Listed>| -> Vec<String> { tasks.into_iter().map(|one| one.task.name).collect() };
    let listed = names(emil.tasks_of(&from_the_letter).await.unwrap());
    assert_eq!(listed, ["Betal turen, 150\u{a0}kr", "Merk matboksen"]);
    assert!(anna.tasks_of(&from_the_letter).await.unwrap().is_empty(), "nobody else hears of the letter");
    assert!(anna.tick_task(pay.id, true).await.is_err());

    // Whoever checks it off in To-do or anywhere else sees that at the letter.
    emil.tick_task(pay.id, true).await.unwrap();
    assert!(task(&emil.paper(paper.id).await.unwrap(), 0).task.is_done);
    emil.tick_task(pay.id, false).await.unwrap();
    assert!(!task(&emil.paper(paper.id).await.unwrap(), 0).task.is_done);

    // The chore is on the list that everybody sees.
    let mut home = hub.home().await;
    let chores = "select e.name || ': ' || t.name || ' ' || t.due from to_dos t join entities e on e.id = t.list
        join people on people.id = t.who";
    let chores: Vec<String> = sqlx::query_scalar(chores).fetch_all(&mut home).await.unwrap();
    assert_eq!(chores, ["Chores: Merk matboksen 2027-01-13"]);

    // After sharing, everybody gets from the event to the letter.
    let shared = emil.share_paper(paper.id).await.unwrap();
    assert!(shared.is_shared());
    let letter = shared.originals[0].file;
    assert_eq!(anna.file(letter).await.unwrap().space, Audience::Home);
    assert_eq!(attached(&anna).await, [letter]);

    // Taking back removes it for everybody, and it can be added again.
    let paper = emil.take_back_proposal(paper.id, paper.proposals[2].id).await.unwrap();
    assert_eq!(paper.proposals[2].state, ProposalState::Waiting);
    assert!(anna.search_events("Museum with the class").await.unwrap().is_empty());
    emil.take_back_proposal(paper.id, paper.proposals[1].id).await.unwrap();
    let left: i64 = sqlx::query_scalar("select count(*) from to_dos").fetch_one(&mut home).await.unwrap();
    assert_eq!(left, 0);

    // What somebody deletes in To-do can be put back from here.
    emil.take_back_task(pay.id).await.unwrap();
    let paper = emil.paper(paper.id).await.unwrap();
    assert!(matches!(paper.proposals[0].state, ProposalState::Added { .. }) && paper.proposals[0].task.is_none());
    let paper = emil.take_back_proposal(paper.id, paper.proposals[0].id).await.unwrap();
    assert_eq!(paper.proposals[0].state, ProposalState::Waiting);
    let again = [Accept { proposal: paper.proposals[0].id, changed: None }];
    let paper = emil.accept_proposals(paper.id, &again).await.unwrap();
    let pay = task(&paper, 0);

    // Deleting the letter keeps what came out of it, and the shared original. Until somebody undoes that, there is no letter
    // to lead to.
    let tasks = emil.tasks_of(&from_the_letter).await.unwrap();
    assert!(!tasks.is_empty());
    let deleted = emil.delete_paper(paper.id).await.unwrap().change;
    assert!(emil.papers().await.unwrap().is_empty());
    assert!(emil.tasks_of(&from_the_letter).await.unwrap().is_empty());
    emil.undo_change(deleted).await.unwrap();
    assert_eq!(emil.paper(paper.id).await.unwrap(), paper);
    assert_eq!(emil.tasks_of(&from_the_letter).await.unwrap(), tasks);
    emil.redo_change(deleted).await.unwrap();
    assert_eq!(refusal(emil.paper(paper.id).await.unwrap_err()), ProblemCode::NotFound);
    emil.tick_task(pay.id, true).await.unwrap();
    assert!(anna.file(letter).await.is_ok());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn both_parents_can_hand_in_the_same_letter() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    reader(&emil, trip_and_bill()).await;
    let paper = hand_in(&emil, "tur.txt", b"Tur").await;
    let paper = once_read(&emil, paper.id).await;
    assert_eq!(paper.proposals[2].already, None);
    emil.accept_proposals(paper.id, &yes(&paper)).await.unwrap();

    let paper = hand_in(&anna, "tur.txt", b"Tur").await;
    let paper = once_read(&anna, paper.id).await;
    assert_eq!(paper.proposals[2].already.as_deref(), Some("Tur til museet"));
    assert_eq!(paper.proposals[1].already.as_deref(), Some("Merk matboksen"));

    // Its original goes to the trash with it, and both are back at once.
    let original = paper.originals[0].file;
    let is_in_trash = async || anna.file(original).await.unwrap().trashed_at.is_some();
    let deleted = anna.delete_paper(paper.id).await.unwrap().change;
    assert!(is_in_trash().await && anna.papers().await.unwrap().is_empty());
    let change = anna.change(deleted).await.unwrap();
    assert!(change.things.iter().any(|thing| thing.kind == "paper" && thing.name == paper.title), "{change:#?}");
    assert_eq!((change.audience, change.can_undo), (Audience::Private, true));
    anna.undo_change(deleted).await.unwrap();
    assert!(!is_in_trash().await);
    assert_eq!(anna.paper(paper.id).await.unwrap(), paper);
    // What has to be paid is only on the private list of the other one, and nothing may say so.
    assert_eq!(paper.proposals[0].already, None);

    let dismissed = anna.dismiss_proposal(paper.id, paper.proposals[2].id).await.unwrap();
    assert_eq!(dismissed.proposals[2].state, ProposalState::Dismissed);
    let back = anna.take_back_proposal(paper.id, paper.proposals[2].id).await.unwrap();
    assert_eq!(back.proposals[2].state, ProposalState::Waiting);
    let calendars = emil.calendars().await.unwrap();
    assert!(calendars.iter().any(|calendar| calendar.audience == Audience::Home));
    hub.running.stop().await.unwrap();
}

/// The number of the school is worth keeping, once.
#[tokio::test]
async fn whoever_sent_a_letter_can_be_added() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let mut letter = trip_and_bill();
    letter["organization"] = json!({
        "name": "Bakken skole", "about": "Emmas skole", "phones": ["22 33 44 55"], "hours": "Man–fre 08:00–15:30",
    });
    reader(&emil, letter.clone()).await;
    let paper = hand_in(&emil, "tur.txt", b"Tur").await;
    let paper = once_read(&emil, paper.id).await;
    let proposal = &paper.proposals[3];
    let Suggested::Contact(school) = &proposal.what else { panic!("{proposal:?}") };
    // The trip is in the calendar of the family.
    assert_eq!((school.is, school.audience, &proposal.already), (Is::Organization, Audience::Home, &None));
    assert!(emil.contacts().await.unwrap().contacts.is_empty(), "nothing is added before somebody says yes");
    let accept = [Accept { proposal: proposal.id, changed: None }];
    let paper = emil.accept_proposals(paper.id, &accept).await.unwrap();
    assert_eq!(thing(&paper, 3), school.id);
    let there = anna.contacts().await.unwrap().contacts;
    assert_eq!((there.len(), &*there[0].name, &*there[0].hours), (1, "Bakken skole", "Man–fre 08:00–15:30"));

    let next = hand_in(&anna, "tur.txt", b"Tur").await;
    assert_eq!(once_read(&anna, next.id).await.proposals.len(), 3, "it is there already");
    emil.take_back_proposal(paper.id, proposal.id).await.unwrap();
    assert!(anna.contacts().await.unwrap().contacts.is_empty());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn what_cannot_be_read_says_why_and_can_be_tried_again() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let paper = hand_in(&emil, "tur.txt", b"Tur").await;
    let paper = once_read(&emil, paper.id).await;
    let PaperState::Failed { reason } = &paper.state else { panic!("{paper:?}") };
    assert!(reason.contains("no AI model is available"), "{reason}");
    assert!(paper.waits());

    reader(&emil, trip_and_bill()).await;
    let again = emil.read_paper_again(paper.id).await.unwrap();
    assert_eq!(once_read(&emil, again.id).await.state, PaperState::Read);

    let broken = hand_in(&emil, "broken.pdf", b"%PDF-1.7 but nothing more").await;
    assert!(matches!(once_read(&emil, broken.id).await.state, PaperState::Failed { .. }));
    assert!(matches!(emil.hand_in(&[]).await.unwrap_err(), Error::Refused(_)));

    // What was still waiting when the hub stopped is read when it starts again.
    let last = hand_in(&emil, "last.txt", b"One more").await;
    let hub = hub.restart().await;
    assert_eq!(once_read(&emil, last.id).await.state, PaperState::Read);
    assert_eq!(emil.papers().await.unwrap().len(), 3);
    hub.running.stop().await.unwrap();
}

/// Says this to the assistant in a conversation of its own, and returns that, what it heard about the letter, and which
/// one is in the conversation then.
async fn give(session: &Session, content: Vec<Content>) -> (Uuid, String, Option<Uuid>) {
    let ai = session.ai();
    let talk = ai.start(&NewConversation::default()).await.unwrap().id;
    ai.send(talk, &NewMessage { content, ..NewMessage::default() }).await.unwrap();
    for _ in 0..300 {
        let details = ai.conversation(talk).await.unwrap();
        // The one before says that the tools for letters are open.
        let mut results = details.entries.iter().filter_map(|entry| match &entry.body {
            EntryBody::Result { paper, output, .. } => Some((output.clone(), *paper)),
            _ => None,
        });
        let heard = results.nth(1);
        if let Some((output, paper)) = heard.filter(|_| details.conversation.state == ConversationState::Idle) {
            return (talk, output, paper);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no letter: {:#?}", ai.conversation(talk).await.unwrap());
}

#[tokio::test]
async fn the_assistant_reads_what_comes_with_a_message_and_people_decide_there() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let seen = reader(&emil, trip_and_bill()).await;

    // An email that was dropped into the message.
    let place = emil.papers_place().await.unwrap();
    let device = tempfile::tempdir().unwrap();
    let path = device.path().join("tur.eml");
    std::fs::write(&path, "From: skole@example.com\r\nSubject: Tur\r\n\r\nTorsdag skal vi på tur.").unwrap();
    let file = emil.upload(&path, place.space, place.parent, |_| {}).await.unwrap();
    let attached = Content::File { id: file.id, name: file.name.clone() };
    let (talk, heard, paper) = give(&emil, vec![attached.clone()]).await;
    assert!(heard.contains("Nothing is added before they press Add"), "{heard}");
    let paper = emil.paper(paper.unwrap()).await.unwrap();
    assert_eq!(paper.originals[0].file, file.id);
    assert_eq!(paper.place, Some(Thing::new(ThingKind::Chat, talk)));
    assert!(paper.waits(), "the assistant adds nothing by itself");
    assert!(emil.search_events("museet").await.unwrap().is_empty());
    let paper = emil.accept_proposals(paper.id, &yes(&paper)).await.unwrap();
    assert!(!paper.waits());

    // Giving it to the assistant again shows the same letter there, with what was decided.
    let (other, heard, again) = give(&emil, vec![attached.clone()]).await;
    assert_eq!(again, Some(paper.id));
    assert!(heard.contains("They have decided about all of it"), "{heard}");
    assert_eq!(emil.paper(paper.id).await.unwrap().place, Some(Thing::new(ThingKind::Chat, other)));

    // Nobody else gets to it, also not with the id.
    let (_, heard, theirs) = give(&anna, vec![attached]).await;
    assert!(heard.contains("There is nothing with this id") && theirs.is_none(), "{heard}");
    assert!(anna.papers().await.unwrap().is_empty());

    // A picture and pasted text are kept as private files, so there is always an original.
    let picture = include_bytes!("../../hub-papers/letters/made/birthday-party.jpg");
    let data = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, picture);
    let (_, _, photo) = give(&emil, vec![Content::Image { media_type: "image/jpeg".into(), data }]).await;
    let photo = emil.paper(photo.unwrap()).await.unwrap();
    let original = &photo.originals[0];
    assert!(original.name.ends_with(".jpg") && original.space == Audience::Private, "{original:?}");
    assert!(anna.file(original.file).await.is_err());
    let words = "Torsdag 14. januar skal vi på tur til museet.";
    let (_, _, pasted) = give(&emil, vec![Content::Text { text: words.into() }]).await;
    assert_eq!(emil.paper_pages(pasted.unwrap()).await.unwrap(), [Page::Text { text: words.into() }]);

    // The model that reads what strangers write still has nothing but the form.
    let sorting = seen.lock().await.clone();
    let sorting: Vec<_> = sorting.iter().filter(|request| request.to_string().contains("sort_letter")).collect();
    assert!(sorting.len() >= 3);
    assert!(sorting.iter().all(|request| request["tools"].as_array().unwrap().len() == 1));
    hub.running.stop().await.unwrap();
}
