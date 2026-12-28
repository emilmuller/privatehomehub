//! What some of the people at home share, and how little the others notice of it.

mod common;

use std::time::Duration;

use common::{
    TestHub, connect, family_with_leo, form,
    friends::{until, upload},
    refusal, role,
};
use futures::{Stream, StreamExt};
use hub_client::{
    Error, Hub as FoundHub, Session,
    protocol::{
        Audience, ChangeFile, Changed, Chosen, Circle, Destination, HubLink, NewAlbum, NewFolder, NewPlace,
        ProblemCode, SavePlace,
        activity::Filter,
        calendar::*,
        changes::Change,
        contacts::Contact,
        homes::{ALBUMS, CALENDARS, CONTACTS, FILES, SCREENS, THINGS, WIKI},
        screens::{Doing, Look, Part, Touch},
        search::Find,
        wiki::{NewWikiMemo, SaveWikiPage},
    },
};
use jiff::civil::date;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

async fn person(session: &Session) -> Uuid {
    session.me().await.unwrap().person.id
}

fn calendar(name: &str, audience: Audience) -> NewCalendar {
    let details = CalendarDetails {
        name: name.into(),
        description: String::new(),
        color: "#3F7AE0".into(),
        icon: None,
        people: vec![],
        content: CalendarContent::Events,
    };
    NewCalendar { audience, details }
}

fn event(calendar: Uuid, title: &str) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when: When::Days { first: date(2026, 5, 4), last: date(2026, 5, 4) },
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

async fn sees_calendar(session: &Session, id: Uuid) -> bool {
    session.calendars().await.unwrap().iter().any(|calendar| calendar.id == id)
}

async fn finds(session: &Session, text: &str) -> Vec<String> {
    let find = Find { text: text.into(), most: 10, ..Find::default() };
    let found = session.find(&find).await.unwrap();
    assert_eq!(found.total as usize, found.finds.len(), "the number says no more than the list");
    found.finds.into_iter().map(|found| found.title).collect()
}

/// Waits until somebody hears of anything at all.
async fn hears_something(changes: &mut (impl Stream<Item = Changed> + Unpin), patience: Duration) -> Option<Changed> {
    tokio::time::timeout(patience, changes.next()).await.ok().flatten()
}

/// Lets what is on its way arrive, such as that everything may be new after connecting. Calendars hear of photos three
/// seconds later.
async fn quiet(changes: &mut (impl Stream<Item = Changed> + Unpin)) {
    while hears_something(changes, Duration::from_secs(4)).await.is_some() {}
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_else_notices_a_surprise() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (emil_id, anna_id) = (person(&emil).await, person(&anna).await);

    let circle = emil.choose_people(None, vec![anna_id]).await.unwrap();
    assert_eq!((circle.name.as_ref(), circle.people.len()), (None, 2));
    let again = anna.choose_people(None, vec![anna_id, emil_id]).await.unwrap();
    assert_eq!(again.id, circle.id, "the same people are one group, whoever chooses them");
    let of = Audience::Circle(circle.id);
    assert_eq!(anna.circles().await.unwrap(), [circle.clone()]);
    assert_eq!(leo.circles().await.unwrap(), []);
    // Its database is ready before Leo listens, and so is what Leo begins with.
    assert!(emil.calendars().await.unwrap().iter().all(|calendar| calendar.audience != of));
    leo.calendars().await.unwrap();
    // The hub makes the first one right after it starts, which can take a while on a busy computer.
    let titles = async || -> Vec<String> {
        let activity = leo.activity(None, Filter::Everything).await.unwrap();
        activity.items.into_iter().map(|item| item.title).collect()
    };
    until("the first restore point", || async {
        titles().await.contains(&"Created a restore point".to_owned()).then_some(())
    })
    .await;
    let (mut to_anna, mut to_leo) = (Box::pin(anna.changes()), Box::pin(leo.changes()));
    tokio::join!(quiet(&mut to_anna), quiet(&mut to_leo));

    let surprises = emil.add_calendar(&calendar("Surprises", of)).await.unwrap();
    assert_eq!(surprises.audience, of);
    let party = emil.add_event(&event(surprises.id, "Party for Leo")).await.unwrap();
    let cake = upload(&emil, of, "cake recipe.txt", b"Three eggs and a lot of chocolate").await;
    let folder = NewFolder { space: of, parent: None, name: "Presents".into(), keep_out_of_photos: false };
    let presents = anna.create_folder(&folder).await.unwrap();
    let album = anna.create_album(&NewAlbum { space: of, name: "Earlier parties".into() }).await.unwrap();
    let page = SaveWikiPage {
        of,
        id: None,
        folder: "Leo".into(),
        name: "What Leo wants".into(),
        about: "Ideas for presents".into(),
        always: false,
        applies_to: None,
        private: false,
        text: "A telescope, the red one.".into(),
        version: 0,
        shown: vec![],
        sources: vec![],
    };
    let page = anna.save_wiki_page(&page).await.unwrap().page.card.id;
    let memo = NewWikiMemo { of, text: "Leo is afraid of balloons".into() };
    let memo = emil.add_wiki_memo(&memo).await.unwrap();

    let baker =
        Contact { audience: of, name: "Baker Olsen".into(), about: "Makes the cake for Leo".into(), ..Contact::new() };
    emil.save_contact(&baker).await.unwrap();

    // Anna is in on it, and gets it right away.
    assert!(hears_something(&mut to_anna, Duration::from_secs(5)).await.is_some());
    assert!(sees_calendar(&anna, surprises.id).await);
    assert_eq!(anna.event(party.id).await.unwrap().details.title, "Party for Leo");
    let of_the_circle = |changes: Vec<Change>| changes.into_iter().filter(|change| change.audience == of).collect();
    let changes: Vec<Change> = of_the_circle(anna.recent_changes(None).await.unwrap().changes);
    let baker_is_new = changes.iter().find(|change| change.things[0].name == "Baker Olsen").unwrap();
    assert_eq!((baker_is_new.by.as_ref().map(|by| by.id), baker_is_new.can_undo), (Some(emil_id), true));
    let of_leo = leo.recent_changes(None).await.unwrap().changes;
    assert!(of_leo.iter().all(|change| change.audience == Audience::Home && change.id != baker_is_new.id));
    assert_eq!(refusal(leo.undo_change(baker_is_new.id).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(anna.file(cake.id).await.unwrap().space, of);
    assert_eq!(&anna.content(cake.id, 0..10).await.unwrap()[..], b"Three eggs");
    let into = Destination { space: of, parent: Some(presents.id) };
    let moved = ChangeFile { move_to: Some(into), ..ChangeFile::default() };
    anna.change_file(cake.id, &moved).await.unwrap();
    assert_eq!(emil.files(of, Some(presents.id), 0).await.unwrap().len(), 1);
    assert!(emil.albums().await.unwrap().iter().any(|one| one.id == album.id));
    assert!(emil.wiki_page(of, page).await.unwrap().text.starts_with("A telescope, the red one."));
    assert_eq!(anna.wiki_memos(of, None).await.unwrap()[0].text, "Leo is afraid of balloons");
    until("Anna finds the party", || async {
        (finds(&anna, "party").await.contains(&"Party for Leo".to_owned())).then_some(())
    })
    .await;
    until("Emil finds the telescope", || async { (!finds(&emil, "telescope").await.is_empty()).then_some(()) }).await;
    assert!(anna.contacts().await.unwrap().contacts.iter().any(|one| one.name == "Baker Olsen" && one.audience == of));
    let tree = anna.tree(None).await.unwrap();
    assert!(tree.spaces.iter().any(|one| one.space == of), "{:?}", tree.spaces);

    // Leo hears nothing at all, not even that there is something they may not see.
    let heard = hears_something(&mut to_leo, Duration::from_secs(4)).await;
    assert!(heard.is_none(), "{heard:?}, and in Activity: {:?}", titles().await);
    assert!(
        leo.calendars()
            .await
            .unwrap()
            .iter()
            .all(|calendar| matches!(calendar.audience, Audience::Home | Audience::Private))
    );
    for text in ["party", "telescope", "balloons", "chocolate", "presents"] {
        assert_eq!(finds(&leo, text).await, [""; 0], "{text}");
    }
    assert!(leo.albums().await.unwrap().iter().all(|one| one.id != album.id));
    assert!(leo.folders().await.unwrap().iter().all(|one| one.id != presents.id));
    assert!(leo.recent().await.unwrap().iter().all(|one| one.id != cake.id));
    assert!(leo.wiki().await.unwrap().iter().all(|card| card.id != page));
    assert!(leo.contacts().await.unwrap().contacts.is_empty());
    let tree = leo.tree(None).await.unwrap();
    assert!(tree.spaces.iter().all(|one| one.space != of) && tree.items.iter().all(|file| file.space != of));
    let nowhere = [
        refusal(leo.event(party.id).await.unwrap_err()),
        refusal(leo.file(cake.id).await.unwrap_err()),
        refusal(leo.content(cake.id, 0..10).await.unwrap_err()),
        refusal(leo.album(album.id, 0).await.unwrap_err()),
        refusal(leo.files(of, None, 0).await.unwrap_err()),
        refusal(leo.wiki_page(of, page).await.unwrap_err()),
        refusal(leo.delete_wiki_memo(of, memo.id).await.unwrap_err()),
        refusal(leo.add_calendar(&calendar("Mine", of)).await.unwrap_err()),
        refusal(leo.create_folder(&folder).await.unwrap_err()),
        refusal(leo.change_circle(circle.id, "Us".into(), vec![anna_id]).await.unwrap_err()),
        refusal(leo.delete_calendar(surprises.id).await.unwrap_err()),
        refusal(leo.move_to_trash(cake.id).await.unwrap_err()),
        refusal(leo.save_contact(&baker).await.unwrap_err()),
        refusal(leo.remove_contact(baker.id).await.unwrap_err()),
        // Nothing gets into it from outside either.
        refusal(leo.share_calendar(own_calendar(&leo).await, of).await.unwrap_err()),
    ];
    assert_eq!(nowhere, [ProblemCode::NotFound; 15], "{nowhere:?}");
    // An id that does not exist gets the same answers.
    let unknown = Audience::Circle(Uuid::now_v7());
    assert_eq!(refusal(leo.files(unknown, None, 0).await.unwrap_err()), ProblemCode::NotFound);

    // The day after the party everybody may see it, and then it moves back.
    let shown = anna.share_calendar(surprises.id, Audience::Home).await.unwrap();
    assert_eq!(shown.audience, Audience::Home);
    assert_eq!(leo.event(party.id).await.unwrap().details.title, "Party for Leo");
    emil.share_calendar(surprises.id, of).await.unwrap();
    assert!(!sees_calendar(&leo, surprises.id).await && sees_calendar(&anna, surprises.id).await);
    // What Emil keeps for themselves again is gone for Anna.
    emil.share_calendar(surprises.id, Audience::Private).await.unwrap();
    assert!(!sees_calendar(&anna, surprises.id).await && sees_calendar(&emil, surprises.id).await);
    assert_eq!(refusal(anna.event(party.id).await.unwrap_err()), ProblemCode::NotFound);
}

async fn own_calendar(session: &Session) -> Uuid {
    session.add_calendar(&calendar("Own", Audience::Private)).await.unwrap().id
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_leaves_a_group_sees_nothing_of_it_at_once() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (emil_id, anna_id, leo_id) = (person(&emil).await, person(&anna).await, person(&leo).await);

    let Circle { id, name, .. } = emil.choose_people(Some("Football".into()), vec![leo_id]).await.unwrap();
    assert_eq!(name.as_deref(), Some("Football"));
    let of = Audience::Circle(id);
    let matches = leo.add_calendar(&calendar("Matches", of)).await.unwrap();
    leo.add_event(&event(matches.id, "Final")).await.unwrap();
    let plan = upload(&leo, of, "plan.txt", b"Four four two").await;
    let spot = NewPlace {
        name: "Football field".into(),
        address: "Harbour Park".into(),
        latitude: 55.7,
        longitude: 12.6,
        icon: None,
        country: None,
    };
    leo.save_place(&SavePlace { audience: of, place: spot }).await.unwrap();
    assert_eq!(emil.saved_places().await.unwrap().len(), 1);
    assert_eq!(anna.saved_places().await.unwrap().len(), 0);
    let before = anna.tree(None).await.unwrap();

    // Anna joins, and hears of it.
    let mut to_anna = Box::pin(anna.changes());
    quiet(&mut to_anna).await;
    let everyone = vec![emil_id, leo_id, anna_id];
    assert_eq!(leo.change_circle(id, "Football club".into(), everyone).await.unwrap().people.len(), 3);
    let heard = hears_something(&mut to_anna, Duration::from_secs(5)).await;
    assert_eq!(heard, Some(Changed::EVERYTHING), "all of it is new to Anna");
    assert!(sees_calendar(&anna, matches.id).await);
    assert_eq!(anna.saved_places().await.unwrap().len(), 1);
    let joined = anna.tree(Some(&before.cursor)).await.unwrap();
    assert!(joined.items.iter().any(|file| file.id == plan.id), "a copy of the files gets all of the group's");
    assert_eq!(joined.spaces.iter().find(|one| one.space == of).unwrap().name, "Football club");

    // Emil leaves. Nothing of it is left for them, and the hub's owner has no other way in.
    let mut to_emil = Box::pin(emil.changes());
    quiet(&mut to_emil).await;
    let left = emil.change_circle(id, "Football club".into(), vec![anna_id, leo_id]).await.unwrap();
    assert_eq!(left.people.len(), 2);
    assert_eq!(hears_something(&mut to_emil, Duration::from_secs(5)).await, Some(Changed::EVERYTHING));
    assert!(!sees_calendar(&emil, matches.id).await);
    assert_eq!(emil.circles().await.unwrap(), []);
    assert_eq!(refusal(emil.file(plan.id).await.unwrap_err()), ProblemCode::NotFound);
    let back = ChangeFile::default();
    assert_eq!(refusal(emil.change_file(plan.id, &back).await.unwrap_err()), ProblemCode::NotFound);
    let again = emil.change_circle(id, "Football club".into(), vec![emil_id, anna_id, leo_id]).await;
    assert_eq!(refusal(again.unwrap_err()), ProblemCode::NotFound);
    assert!(sees_calendar(&leo, matches.id).await);

    // It is all still there after the hub has started again.
    let _hub = hub.restart().await;
    assert!(sees_calendar(&leo, matches.id).await && !sees_calendar(&emil, matches.id).await);
    assert_eq!(anna.circles().await.unwrap()[0].people.len(), 2);
}

async fn is_told(session: &Session, title: &str) {
    let is_told =
        || async { session.ai().notifications().await.unwrap().iter().any(|told| told.title == title).then_some(()) };
    until(title, is_told).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_group_can_be_restored() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (anna_id, leo_id) = (person(&anna).await, person(&leo).await);
    let Circle { id, .. } = emil.choose_people(Some("Boat".into()), vec![anna_id]).await.unwrap();
    let of = Audience::Circle(id);
    is_told(&anna, "Emil Müller added you to the group “Boat”").await;
    let trips = anna.add_calendar(&calendar("Trips", of)).await.unwrap();
    let map = upload(&emil, of, "map.txt", b"Past the lighthouse, then left").await;

    let unnamed = emil.choose_people(None, vec![anna_id]).await.unwrap();
    assert_eq!(refusal(emil.delete_circle(unnamed.id).await.unwrap_err()), ProblemCode::Refused);
    assert_eq!(refusal(leo.delete_circle(id).await.unwrap_err()), ProblemCode::NotFound);

    // It is gone for both of them at once, and their search does not find it either.
    anna.delete_circle(id).await.unwrap();
    is_told(&emil, "Anna deleted the group “Boat”").await;
    for session in [&emil, &anna] {
        assert!(session.circles().await.unwrap().iter().all(|circle| circle.id != id));
        assert!(!sees_calendar(session, trips.id).await);
        assert_eq!(refusal(session.file(map.id).await.unwrap_err()), ProblemCode::NotFound);
        assert_eq!(finds(session, "lighthouse").await, [] as [&str; 0]);
    }
    let name = emil.choose_people(Some("Boat".into()), vec![leo_id]).await.unwrap();

    // Only those who were in it know of it, also after the hub has started again.
    let hub = hub.restart().await;
    assert_eq!(leo.deleted_circles().await.unwrap(), []);
    assert_eq!(refusal(leo.restore_circle(id).await.unwrap_err()), ProblemCode::NotFound);
    let deleted = emil.deleted_circles().await.unwrap();
    assert_eq!((deleted.len(), deleted[0].circle.id, deleted[0].by), (1, id, anna_id));

    // Nobody would know which of two with the same name is which.
    assert_eq!(refusal(emil.restore_circle(id).await.unwrap_err()), ProblemCode::Refused);
    emil.change_circle(name.id, "Canoe".into(), name.people).await.unwrap();
    emil.restore_circle(id).await.unwrap();
    assert_eq!(emil.deleted_circles().await.unwrap(), []);
    assert!(sees_calendar(&anna, trips.id).await);
    assert_eq!(anna.file(map.id).await.unwrap().name, "map.txt");
    drop(hub);
}

fn chosen(groups: &[Uuid], people: &[Uuid]) -> Chosen {
    Chosen { groups: groups.iter().copied().collect(), people: people.iter().copied().collect() }
}

#[tokio::test(flavor = "multi_thread")]
async fn groups_and_people_share_something_together() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let ida = emil.add_person("Ida").await.unwrap();
    let link: HubLink = emil.invite(ida.id, false).await.unwrap().link.parse().unwrap();
    let ida = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("ida", "Ida", "red kites")).await.unwrap();
    let [emil_id, anna_id, leo_id, ida_id] =
        [person(&emil).await, person(&anna).await, person(&leo).await, person(&ida).await];
    let football = emil.choose_people(Some("Football".into()), vec![leo_id]).await.unwrap().id;
    let parents = emil.choose_people(Some("Parents".into()), vec![anna_id]).await.unwrap().id;

    // Emil is in the group already, and so is Leo.
    let together = emil.choose(chosen(&[football], &[emil_id, leo_id, anna_id])).await.unwrap();
    let everyone = |mut people: Vec<Uuid>| {
        people.sort();
        people
    };
    assert_eq!((together.name.as_ref(), &together.groups, &together.besides), (None, &vec![football], &vec![anna_id]));
    assert_eq!(together.people, everyone(vec![emil_id, leo_id, anna_id]));
    assert_eq!(leo.choose(chosen(&[football], &[anna_id])).await.unwrap().id, together.id, "there is only one of it");
    assert_eq!(emil.choose(chosen(&[football], &[leo_id])).await.unwrap().id, football, "this is only the group");
    let people = emil.choose_people(None, vec![anna_id, leo_id]).await.unwrap();
    assert_ne!(people.id, together.id, "these stay the same whoever joins the group");

    // Anna sees who is in it, and does not learn that they are a group.
    let of_anna = anna.circles().await.unwrap();
    let as_anna = of_anna.iter().find(|circle| circle.id == together.id).unwrap();
    assert_eq!((&as_anna.people, as_anna.groups.len(), as_anna.besides.len()), (&together.people, 0, 0));
    assert!(as_anna.can_grow && !together.can_grow, "somebody can come in whom Anna has no say about");
    assert!(!serde_json::to_string(&of_anna).unwrap().contains(&football.to_string()));
    assert_eq!(refusal(anna.choose(chosen(&[football], &[])).await.unwrap_err()), ProblemCode::NotFound);

    let of = Audience::Circle(together.id);
    let songs = upload(&emil, of, "songs.txt", "Olé olé olé".as_bytes()).await;
    assert_eq!(anna.file(songs.id).await.unwrap().space, of);
    assert_eq!(leo.file(songs.id).await.unwrap().space, of);
    assert_eq!(refusal(ida.file(songs.id).await.unwrap_err()), ProblemCode::NotFound);

    // Whoever comes into the group sees it from then on, and hears of it.
    let mut to_ida = Box::pin(ida.changes());
    quiet(&mut to_ida).await;
    leo.change_circle(football, "Football".into(), vec![emil_id, leo_id, ida_id]).await.unwrap();
    assert_eq!(hears_something(&mut to_ida, Duration::from_secs(5)).await, Some(Changed::EVERYTHING));
    assert_eq!(ida.file(songs.id).await.unwrap().space, of);
    assert_eq!(now_of(&anna, together.id).await.people.len(), 4);
    // Whoever leaves does not, unless they are in it in another way.
    leo.change_circle(football, "Football".into(), vec![leo_id, anna_id]).await.unwrap();
    assert_eq!(refusal(ida.file(songs.id).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(emil.file(songs.id).await.unwrap_err()), ProblemCode::NotFound);
    let as_leo = now_of(&leo, together.id).await;
    assert_eq!((as_leo.groups, as_leo.besides), (vec![football], vec![anna_id]), "Anna was chosen herself, too");
    leo.change_circle(football, "Football".into(), vec![leo_id, emil_id]).await.unwrap();
    assert_eq!(anna.file(songs.id).await.unwrap().space, of);

    // Two groups at once.
    let both = emil.choose(chosen(&[football, parents], &[])).await.unwrap();
    assert_eq!((both.groups.len(), both.besides.len()), (2, 0));
    let as_anna = now_of(&anna, both.id).await;
    assert_eq!((as_anna.groups, as_anna.besides), (vec![parents], everyone(vec![emil_id, leo_id])));

    // Nobody loses what was shared with others when somebody deletes the group, also after it is gone for good.
    leo.delete_circle(football).await.unwrap();
    assert!(now_of(&emil, together.id).await.groups.is_empty());
    assert!(!now_of(&anna, together.id).await.can_grow);
    assert_eq!(leo.file(songs.id).await.unwrap().space, of);
    let hub = hub.restart().await;
    assert_eq!(leo.file(songs.id).await.unwrap().space, of);
    let mut circles = connect(&role(hub.folder.path(), "circles", "hub_circles")).await;
    let long_ago = sqlx::query("update circles set deleted_at = now() - interval '31 days' where id = $1");
    long_ago.bind(football).execute(&mut circles).await.unwrap();
    let _hub = hub.restart().await;
    let is_gone = || async { leo.deleted_circles().await.unwrap().is_empty().then_some(()) };
    until("the group to be gone", is_gone).await;
    assert_eq!(now_of(&leo, together.id).await.people, everyone(vec![emil_id, leo_id, anna_id]));
    assert_eq!(leo.file(songs.id).await.unwrap().space, of);
}

async fn now_of(session: &Session, id: Uuid) -> Circle {
    session.circles().await.unwrap().into_iter().find(|circle| circle.id == id).unwrap()
}

fn picture(color: [u8; 3]) -> Vec<u8> {
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbImage::from_pixel(64, 48, image::Rgb(color)).write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

#[tokio::test(flavor = "multi_thread")]
async fn whatever_is_shared_can_change_who_sees_it() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let circle = emil.choose_people(None, vec![person(&anna).await]).await.unwrap().id;
    let of = Audience::Circle(circle);

    let surprises = emil.add_calendar(&calendar("Surprises", Audience::Home)).await.unwrap().id.to_string();
    let sharing = leo.sharing(CALENDARS, &surprises).await.unwrap();
    assert_eq!((sharing.name.as_str(), sharing.audience, sharing.can_move), ("Surprises", Audience::Home, true));
    emil.show_to(CALENDARS, &surprises, of).await.unwrap();
    assert_eq!(anna.sharing(CALENDARS, &surprises).await.unwrap().audience, of);
    assert_eq!(refusal(leo.sharing(CALENDARS, &surprises).await.unwrap_err()), ProblemCode::NotFound);
    let back = leo.show_to(CALENDARS, &surprises, Audience::Home).await;
    assert_eq!(refusal(back.unwrap_err()), ProblemCode::NotFound, "nobody gets in by asking");

    // A folder takes everything in it along, and goes back to where it was.
    let folder = |space, parent, name: &str| NewFolder { space, parent, name: name.into(), keep_out_of_photos: false };
    let plans = emil.create_folder(&folder(Audience::Home, None, "Plans")).await.unwrap();
    let party = emil.create_folder(&folder(Audience::Home, Some(plans.id), "Party")).await.unwrap();
    let cake = upload(&emil, Audience::Home, "cake.txt", b"Three eggs").await;
    let into = Destination { space: Audience::Home, parent: Some(party.id) };
    emil.change_file(cake.id, &ChangeFile { move_to: Some(into), ..ChangeFile::default() }).await.unwrap();
    let item = party.id.to_string();
    emil.show_to(FILES, &item, of).await.unwrap();
    assert_eq!(anna.file(party.id).await.unwrap().parent, None);
    let inside = anna.file(cake.id).await.unwrap();
    assert_eq!((inside.space, inside.parent), (of, Some(party.id)));
    assert_eq!(&anna.content(cake.id, 0..5).await.unwrap()[..], b"Three");
    assert_eq!(refusal(leo.file(cake.id).await.unwrap_err()), ProblemCode::NotFound);
    anna.show_to(FILES, &item, Audience::Home).await.unwrap();
    assert_eq!(leo.file(party.id).await.unwrap().parent, Some(plans.id));
    assert_eq!(leo.file(cake.id).await.unwrap().parent, Some(party.id));
    // Anna can show it to more people, but not take it away from anyone.
    let hidden = anna.show_to(FILES, &item, of).await;
    assert_eq!(refusal(hidden.unwrap_err()), ProblemCode::Refused);
    assert_eq!(leo.file(cake.id).await.unwrap().space, Audience::Home);

    // An album takes its photos along, and they stay in it.
    let album = NewAlbum { space: Audience::Home, name: "Party".into() };
    let album = emil.create_album(&album).await.unwrap().id;
    let mut photos = vec![];
    for (name, color) in [("a.png", [200, 40, 40]), ("b.png", [40, 200, 40])] {
        let photo = upload(&emil, Audience::Home, name, &picture(color)).await;
        emil.add_to_album(album, photo.id).await.unwrap();
        photos.push(photo.id);
    }
    let of_everyone = NewAlbum { space: Audience::Home, name: "Spring".into() };
    let of_everyone = emil.create_album(&of_everyone).await.unwrap().id;
    emil.add_to_album(of_everyone, photos[0]).await.unwrap();
    emil.show_to(ALBUMS, &album.to_string(), of).await.unwrap();
    let seen = anna.album(album, 0).await.unwrap();
    assert_eq!((seen.len(), seen.iter().all(|photo| photo.space == of)), (2, true));
    assert_eq!(refusal(leo.album(album, 0).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(leo.file(photos[1]).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(leo.album(of_everyone, 0).await.unwrap().len(), 0, "nor is it in an album that they see");
    anna.show_to(ALBUMS, &album.to_string(), Audience::Home).await.unwrap();
    assert_eq!(leo.album(album, 0).await.unwrap().len(), 2);
    assert_eq!(leo.album(of_everyone, 0).await.unwrap()[0].id, photos[0], "it goes back to where it was");
    // With a photo of someone else in it, not even whoever made the album can hide it.
    let photo = upload(&leo, Audience::Home, "c.png", &picture([40, 40, 200])).await;
    leo.add_to_album(album, photo.id).await.unwrap();
    let hidden = emil.show_to(ALBUMS, &album.to_string(), Audience::Private).await;
    assert_eq!(refusal(hidden.unwrap_err()), ProblemCode::Refused);
    assert_eq!(leo.album(album, 0).await.unwrap().len(), 3);
}

/// Runs what a page or a person does on it.
async fn act(session: &Session, screen: Uuid, action: &str, with: serde_json::Value) -> Look {
    let doing = Doing { action: action.into(), with: serde_json::from_value(with).unwrap(), ..Doing::default() };
    session.screen(screen, &Touch { act: Some(doing), ..Touch::default() }).await.unwrap()
}

fn titles(look: &Look) -> Vec<&str> {
    let lists =
        look.parts.iter().filter_map(|part| if let Part::List { items, .. } = part { Some(items) } else { None });
    lists.flatten().map(|item| item.title.as_str()).collect()
}

/// What the assistant would have made for somebody.
const PRESENTS: &str = "
    create table presents (
        id uuid primary key references entities on delete cascade, person uuid references people, price numeric
    );
    create table shops (id int generated always as identity primary key, present uuid references presents, name text);";

const PAGE: &str = "
    const actions = {
        add: ({ name }) => {
            const [{ id }] = sql`insert into entities (kind, name) values ('present', ${name}) returning id`;
            sql`insert into presents (id, price) values (${id}, 5)`;
            sql`insert into shops (present, name) values (${id}, 'Toys')`;
        },
    };
    const view = () => [list(sql`select e.name, s.name as shop from presents p join entities e using (id)
        join shops s on s.present = p.id order by e.id`.map(p => ({ title: p.name, text: p.shop })))];";

#[tokio::test(flavor = "multi_thread")]
async fn a_page_moves_with_everything_in_it() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let circle = emil.choose_people(None, vec![person(&anna).await]).await.unwrap().id;
    let of = Audience::Circle(circle);
    let me = emil.me().await.unwrap();
    let page = Uuid::now_v7();
    let build = async |own: &mut PgConnection, page: Uuid, name: &str, code: &str| {
        let save = "insert into screens (screen, name, icon, about, code, made_by) values ($1, $2, 'gift', '', $3, $4)";
        sqlx::query(save).bind(page).bind(name).bind(code).bind(me.person.id).execute(own).await.unwrap();
    };
    let to_do = emil.screens().await.unwrap().into_iter().find(|screen| screen.name == "To-do").unwrap().id;
    let mut own = hub.private(me.user_id).await;
    hub.assists(Some(me.user_id), PRESENTS).await;
    build(&mut own, page, "Presents", PAGE).await;
    act(&emil, page, "add", json!({ "name": "Kite for Leo" })).await;
    let item = page.to_string();
    let sharing = emil.sharing(SCREENS, &item).await.unwrap();
    assert_eq!((sharing.name.as_str(), sharing.audience, sharing.can_move), ("Presents", Audience::Private, true));
    for other in [&anna, &leo] {
        assert_eq!(refusal(other.sharing(SCREENS, &item).await.unwrap_err()), ProblemCode::NotFound);
        let taken = other.show_to(SCREENS, &item, Audience::Home).await;
        assert_eq!(refusal(taken.unwrap_err()), ProblemCode::NotFound, "nobody gets in by asking");
    }

    // Both can go on with it, and Leo cannot tell that there is something.
    emil.show_to(SCREENS, &item, of).await.unwrap();
    assert_eq!(titles(&act(&anna, page, "add", json!({ "name": "Drum" })).await), ["Kite for Leo", "Drum"]);
    assert_eq!(titles(&emil.screen(page, &Touch::default()).await.unwrap()), ["Kite for Leo", "Drum"]);
    assert_eq!(refusal(leo.screen(page, &Touch::default()).await.unwrap_err()), ProblemCode::NotFound);
    assert!(leo.screens().await.unwrap().iter().all(|screen| screen.name != "Presents"));
    let left = "select to_regclass('presents') is null and to_regclass('shops') is null
        and not exists (select from screens where name = 'Presents') and not exists (select from entities where kind = 'present')";
    assert!(hub.finds::<bool>(Some(me.user_id), left).await, "nothing stays behind");
    assert_eq!(refusal(anna.show_to(SCREENS, &item, Audience::Private).await.unwrap_err()), ProblemCode::Refused);

    // Everyone sees it after the birthday, and only whoever made it can hide it again.
    anna.show_to(SCREENS, &item, Audience::Home).await.unwrap();
    assert_eq!(titles(&leo.screen(page, &Touch::default()).await.unwrap()), ["Kite for Leo", "Drum"]);
    assert_eq!(refusal(leo.show_to(SCREENS, &item, Audience::Private).await.unwrap_err()), ProblemCode::Refused);
    emil.show_to(SCREENS, &item, Audience::Private).await.unwrap();
    assert_eq!(titles(&emil.screen(page, &Touch::default()).await.unwrap()), ["Kite for Leo", "Drum"]);
    assert_eq!(refusal(anna.screen(page, &Touch::default()).await.unwrap_err()), ProblemCode::NotFound);

    // It stays if something else needs its data, or if it is in every home anyway.
    let other = Uuid::now_v7();
    build(
        &mut own,
        other,
        "Prices",
        "const view = () => [text(String(sql`select sum(price) as s from presents`[0].s))]",
    )
    .await;
    assert_eq!(refusal(emil.show_to(SCREENS, &item, of).await.unwrap_err()), ProblemCode::Refused);
    assert!(!emil.sharing(SCREENS, &to_do.to_string()).await.unwrap().can_move);
    assert_eq!(refusal(emil.show_to(SCREENS, &to_do.to_string(), of).await.unwrap_err()), ProblemCode::Refused);
    assert_eq!(titles(&emil.screen(page, &Touch::default()).await.unwrap()), ["Kite for Leo", "Drum"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_single_list_can_be_shared() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let circle = emil.choose_people(None, vec![person(&anna).await]).await.unwrap().id;
    let of = Audience::Circle(circle);
    let page = emil.screens().await.unwrap().into_iter().find(|screen| screen.name == "To-do").unwrap();
    let nothing = json!(null);
    let made = json!({ "name": "Party", "kind": "tasks", "starts": nothing, "ends": nothing });
    let list = act(&emil, page.mine().unwrap(), "create", made).await.state["list"].as_str().unwrap().to_owned();
    act(&emil, page.mine().unwrap(), "add", json!({ "list": list, "name": "Order the cake" })).await;
    let sharing = emil.sharing(THINGS, &list).await.unwrap();
    assert_eq!((sharing.name.as_str(), sharing.audience, sharing.can_move), ("Party", Audience::Private, true));
    assert!(sharing.ways.is_empty() && sharing.why_not.is_some(), "{sharing:?}");
    assert_eq!(refusal(anna.sharing(THINGS, &list).await.unwrap_err()), ProblemCode::NotFound);

    // The others get a page for it, with nothing else on it.
    emil.show_to(THINGS, &list, of).await.unwrap();
    let theirs = async |session: &Session| {
        let to_do: Vec<_> = session.screens().await.unwrap().into_iter().filter(|it| it.name == "To-do").collect();
        assert_eq!(to_do.len(), 1, "it is one place, whoever sees what");
        to_do[0].all().find(|one| one.audience == of).map(|one| one.id)
    };
    let shared = theirs(&anna).await.unwrap();
    assert_eq!(theirs(&emil).await, Some(shared));
    assert_eq!(theirs(&leo).await, None);
    let open = Touch { state: serde_json::from_value(json!({ "list": list })).unwrap(), ..Touch::default() };
    assert_eq!(titles(&anna.screen(shared, &open).await.unwrap()), ["Order the cake"]);
    let first = anna.screen(shared, &Touch::default()).await.unwrap();
    assert_eq!(titles(&first), ["Order the cake"], "the only list is open right away");
    // Their own page has everything, and says who else sees it.
    let all = emil.screen(page.mine().unwrap(), &Touch::default()).await.unwrap();
    assert!(titles(&all).contains(&"Party") && format!("{all:?}").contains("You and Anna"), "{all:?}");

    // Leo cannot find it, and Anna cannot take it away from Emil.
    assert_eq!(refusal(leo.sharing(THINGS, &list).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(anna.show_to(THINGS, &list, Audience::Private).await.unwrap_err()), ProblemCode::Refused);
    anna.show_to(THINGS, &list, Audience::Home).await.unwrap();
    assert_eq!(titles(&leo.screen(page.id, &open).await.unwrap()), ["Order the cake"]);
    emil.show_to(THINGS, &list, Audience::Private).await.unwrap();
    assert_eq!(titles(&emil.screen(page.mine().unwrap(), &open).await.unwrap()), ["Order the cake"]);
    assert_eq!(refusal(leo.sharing(THINGS, &list).await.unwrap_err()), ProblemCode::NotFound);

    // People and calendars have their own ways.
    let anna = person(&anna).await.to_string();
    assert_eq!(refusal(emil.sharing(THINGS, &anna).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(emil.show_to(THINGS, &anna, of).await.unwrap_err()), ProblemCode::NotFound);
}

#[tokio::test(flavor = "multi_thread")]
async fn it_says_beforehand_what_it_would_refuse() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let [annas, leos] = [person(&anna).await, person(&leo).await];
    let both = Audience::Circle(emil.choose_people(None, vec![annas]).await.unwrap().id);
    let all_three = Audience::Circle(anna.choose_people(None, vec![person(&emil).await, leos]).await.unwrap().id);
    let without_emil = Audience::Circle(anna.choose_people(None, vec![leos]).await.unwrap().id);

    let folder = NewFolder { space: both, parent: None, name: "Party".into(), keep_out_of_photos: false };
    let folder = emil.create_folder(&folder).await.unwrap().id;
    let cake = upload(&emil, both, "cake.txt", b"Three eggs").await.id;
    let into = Destination { space: both, parent: Some(folder) };
    emil.change_file(cake, &ChangeFile { move_to: Some(into), ..ChangeFile::default() }).await.unwrap();
    let album = emil.create_album(&NewAlbum { space: both, name: "Cakes".into() }).await.unwrap().id;
    let photo = upload(&emil, both, "cake.png", &picture([200, 40, 40])).await.id;
    emil.add_to_album(album, photo).await.unwrap();
    let baker = Contact { audience: both, name: "Baker Olsen".into(), ..Contact::new() };
    emil.save_contact(&baker).await.unwrap();
    let page = SaveWikiPage {
        of: both,
        id: None,
        folder: "Leo".into(),
        name: "What Leo wants".into(),
        about: "Ideas for presents".into(),
        always: false,
        applies_to: None,
        private: false,
        text: "A kite.".into(),
        version: 0,
        shown: vec![],
        sources: vec![],
    };
    let page = emil.save_wiki_page(&page).await.unwrap().page.card.id;

    for (area, item) in [(FILES, folder), (ALBUMS, album), (CONTACTS, baker.id), (WIKI, page)] {
        let item = item.to_string();
        let own = emil.sharing(area, &item).await.unwrap();
        assert_eq!((own.can_move, own.why_stays), (true, None), "{area}: Emil added it");
        let sharing = anna.sharing(area, &item).await.unwrap();
        let why = sharing.why_stays.unwrap_or_else(|| panic!("{area}: Anna did not add it"));
        assert!(sharing.can_move, "{area}: Leo could see it as well");
        for fewer in [Audience::Private, without_emil] {
            match anna.show_to(area, &item, fewer).await.unwrap_err() {
                Error::Refused(problem) => assert_eq!((problem.code, &problem.title), (ProblemCode::Refused, &why)),
                other => panic!("{area}: {other:?}"),
            }
        }
        // With more people, nobody loses it.
        anna.show_to(area, &item, all_three).await.unwrap_or_else(|error| panic!("{area}: {error:?}"));
        assert_eq!(leo.sharing(area, &item).await.unwrap().audience, all_three);
        anna.show_to(area, &item, Audience::Home).await.unwrap();
        let sharing = anna.sharing(area, &item).await.unwrap();
        assert!(!sharing.can_move && sharing.why_stays.is_some(), "{area}: everyone sees it already");
        emil.show_to(area, &item, Audience::Private).await.unwrap();
        assert_eq!(emil.sharing(area, &item).await.unwrap().why_stays, None, "{area}: there is nobody to hide it from");
    }
}
