//! The chat that every group at home has, and how it follows the group.

mod common;

use std::time::Duration;

use common::{
    TestHub, family, family_with_leo,
    friends::until,
    model::model,
    people::{Person, texts},
};
use hub_client::{
    Session,
    messenger::{Body, ChatKind, ChatView, Content, GroupView, Poll, Text, View, Wish},
    protocol::{
        Audience, Circle,
        calendar::{AgendaRequest, CalendarContent, CalendarDetails, EventDetails, EventStatus, NewCalendar, When},
    },
};
use jiff::civil::{Date, date};
use uuid::Uuid;

async fn person(session: &Session) -> Uuid {
    session.me().await.unwrap().person.id
}

fn names(chat: &ChatView) -> Vec<&str> {
    let mut names: Vec<&str> = chat.members.iter().map(|member| member.name.as_str()).collect();
    names.sort_unstable();
    names
}

/// What a chat shows about its group while somebody is in one and not in the other.
fn group(id: Uuid, missing: &[Uuid], waiting: &[Uuid]) -> GroupView {
    GroupView { id, missing: missing.to_vec(), waiting: waiting.to_vec() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_follows_its_group() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (emil_id, anna_id, leo_id) = (person(&emil).await, person(&anna).await, person(&leo).await);
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    let leo = Person::open(&leo, folder.path()).await;
    emil.knows(3).await;
    anna.knows(3).await;

    let parents = emil.session.add_group("Parents".into(), vec![anna_id]).await.unwrap();
    let chat = emil.chats.start_group(&parents, "🌳", &[], false).unwrap();
    assert_eq!(chat, Circle::chat(parents.id, emil.address.home));
    emil.chats.say(chat, "Only for us").unwrap();
    anna.reads(chat, "Only for us").await;
    // Anna does the same, and it is the same chat.
    let known = anna.session.circles().await.unwrap();
    assert_eq!(anna.chats.start_group(&known[0], "", &[], false).unwrap(), chat);
    for person in [&emil, &anna] {
        person
            .sees("the chat of the group", |view| {
                let chat = view.chat(chat)?;
                (chat.title == "Parents" && chat.group == Some(group(parents.id, &[], &[]))).then_some(())
            })
            .await;
    }

    // The group gets another name and Leo. The hub alone cannot put him into the chat.
    let people = vec![emil_id, anna_id, leo_id];
    emil.session.change_circle(parents.id, "Cabin".into(), people).await.unwrap();
    for person in [&emil, &anna] {
        person
            .sees("that Leo is missing", |view| {
                let chat = view.chat(chat)?;
                let is_missing = chat.group == Some(group(parents.id, &[leo_id], &[]));
                (chat.title == "Cabin" && is_missing && chat.members.len() == 2).then_some(())
            })
            .await;
    }
    assert!(leo.chats.view().borrow().chat(chat).is_none());
    anna.chats.change(chat, Wish::Bring(vec![leo_id])).unwrap();
    anna.chats.say(chat, "Welcome Leo").unwrap();
    leo.reads(chat, "Welcome Leo").await;
    leo.sees("only new messages", |view| (!texts(view.chat(chat)?).contains(&"Only for us".into())).then_some(()))
        .await;

    // Leo leaves the group, and with it the chat.
    leo.session.change_circle(parents.id, "Cabin".into(), vec![emil_id, anna_id]).await.unwrap();
    leo.sees("that the chat is gone", |view| view.chat(chat).is_none().then_some(())).await;
    emil.sees("that Leo left", |view| (view.chat(chat)?.members.len() == 2).then_some(())).await;
    emil.chats.say(chat, "A surprise for Leo").unwrap();
    anna.reads(chat, "A surprise for Leo").await;
    assert!(leo.chats.view().borrow().chat(chat).is_none());

    // Nobody sees the chat of a group that is deleted, and it is back with the group.
    emil.session.delete_circle(parents.id).await.unwrap();
    for person in [&emil, &anna] {
        person.sees("that the chat is gone", |view: &View| view.chat(chat).is_none().then_some(())).await;
    }
    assert_eq!(leo.session.deleted_circles().await.unwrap(), []);
    anna.session.restore_circle(parents.id).await.unwrap();
    for person in [&emil, &anna] {
        person.reads(chat, "A surprise for Leo").await;
    }
    anna.chats.say(chat, "Back again").unwrap();
    emil.reads(chat, "Back again").await;
    emil.sees("both", |view| (names(view.chat(chat)?) == ["Anna", "Emil Müller"]).then_some(())).await;
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_who_has_not_opened_the_app_comes_in_later() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (anna_id, leo_id) = (person(&anna).await, person(&leo).await);
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;

    let cabin = emil.session.add_group("Cabin".into(), vec![anna_id, leo_id]).await.unwrap();
    let chat = emil.chats.start_group(&cabin, "", &[], false).unwrap();
    emil.chats.say(chat, "Who brings food?").unwrap();
    anna.reads(chat, "Who brings food?").await;
    let is_waiting = |view: &View| (view.chat(chat)?.group == Some(group(cabin.id, &[], &[leo_id]))).then_some(());
    emil.sees("that Leo is on the way", is_waiting).await;
    anna.sees("that Leo is on the way", is_waiting).await;

    let leo = Person::open(&leo, folder.path()).await;
    leo.sees("the chat", |view| view.chat(chat).filter(|chat| !chat.gone).map(|_| ())).await;
    anna.sees("all three", |view| {
        let chat = view.chat(chat)?;
        (chat.members.len() == 3 && chat.group == Some(group(cabin.id, &[], &[]))).then_some(())
    })
    .await;
    leo.chats.say(chat, "I do").unwrap();
    emil.reads(chat, "I do").await;
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_that_was_made_without_an_app_gets_its_chat() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let anna_id = person(&anna).await;
    // The AI asks the hub in the same way.
    let garden = emil.choose_people(Some("Garden".into()), vec![anna_id]).await.unwrap();
    let anna = Person::open(&anna, folder.path()).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let chat = Circle::chat(garden.id, anna.address.home);
    assert!(anna.chats.view().borrow().chat(chat).is_none());
    let emil = Person::open(&emil, folder.path()).await;
    for person in [&anna, &emil] {
        person
            .sees("the chat", |view| {
                let chat = view.chat(chat)?;
                (chat.title == "Garden" && names(chat) == ["Anna", "Assistant", "Emil Müller"]).then_some(())
            })
            .await;
    }
    // Anna's app has only heard of it later, but it is as old in both.
    let at = |person: &Person| person.chats.view().borrow().chat(chat).unwrap().at;
    until("the same time", || async { (at(&anna) == at(&emil)).then_some(()) }).await;
    until("the hub to know", || async {
        let known = emil.session.circles().await.unwrap();
        (known.len() == 1 && known[0].name.as_deref() == Some("Garden")).then_some(())
    })
    .await;
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

/// What stands in the calendars of this person on the big day.
/// Far enough away that the assistant never takes it for a slip, as it does with what is over.
const DAY: Date = date(2086, 5, 4);

async fn on_the_day(session: &Session) -> Vec<String> {
    let request = AgendaRequest { from: DAY, to: date(2086, 5, 5), time_zone: "UTC".into(), calendars: vec![] };
    let mut titles: Vec<_> =
        session.agenda(&request).await.unwrap().occurrences.into_iter().map(|one| one.title).collect();
    titles.sort_unstable();
    titles
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ai_in_the_chat_of_a_group_knows_what_the_group_has() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let anna_id = person(&anna).await;
    let seen = model(&emil, |last| match () {
        () if last.contains("Should the AI speak?") && last.contains("the big day") => "speak",
        () if last.contains("Should the AI speak?") => "quiet",
        () if last.contains("Saved:") => "Added.",
        () if last.contains("Cake at noon") => "The cake comes at noon.",
        () if last.contains("No events") => "I have no idea.",
        () if last.contains("Add the balloons") => {
            r#"call save_event {"calendar":"Surprises","title":"Balloons","start":"2086-05-04"}"#
        }
        () if last.contains("the big day") => r#"call agenda {"database":"private","from":"2086-05-04"}"#,
        () => "[quiet]",
    })
    .await;
    let group = emil.add_group("Surprise".into(), vec![anna_id]).await.unwrap();
    let details = CalendarDetails {
        name: "Surprises".into(),
        description: String::new(),
        color: "#3F7AE0".into(),
        icon: None,
        people: vec![],
        content: CalendarContent::Events,
    };
    let calendar = NewCalendar { audience: Audience::Circle(group.id), details };
    let calendar = emil.add_calendar(&calendar).await.unwrap().id;
    let cake = EventDetails {
        calendar,
        title: "Cake at noon".into(),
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
    };
    emil.add_event(&cake).await.unwrap();

    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;
    emil.sees("the AI", |view| {
        view.contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some()).then_some(())
    })
    .await;
    let chat = emil.chats.start_group(&group, "", &[], true).unwrap();
    anna.sees("the chat", |view| view.chat(chat).map(drop)).await;
    anna.chats.say(chat, "What is planned for the big day?").unwrap();
    emil.reads(chat, "The cake comes at noon.").await;
    assert!(seen.lock().iter().any(|request| request.contains("the group that this chat belongs to")));

    // Everybody in the group is here and hears it, so nobody has to allow anything.
    emil.chats.say(chat, "Add the balloons for the big day").unwrap();
    anna.reads(chat, "Added.").await;
    assert_eq!(on_the_day(&anna.session).await, ["Balloons", "Cake at noon"]);
    assert_eq!(on_the_day(&leo).await, [] as [&str; 0]);

    // The same two people in another chat are not the group.
    let other = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], true).unwrap();
    anna.sees("the other chat", |view| view.chat(other).map(drop)).await;
    anna.chats.say(other, "What is planned for the big day?").unwrap();
    emil.reads(other, "I have no idea.").await;
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ai_in_a_chat_knows_how_everybody_has_voted() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let anna_id = person(&anna).await;
    let seen = model(&emil, |last| match () {
        () if last.contains("Should the AI speak?") && last.contains("What did we choose?") => "speak",
        () if last.contains("Should the AI speak?") => "quiet",
        () if last.contains("What did we choose?") => "Tacos.",
        () => "[quiet]",
    })
    .await;
    let group = emil.add_group("Friday".into(), vec![anna_id]).await.unwrap();
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;
    emil.sees("the AI", |view| {
        view.contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some()).then_some(())
    })
    .await;
    let chat = emil.chats.start_group(&group, "", &[], true).unwrap();
    anna.sees("the chat", |view| view.chat(chat).map(drop)).await;

    let poll = Poll { options: vec!["Pizza".into(), "Tacos".into()], several: false };
    emil.chats.say(chat, Content::Text(Text::poll("What do we eat?".into(), &poll))).unwrap();
    // How many have chosen each option.
    let votes = |view: &View| {
        view.chat(chat)?.messages.iter().rev().find_map(|message| match &message.body {
            Body::Text { poll: Some(poll), .. } => {
                Some((message.id, poll.options.iter().map(|(_, people)| people.len()).collect::<Vec<_>>()))
            }
            _ => None,
        })
    };
    let (message, _) = anna.sees("the poll", votes).await;
    let vote = |place| Content::Vote { message, options: vec![place], text: String::new() };
    anna.chats.say(chat, vote(0)).unwrap();
    emil.chats.say(chat, vote(1)).unwrap();
    // Whoever votes first is named first.
    anna.sees("the vote of Emil", |view| (votes(view)?.1 == [1, 1]).then_some(())).await;
    anna.chats.say(chat, vote(1)).unwrap();
    for person in [&emil, &anna] {
        person.sees("both votes", |view| (votes(view)?.1 == [0, 2]).then_some(())).await;
    }
    anna.chats.say(chat, "What did we choose?").unwrap();
    emil.reads(chat, "Tacos.").await;
    let is_told =
        |request: &String| request.contains("What did we choose?") && request.contains("Tacos: Emil Müller, Anna");
    let asked: Vec<_> = seen.lock().iter().filter(|seen| seen.contains("What did we choose?")).cloned().collect();
    assert!(asked.iter().any(is_told), "{asked:#?}");
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}
