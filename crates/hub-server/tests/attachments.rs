//! What is attached to something, and above all who finds out about it.

mod common;

use common::{TestHub, family, family_with_leo, friends::upload, hears, refusal};
use futures::StreamExt;
use hub_client::{
    Session,
    protocol::{
        Audience, Changed, File, ProblemCode,
        attachments::{ATTACHMENTS, Attachable, Attachments, ChangeAttachments},
        calendar::*,
        changes::Change,
        homes,
        screens::{Act, Item, Part, Touch},
        search::{Find, Named},
        to_dos::NewTask,
    },
};
use jiff::{
    ToSpan,
    civil::{Date, date},
};
use uuid::Uuid;

const DAY: Date = date(2027, 5, 4);

async fn calendar(session: &Session, name: &str, audience: Audience) -> Uuid {
    let content = CalendarContent::Events;
    let (name, description, color) = (name.into(), String::new(), "#3F7AE0".into());
    let details = CalendarDetails { name, description, color, icon: None, people: vec![], content };
    session.add_calendar(&NewCalendar { audience, details }).await.unwrap().id
}

fn event(calendar: Uuid, title: &str) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when: When::Days { first: DAY, last: DAY },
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
        meeting: None,
    }
}

fn file(file: &File) -> Attachable {
    Attachable::file(file.id)
}

fn page(address: &str) -> Attachable {
    Attachable::Web { address: address.into(), title: String::new() }
}

fn add(what: impl IntoIterator<Item = Attachable>) -> ChangeAttachments {
    ChangeAttachments::add(what)
}

fn remove(what: impl IntoIterator<Item = Attachable>) -> ChangeAttachments {
    add(what).back()
}

fn names(there: &Attachments) -> Vec<&str> {
    there.attachments.iter().map(|one| one.what.name()).collect()
}

async fn on(session: &Session, event: Uuid) -> Vec<String> {
    let there = session.attachments(&Named::thing(event)).await.unwrap();
    names(&there).into_iter().map(String::from).collect()
}

/// A ticket out of a private mailbox on an event of the family is only there for whoever has the ticket.
#[tokio::test(flavor = "multi_thread")]
async fn only_those_who_see_both_find_out() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let travel = calendar(&emil, "Travel", Audience::Home).await;
    let ticket = upload(&emil, Audience::Private, "Ticket.pdf", b"seat 14A").await;
    let packing = upload(&emil, Audience::Home, "Packing list.txt", b"socks").await;
    let mut news = std::pin::pin!(leo.changes());
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));

    let new = NewEvent { details: event(travel, "Flight to Oslo"), attachments: vec![file(&ticket)] };
    let flight = emil.add_event_with(&new).await.unwrap().id;
    let to = Named::thing(flight);
    let there = emil.attachments(&to).await.unwrap();
    assert_eq!((names(&there), there.attachments[0].audience), (vec!["Ticket.pdf"], Audience::Private));
    assert_eq!(on(&anna, flight).await, [""; 0]);
    // The ticket itself is as private as before, and nothing says that it is there.
    let ticket_there = Named::file(ticket.id);
    assert_eq!(refusal(anna.attachments(&ticket_there).await.unwrap_err()), ProblemCode::NotFound);
    let there = emil.attachments(&ticket_there).await.unwrap();
    assert_eq!(there.attached_to.iter().map(|one| &*one.title).collect::<Vec<_>>(), ["Flight to Oslo"]);
    assert!(!hears(&mut news, ATTACHMENTS).await, "nobody hears that something private is attached");

    // Everybody can attach what they see, and it is there once however often they do.
    for _ in 0..2 {
        anna.change_attachments(&to, &add([file(&packing), page("norwegian.no")])).await.unwrap();
    }
    assert!(hears(&mut news, ATTACHMENTS).await);
    assert_eq!(on(&leo, flight).await, ["Packing list.txt", "https://norwegian.no/"]);
    assert_eq!(on(&emil, flight).await, ["Ticket.pdf", "Packing list.txt", "https://norwegian.no/"]);
    let guess = anna.change_attachments(&to, &add([file(&ticket)])).await.unwrap_err();
    assert_eq!(refusal(guess), ProblemCode::NotFound, "nobody can find out that it exists");
    let after = anna.change_attachments(&to, &remove([file(&ticket), file(&packing)])).await.unwrap();
    assert_eq!(names(&after), ["https://norwegian.no/"]);
    assert_eq!(on(&emil, flight).await, ["Ticket.pdf", "https://norwegian.no/"], "nobody removes what they cannot see");
    for wrong in [page("javascript:alert(1)"), Attachable::Thing(to.clone())] {
        assert_eq!(refusal(emil.change_attachments(&to, &add([wrong])).await.unwrap_err()), ProblemCode::Refused);
    }

    // Once the file is for others, so is the attachment, and the other way around.
    let person = async |session: &Session| session.me().await.unwrap().person.id;
    let circle = emil.choose_people(None, vec![person(&emil).await, person(&anna).await]).await.unwrap();
    let id = ticket.id.to_string();
    emil.show_to(homes::FILES, &id, Audience::Circle(circle.id)).await.unwrap();
    assert_eq!((on(&anna, flight).await.len(), on(&leo, flight).await.len()), (2, 1));
    emil.show_to(homes::FILES, &id, Audience::Private).await.unwrap();
    assert_eq!((on(&anna, flight).await.len(), on(&emil, flight).await.len()), (1, 2));

    // What has to do with something can be searched for, by those who see it.
    let with = |id| Find { with: vec![id], most: 20, ..Find::default() };
    let finds = async |session: &Session| -> Vec<String> {
        session.find(&with(flight)).await.unwrap().finds.into_iter().map(|find| find.title).collect()
    };
    for _ in 0..100 {
        if finds(&emil).await.contains(&"Ticket.pdf".into()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(finds(&emil).await.contains(&"Ticket.pdf".into()));
    assert!(!finds(&anna).await.contains(&"Ticket.pdf".into()));

    // What is in the trash is not shown, and is there again once somebody restores it.
    emil.move_to_trash(ticket.id).await.unwrap();
    assert_eq!(on(&emil, flight).await, ["https://norwegian.no/"]);
    emil.bring_back(ticket.id).await.unwrap();
    assert_eq!(on(&emil, flight).await, ["Ticket.pdf", "https://norwegian.no/"]);

    // An event in a calendar of one's own is nobody else's business either.
    let own = calendar(&emil, "Mine", Audience::Private).await;
    let gift = NewEvent { details: event(own, "Gift"), attachments: vec![file(&packing)] };
    let secret = emil.add_event_with(&gift).await.unwrap().id;
    assert_eq!(on(&emil, secret).await, ["Packing list.txt"]);
    assert_eq!(refusal(anna.attachments(&Named::thing(secret)).await.unwrap_err()), ProblemCode::NotFound);
    assert!(anna.attachments(&Named::file(packing.id)).await.unwrap().attached_to.is_empty());
    let hub = hub.restart().await;
    hub.running.stop().await.unwrap();
}

/// Attachments belong to the same change as the rest of the event, for every occurrence that it is about.
#[tokio::test(flavor = "multi_thread")]
async fn each_time_of_a_repeating_event_can_have_its_own() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let sport = calendar(&emil, "Sport", Audience::Home).await;
    let own = calendar(&emil, "Mine", Audience::Private).await;
    let plan = upload(&emil, Audience::Home, "Season.pdf", b"season").await;
    let secret = upload(&emil, Audience::Private, "Contract.pdf", b"contract").await;
    let map = upload(&anna, Audience::Home, "Map.pdf", b"map").await;
    let repeat = Some(Repeat::Rule { rule: "FREQ=WEEKLY".into() });
    let details = EventDetails { repeat, ..event(sport, "Practice") };
    let practice = NewEvent { details, attachments: vec![file(&plan), file(&secret)] };
    let practice = emil.add_event_with(&practice).await.unwrap();

    let week = |weeks: i64| DAY + (weeks * 7).days();
    let edit = |event: &Event, scope, weeks: Option<i64>, attachments| {
        let mut details = event.details.clone();
        if let Some(weeks) = weeks {
            details.when = When::Days { first: week(weeks), last: week(weeks) };
        }
        let original = weeks.map(|weeks| week(weeks).at(0, 0, 0, 0));
        EditEvent { version: event.version, scope, original, undo: Some(Uuid::now_v7()), details, attachments }
    };
    // Anna adds something to one of them. It keeps what all of them have, also what she cannot see.
    let there = anna.event(practice.id).await.unwrap();
    let one = edit(&there, Scope::This, Some(1), add([file(&map)]));
    let away = anna.change_event(practice.id, &one).await.unwrap();
    assert_ne!(away.id, practice.id);
    assert_eq!(on(&emil, away.id).await, ["Season.pdf", "Contract.pdf", "Map.pdf"]);
    assert_eq!(on(&anna, away.id).await, ["Season.pdf", "Map.pdf"]);
    assert_eq!(on(&emil, practice.id).await, ["Season.pdf", "Contract.pdf"]);

    // From the third on, and then all that are left.
    let there = emil.event(practice.id).await.unwrap();
    let later = edit(&there, Scope::ThisAndLater, Some(2), add([page("https://club.example/")]));
    let later = emil.change_event(practice.id, &later).await.unwrap();
    assert_eq!(on(&emil, later.id).await, ["Season.pdf", "Contract.pdf", "https://club.example/"]);
    assert_eq!(on(&emil, practice.id).await, ["Season.pdf", "Contract.pdf"]);
    let there = emil.event(practice.id).await.unwrap();
    let all = edit(&there, Scope::All, None, remove([file(&plan)]));
    let after = emil.change_event(practice.id, &all).await.unwrap();
    assert_eq!(after.version, there.version, "the event itself is the same");
    assert_eq!((on(&emil, practice.id).await, on(&emil, away.id).await.len()), (vec!["Contract.pdf".into()], 2));
    assert_eq!(on(&emil, later.id).await.len(), 3, "it is an event of its own");
    emil.undo_event_change(all.undo.unwrap()).await.unwrap();
    assert_eq!((on(&emil, practice.id).await.len(), on(&emil, away.id).await.len()), (2, 3));

    // They stay with an event that moves, and with one that is deleted and comes back.
    let there = emil.event(later.id).await.unwrap();
    let mut mine = edit(&there, Scope::All, None, ChangeAttachments::default());
    mine.details.calendar = own;
    emil.change_event(later.id, &mine).await.unwrap();
    assert_eq!(on(&emil, later.id).await.len(), 3);
    emil.undo_event_change(mine.undo.unwrap()).await.unwrap();
    assert_eq!((on(&emil, later.id).await.len(), on(&anna, later.id).await.len()), (3, 2));
    let gone = DeleteEvent { scope: Scope::All, original: None, undo: Some(Uuid::now_v7()) };
    anna.delete_event(practice.id, &gone).await.unwrap();
    assert!(emil.attachments(&Named::thing(practice.id)).await.is_err());
    anna.undo_event_change(gone.undo.unwrap()).await.unwrap();
    assert_eq!((on(&emil, practice.id).await.len(), on(&emil, away.id).await.len()), (2, 3));
    hub.running.stop().await.unwrap();
}

/// Activity says what was attached and undoes it, for those who can see it.
#[tokio::test(flavor = "multi_thread")]
async fn activity_shows_and_undoes_it() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let travel = calendar(&emil, "Travel", Audience::Home).await;
    let ticket = upload(&emil, Audience::Private, "Ticket.pdf", b"seat 14A").await;
    let packing = upload(&emil, Audience::Home, "Packing list.txt", b"socks").await;
    let new = NewEvent { details: event(travel, "Flight"), attachments: vec![file(&ticket), file(&packing)] };
    let flight = emil.add_event_with(&new).await.unwrap().id;
    let to = Named::thing(flight);
    let said = |change: &Change| -> Vec<String> {
        let thing = change.things.iter().find(|thing| thing.id == Some(flight));
        let fields = thing.into_iter().flat_map(|thing| &thing.fields).filter(|field| field.name == "Attachment");
        let said = fields.map(|field| format!("{:?} {:?}", field.was, field.became));
        said.collect()
    };
    let latest = async |session: &Session| session.recent_changes(None).await.unwrap().changes.remove(0);

    // It belongs to the same change as the event.
    let (mine, annas) = (latest(&emil).await, latest(&anna).await);
    assert_eq!((mine.id, mine.things.len(), said(&mine).len()), (annas.id, 1, 2));
    assert!(said(&annas).len() == 1 && said(&annas)[0].contains("Packing list.txt"), "{annas:?}");

    // Removing something is a change of its own.
    emil.change_attachments(&to, &remove([file(&ticket), file(&packing)])).await.unwrap();
    let (removed, annas) = (latest(&emil).await, latest(&anna).await);
    assert_eq!((said(&removed).len(), said(&annas).len(), removed.id), (2, 1, annas.id));
    emil.undo_change(removed.id).await.unwrap();
    assert_eq!(on(&emil, flight).await, ["Ticket.pdf", "Packing list.txt"], "in the same order as before");
    assert!(latest(&emil).await.undone.is_some());
    emil.redo_change(removed.id).await.unwrap();
    assert_eq!(on(&emil, flight).await, [""; 0]);
    emil.undo_change(removed.id).await.unwrap();

    // What only one person sees is in nobody else's Activity.
    emil.change_attachments(&to, &remove([file(&ticket)])).await.unwrap();
    let (mine, annas) = (latest(&emil).await, latest(&anna).await);
    assert!(mine.id != annas.id && mine.audience == Audience::Private, "{annas:?}");
    assert!(anna.undo_change(mine.id).await.is_err());
    emil.undo_change(mine.id).await.unwrap();

    // Undoing the event takes everything with it, and brings it back.
    let changes = emil.recent_changes(None).await.unwrap().changes;
    let made = changes.iter().find(|change| said(change).len() == 2 && change.id != removed.id).unwrap().id;
    emil.undo_change(made).await.unwrap();
    assert!(emil.attachments(&to).await.is_err());
    emil.redo_change(made).await.unwrap();
    assert_eq!(on(&emil, flight).await.len(), 2);
    hub.running.stop().await.unwrap();
}

/// What a program keeps can have some like everything else, and its rows only say how many whoever looks can see.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_can_have_some() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let lists = emil.task_lists().await.unwrap();
    let chores = lists.iter().find(|list| list.audience == Audience::Home).unwrap();
    let new = NewTask { name: "Return the drill".into(), list: Some(chores.id), ..NewTask::default() };
    let task = emil.add_task(&new).await.unwrap();
    let to = Named::thing(task);
    let receipt = upload(&emil, Audience::Private, "Receipt.pdf", b"999 kr").await;
    let manual = upload(&emil, Audience::Home, "Manual.pdf", b"Keep it dry").await;
    emil.change_attachments(&to, &add([file(&receipt), file(&manual)])).await.unwrap();
    assert_eq!((on(&emil, task).await.len(), on(&anna, task).await), (2, vec!["Manual.pdf".to_owned()]));
    let count = async |session: &Session| session.standing(&[to.clone()]).await.unwrap()[0].attachments;
    assert_eq!((count(&emil).await, count(&anna).await), (2, 1));
    // How many there are on something private is nobody else's business, not even that of whoever sees what is attached.
    let mine = emil.add_task(&NewTask { name: "Wrap the drill".into(), ..NewTask::default() }).await.unwrap();
    emil.change_attachments(&Named::thing(mine), &add([file(&manual)])).await.unwrap();
    assert_eq!(anna.standing(&[Named::thing(mine)]).await.unwrap(), []);

    // The page says which task a row stands for, and the form for it brings them along.
    let page = anna.screens().await.unwrap().into_iter().find(|screen| screen.name == "To-do").unwrap();
    let state = serde_json::from_value(serde_json::json!({ "list": chores.id })).unwrap();
    let look = anna.screen(page.id, &Touch { state, ..Touch::default() }).await.unwrap();
    let rows = look.parts.iter().filter_map(|part| match part {
        Part::List { items, .. } => Some(items),
        _ => None,
    });
    let row: &Item = rows.flatten().find(|item| item.title == "Return the drill").unwrap();
    let Some(Act::Form(form)) = &row.press else { panic!("{row:?}") };
    assert_eq!((row.attachments, form.attachments), (Some(task), Some(task)));
}
