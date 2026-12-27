//! The calendar, from the app to the databases and back.

mod common;

use std::sync::Arc;

use axum::{
    Router,
    http::{HeaderMap, StatusCode},
    response::Redirect,
    routing::get,
};
use common::{TestHub, family, owner, refusal};
use hub_client::protocol::{Audience, Location, NewPlace, SavePlace, ShowPlace, ShownIn};
use hub_client::{
    Error, Session,
    protocol::{
        ProblemCode,
        calendar::*,
        screens::{Doing, Touch},
        search::Named,
    },
};
use jiff::civil::{Date, date};
use parking_lot::Mutex;
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

const HOME: &str = "Europe/Copenhagen";

fn calendar(name: &str, audience: Audience, content: CalendarContent) -> NewCalendar {
    let details = CalendarDetails {
        name: name.into(),
        description: String::new(),
        color: "#3F7AE0".into(),
        icon: None,
        people: vec![],
        content,
    };
    NewCalendar { audience, details }
}

fn days(first: Date, last: Date) -> When {
    When::Days { first, last }
}

fn times(day: Date, from: i8, to: i8) -> When {
    When::Times { start: day.at(from, 0, 0, 0), end: day.at(to, 0, 0, 0), time_zone: HOME.into(), end_time_zone: None }
}

fn weekly(rule: &str) -> Option<Repeat> {
    Some(Repeat::Rule { rule: rule.into() })
}

fn event(calendar: Uuid, title: &str, when: When, repeat: Option<Repeat>) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when,
        repeat,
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

async fn agenda(session: &Session, from: Date, to: Date, calendars: &[Uuid]) -> Vec<Occurrence> {
    let request = AgendaRequest { from, to, time_zone: HOME.into(), calendars: calendars.to_vec() };
    let agenda = session.agenda(&request).await.unwrap();
    // The night sky depends on where the home is, which nobody has said here.
    let problems: Vec<_> = agenda.problems.iter().filter(|it| !it.reason.contains("location isn't set")).collect();
    assert!(problems.is_empty(), "{problems:?}");
    agenda.occurrences
}

/// What is on, as `Swimming 05-04T16`.
fn list(occurrences: &[Occurrence]) -> Vec<String> {
    occurrences.iter().map(|o| format!("{} {}", o.title, o.when.start().strftime("%m-%dT%H"))).collect()
}

async fn named(session: &Session, name: &str) -> Calendar {
    let calendars = session.calendars().await.unwrap();
    calendars.into_iter().find(|calendar| calendar.details.name == name).unwrap()
}

#[tokio::test]
async fn one_occurrence_later_ones_or_all() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let family = named(&emil, "Family").await.id;
    let may = async |emil: &Session| list(&agenda(emil, date(2027, 5, 1), date(2027, 6, 1), &[family]).await);

    // Tuesdays, over the end of the month.
    let swim = event(family, "Swimming", times(date(2027, 5, 4), 16, 17), weekly("FREQ=WEEKLY;BYDAY=TU"));
    let swim = emil.add_event(&swim).await.unwrap();
    assert_eq!(swim.repeats.as_deref(), Some("Every Tuesday"));
    assert_eq!(may(&emil).await, ["Swimming 05-04T16", "Swimming 05-11T16", "Swimming 05-18T16", "Swimming 05-25T16"]);
    let shown = agenda(&emil, date(2027, 5, 1), date(2027, 5, 5), &[]).await;
    assert_eq!(shown.iter().find(|o| o.title == "Swimming").unwrap().starts_at.to_string(), "2027-05-04T14:00:00Z");

    // Only the 11th moves to Wednesday.
    let moved = event(family, "Swimming with Anna", times(date(2027, 5, 12), 10, 11), None);
    let original = Some(date(2027, 5, 11).at(16, 0, 0, 0));
    let edit = EditEvent {
        version: swim.version,
        scope: Scope::This,
        original,
        undo: None,
        details: moved,
        attachments: Default::default(),
    };
    let moved = emil.change_event(swim.id, &edit).await.unwrap();
    assert_eq!(moved.series.unwrap().event, swim.id);
    let expected = ["Swimming 05-04T16", "Swimming with Anna 05-12T10", "Swimming 05-18T16", "Swimming 05-25T16"];
    assert_eq!(may(&emil).await, expected);

    // From the 18th on it starts at 17.
    let swim = emil.event(swim.id).await.unwrap();
    let original = Some(date(2027, 5, 18).at(16, 0, 0, 0));
    let later = EventDetails { when: times(date(2027, 5, 18), 17, 18), ..swim.details.clone() };
    let edit = EditEvent {
        version: swim.version,
        scope: Scope::ThisAndLater,
        original,
        undo: None,
        details: later,
        attachments: Default::default(),
    };
    let later = emil.change_event(swim.id, &edit).await.unwrap();
    assert_ne!(later.id, swim.id);
    let expected = ["Swimming 05-04T16", "Swimming with Anna 05-12T10", "Swimming 05-18T17", "Swimming 05-25T17"];
    assert_eq!(may(&emil).await, expected);

    // An edit that did not know about the last one is refused.
    let edit = EditEvent {
        version: 0,
        scope: Scope::All,
        original: None,
        undo: None,
        details: swim.details.clone(),
        attachments: Default::default(),
    };
    assert_eq!(refusal(emil.change_event(swim.id, &edit).await.unwrap_err()), ProblemCode::Conflict);

    // Deleting one, then the rest.
    let original = Some(date(2027, 5, 25).at(17, 0, 0, 0));
    emil.delete_event(later.id, &DeleteEvent { scope: Scope::This, original, undo: None }).await.unwrap();
    assert_eq!(may(&emil).await.len(), 3);
    assert_eq!(list(&agenda(&emil, date(2027, 6, 1), date(2027, 6, 3), &[family]).await), ["Swimming 06-01T17"]);
    emil.delete_event(later.id, &DeleteEvent { scope: Scope::All, original: None, undo: None }).await.unwrap();
    emil.delete_event(swim.id, &DeleteEvent { scope: Scope::All, original: None, undo: None }).await.unwrap();
    assert_eq!(may(&emil).await, Vec::<String>::new());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn private_stays_private() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let family = named(&emil, "Family").await.id;
    let private = named(&emil, "Personal").await;
    assert_eq!(private.audience, Audience::Private);
    let (from, to) = (date(2027, 3, 1), date(2027, 4, 1));

    let surprise = event(private.id, "Buy the surprise", times(date(2027, 3, 8), 12, 13), weekly("FREQ=WEEKLY"));
    let surprise = emil.add_event(&surprise).await.unwrap();
    assert_eq!(agenda(&emil, from, to, &[]).await.iter().filter(|o| o.title == "Buy the surprise").count(), 4);

    // Every way Anna could try, by looking around and by knowing the ids.
    assert!(anna.calendars().await.unwrap().iter().all(|calendar| calendar.id != private.id));
    assert!(agenda(&anna, from, to, &[]).await.iter().all(|o| o.title != "Buy the surprise"));
    assert!(agenda(&anna, from, to, &[private.id]).await.is_empty());
    assert_eq!(anna.search_events("surprise").await.unwrap(), []);
    assert_eq!(refusal(anna.event(surprise.id).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(anna.export_events(private.id).await.unwrap_err()), ProblemCode::NotFound);
    let all = DeleteEvent { scope: Scope::All, original: None, undo: None };
    assert_eq!(refusal(anna.delete_event(surprise.id, &all).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(anna.delete_calendar(private.id).await.unwrap_err()), ProblemCode::NotFound);
    let sneaky = event(private.id, "Hello", days(from, from), None);
    assert_eq!(refusal(anna.add_event(&sneaky).await.unwrap_err()), ProblemCode::NotFound);
    let content = CalendarContent::Combined { calendars: vec![private.id, family] };
    let combined = anna.add_calendar(&calendar("All of it", Audience::Home, content)).await;
    if let Ok(combined) = combined {
        let request = AgendaRequest { from, to, time_zone: HOME.into(), calendars: vec![combined.id] };
        let agenda = anna.agenda(&request).await.unwrap();
        assert!(agenda.occurrences.iter().all(|o| o.title != "Buy the surprise"));
    }
    // Nor does the shared database, which the AI of the family works in, know anything about it.
    let mut home = hub.home().await;
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM entities WHERE id = ANY($1)")
        .bind([surprise.id, private.id])
        .fetch_one(&mut home)
        .await
        .unwrap();
    assert_eq!(known, 0);

    // After the party it moves to the family calendar, with an occurrence that was changed.
    let original = Some(date(2027, 3, 15).at(12, 0, 0, 0));
    let when = times(date(2027, 3, 15), 12, 13);
    let details = EventDetails { title: "Collect the surprise".into(), when, ..surprise.details.clone() };
    let edit = EditEvent {
        version: surprise.version,
        scope: Scope::This,
        original,
        undo: None,
        details,
        attachments: Default::default(),
    };
    emil.change_event(surprise.id, &edit).await.unwrap();
    let surprise = emil.event(surprise.id).await.unwrap();
    let move_to = async |event: &Event, calendar| {
        let details = EventDetails { calendar, ..event.details.clone() };
        let edit = EditEvent {
            version: event.version,
            scope: Scope::All,
            original: None,
            undo: None,
            details,
            attachments: Default::default(),
        };
        emil.change_event(event.id, &edit).await.unwrap()
    };
    let shared = move_to(&surprise, family).await;
    let expected = [
        "Buy the surprise 03-08T12",
        "Collect the surprise 03-15T12",
        "Buy the surprise 03-22T12",
        "Buy the surprise 03-29T12",
    ];
    assert_eq!(list(&agenda(&anna, from, to, &[family]).await), expected);
    assert_eq!(agenda(&emil, from, to, &[private.id]).await, []);

    // And back. Then nobody else finds it among the last changes either.
    let mut noted = async || -> i64 {
        let query = "select count(*) from hub.changes where concat(was, became) like '%surprise%'";
        sqlx::query_scalar(query).fetch_one(&mut home).await.unwrap()
    };
    assert_ne!(noted().await, 0);
    move_to(&shared, private.id).await;
    assert_eq!(noted().await, 0);
    assert_eq!(agenda(&anna, from, to, &[family]).await, []);
    assert_eq!(list(&agenda(&emil, from, to, &[private.id]).await), expected);
    home.close().await.unwrap();
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn calendars_that_fill_themselves() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let family = named(&emil, "Family").await.id;
    let birthdays = named(&anna, "Birthdays").await.id;

    // A birthday is on the calendar the moment somebody knows it.
    let me = anna.me().await.unwrap().person.id;
    emil.set_birthday(me, Some(date(1990, 2, 28))).await.unwrap();
    let shown = agenda(&emil, date(2027, 2, 1), date(2027, 3, 1), &[birthdays]).await;
    assert_eq!(shown.len(), 1);
    assert!(shown[0].title.contains("Anna") && shown[0].title.contains("37"), "{}", shown[0].title);
    assert_eq!(shown[0].event, Some(me));

    // Anything else with a date can do the same, once the AI has made a view of it.
    let mut home = hub.home().await;
    let plants = "CREATE TABLE plants (id uuid PRIMARY KEY DEFAULT uuidv7(), name text, water_on date);
        INSERT INTO plants (name, water_on) VALUES ('Fern', '2027-02-03');
        CREATE VIEW calendar_plants AS SELECT id, 'Water the ' || name AS title, water_on AS day FROM plants";
    sqlx::raw_sql(plants).execute(&mut home).await.unwrap();
    let content = CalendarContent::Live { view: "calendar_plants".into() };
    let plants = emil.add_calendar(&calendar("Plants", Audience::Home, content)).await.unwrap().id;
    let shown = agenda(&anna, date(2027, 2, 1), date(2027, 3, 1), &[plants]).await;
    assert_eq!(list(&shown), ["Water the Fern 02-03T00"]);

    // Holidays and special days. The ones where the family lives are there from the beginning.
    let ours = named(&anna, "Holidays").await.id;
    let easter = async || agenda(&anna, date(2027, 3, 1), date(2027, 4, 1), &[ours]).await.len();
    assert_eq!(easter().await, 0, "nobody knows where that is yet");
    let place = serde_json::json!({ "address": "Copenhagen", "latitude": 55.7, "longitude": 12.6, "country": "DK" });
    emil.set_location(&serde_json::from_value(place).unwrap()).await.unwrap();
    assert_eq!(easter().await, 4);
    let content = CalendarContent::Holidays { country: Some("DK".into()), region: None, kind: None };
    let holidays = emil.add_calendar(&calendar("Holidays", Audience::Home, content)).await.unwrap().id;
    let shown = agenda(&emil, date(2027, 3, 1), date(2027, 4, 1), &[holidays]).await;
    assert_eq!(
        shown.iter().map(|o| o.when.start().date()).collect::<Vec<_>>(),
        [25, 26, 28, 29].map(|d| date(2027, 3, d))
    );
    // Those of another country have names that people here can read, and say when they are not certain.
    let content = |kind: Option<&str>| CalendarContent::Holidays {
        country: Some("AE".into()),
        region: None,
        kind: kind.map(Into::into),
    };
    let emirates = emil.add_calendar(&calendar("Dubai", Audience::Home, content(None))).await.unwrap().id;
    let shown = agenda(&emil, date(2031, 1, 1), date(2032, 1, 1), &[emirates]).await;
    let eid = shown.iter().find(|o| o.title == "Eid al-Fitr").unwrap();
    assert!(eid.location.contains("عيد الفطر · May be a day off"), "{}", eid.location);
    assert!(emil.add_calendar(&calendar("Flags", Audience::Home, content(Some("flag-days")))).await.is_err());

    let content = CalendarContent::SpecialDays { days: vec!["full-moon".into(), "easter-sunday".into()] };
    let sky = emil.add_calendar(&calendar("Sky", Audience::Private, content)).await.unwrap().id;
    let shown = agenda(&emil, date(2027, 3, 1), date(2027, 4, 1), &[sky]).await;
    assert_eq!(shown.iter().map(|o| o.when.start().date()).collect::<Vec<_>>(), [date(2027, 3, 22), date(2027, 3, 28)]);
    assert!(shown[0].moment.is_some());

    // All of it in one, without showing anything twice, also if it contains itself.
    let content = CalendarContent::Combined { calendars: vec![holidays, sky, plants, holidays] };
    let all = emil.add_calendar(&calendar("Everything", Audience::Private, content)).await.unwrap();
    assert_eq!(agenda(&emil, date(2027, 3, 1), date(2027, 4, 1), &[all.id]).await.len(), 6);
    let mut details = all.details.clone();
    details.content = CalendarContent::Combined { calendars: vec![holidays, all.id] };
    if emil.change_calendar(all.id, &EditCalendar { version: all.version, details }).await.is_ok() {
        assert_eq!(agenda(&emil, date(2027, 3, 1), date(2027, 4, 1), &[all.id]).await.len(), 4);
    }

    // A view that is gone is reported, and the rest still works.
    sqlx::raw_sql("DROP VIEW calendar_plants").execute(&mut home).await.unwrap();
    let request =
        AgendaRequest { from: date(2027, 2, 1), to: date(2027, 3, 1), time_zone: HOME.into(), calendars: vec![] };
    let agenda = anna.agenda(&request).await.unwrap();
    assert_eq!(agenda.problems.iter().map(|problem| problem.calendar).collect::<Vec<_>>(), [plants]);
    assert!(agenda.occurrences.iter().any(|o| o.calendar == birthdays));

    // The catalogue, and an event two days before every Easter.
    let easter = emil.special_days().await.unwrap().into_iter().find(|day| day.id == "easter-sunday").unwrap();
    let mut rule = easter.rule;
    rule.shifts.push(Shift::Days { days: -2 });
    let repeat = Repeat::Days { days: rule, until: None };
    let bake = event(family, "Bake", days(date(2027, 1, 1), date(2027, 1, 1)), Some(repeat));
    emil.add_event(&bake).await.unwrap();
    let shown = list(&self::agenda(&emil, date(2027, 1, 1), date(2029, 1, 1), &[family]).await);
    assert_eq!(shown, ["Bake 03-26T00", "Bake 04-14T00"]);
    home.close().await.unwrap();
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn words_files_and_restore_points() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let family = named(&emil, "Family").await.id;
    let anna_id = anna.me().await.unwrap().person.id;

    let typed = ReadText {
        text: "Lunch with Anna every Friday at 1pm".into(),
        now: date(2027, 5, 3).at(9, 0, 0, 0),
        time_zone: HOME.into(),
        clock_24: true,
    };
    let draft = emil.read_event(&typed).await.unwrap();
    assert_eq!((draft.when.start(), &draft.people[..]), (date(2027, 5, 7).at(13, 0, 0, 0), &[anna_id][..]));
    let people = draft.people.iter().map(|&person| Participant { person, reply: Reply::Waiting }).collect();
    let lunch = EventDetails { people, ..event(family, &draft.title, draft.when, draft.repeat) };
    emil.add_event(&lunch).await.unwrap();
    assert_eq!(anna.search_events("LUNCH").await.unwrap().len(), 1);
    // The next one goes where the last one went.
    let again = ReadText { text: "Lunch with Anna tomorrow".into(), ..typed.clone() };
    assert_eq!(emil.read_event(&again).await.unwrap().calendar, Some(family));
    // What Emil keeps private says nothing about things with Anna, who would not see them.
    let personal = named(&emil, "Personal").await.id;
    emil.add_event(&event(personal, "Cinema", times(date(2027, 5, 3), 20, 22), None)).await.unwrap();
    let cinema = |text: &str| ReadText { text: text.into(), ..typed.clone() };
    assert_eq!(emil.read_event(&cinema("Cinema tomorrow at 20")).await.unwrap().calendar, Some(personal));
    assert_ne!(emil.read_event(&cinema("Cinema with Anna tomorrow at 20")).await.unwrap().calendar, Some(personal));

    // To a file and back into another calendar, twice.
    let (from, to) = (date(2027, 5, 1), date(2027, 6, 1));
    let before = list(&agenda(&emil, from, to, &[family]).await);
    assert_eq!(before.len(), 4);
    let file = emil.export_events(family).await.unwrap();
    assert!(file.contains("RRULE:FREQ=WEEKLY"), "{file}");
    let looked = emil.look_into_events(&file).await.unwrap();
    assert_eq!((looked.count, looked.events.len(), looked.skipped), (1, 1, 0));
    assert!(looked.events[0].repeat.is_some());
    assert!(emil.look_into_events("Hello").await.is_err());
    let copy = emil.add_calendar(&calendar("Copy", Audience::Private, CalendarContent::Events)).await.unwrap().id;
    for _ in 0..2 {
        let imported = emil.import_events(copy, &file).await.unwrap();
        assert_eq!((imported.events, imported.skipped.len()), (1, 0));
        assert_eq!(list(&agenda(&emil, from, to, &[copy]).await), before);
    }
    // What it has attached on the web comes along, and is attached once.
    let menu = "ATTACH;FILENAME=Menu.pdf:https://example.com/menu.pdf\r\nRRULE:";
    let other = emil.add_calendar(&calendar("Other", Audience::Private, CalendarContent::Events)).await.unwrap().id;
    for _ in 0..2 {
        emil.import_events(other, &file.replace("RRULE:", menu)).await.unwrap();
        let lunches = emil.search_events("Lunch").await.unwrap();
        let lunch = lunches.iter().find(|event| event.details.calendar == other).unwrap();
        let there = emil.attachments(&Named::thing(lunch.id)).await.unwrap().attachments;
        assert_eq!(there.iter().map(|one| one.what.name()).collect::<Vec<_>>(), ["Menu.pdf"]);
    }

    // Going back to a time before the calendar existed only means that it starts empty.
    let start = emil.restore_points().await.unwrap().into_iter().min_by_key(|point| point.created_at).unwrap();
    emil.go_back_to(start.id).await.unwrap();
    let family = named(&emil, "Family").await.id;
    assert_eq!(agenda(&emil, from, to, &[family]).await, []);
    emil.add_event(&event(family, "Fresh start", days(from, from), None)).await.unwrap();
    assert_eq!(list(&agenda(&anna, from, to, &[family]).await), ["Fresh start 05-01T00"]);
    hub.running.stop().await.unwrap();
}

/// A school that puts its calendar on the internet.
#[derive(Clone, Default)]
struct School {
    file: Arc<Mutex<String>>,
    asked: Arc<Mutex<Vec<bool>>>,
}

impl School {
    fn says(&self, events: &[(&str, &str, &str)]) {
        let events = events.iter().map(|(uid, title, day)| {
            format!("BEGIN:VEVENT\r\nUID:{uid}\r\nSUMMARY:{title}\r\nDTSTART;VALUE=DATE:{day}\r\nEND:VEVENT\r\n")
        });
        let events: String = events.collect();
        *self.file.lock() = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//School//EN\r\nX-WR-CALNAME:Hill School\r\n{events}END:VCALENDAR\r\n"
        );
    }

    async fn open(&self) -> String {
        let school = self.clone();
        let answer = async move |headers: HeaderMap| {
            let file = school.file.lock().clone();
            let tag = format!("\"{}\"", file.len());
            let same = headers.get("if-none-match").is_some_and(|known| known == tag.as_str());
            school.asked.lock().push(same);
            let status = if same { StatusCode::NOT_MODIFIED } else { StatusCode::OK };
            (status, [("etag", tag)], if same { String::new() } else { file })
        };
        let routes = Router::new()
            .route("/school.ics", get(answer))
            .route("/moved", get(async || Redirect::temporary("/school.ics")))
            .route("/page", get(async || "<html>Our calendar</html>"));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        format!("http://{address}")
    }
}

#[tokio::test]
async fn follows_a_calendar_of_somebody_else() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let school = School::default();
    school.says(&[("a", "Sports day", "20270504"), ("b", "Photos", "20270506")]);
    let address = school.open().await;
    let followed = |path: &str| CalendarContent::Followed { address: format!("{address}{path}") };
    let refused = async |path: &str| {
        let answer = emil.add_calendar(&calendar("", Audience::Home, followed(path))).await;
        match answer {
            Err(Error::Refused(problem)) => problem.title,
            other => panic!("{other:?}"),
        }
    };
    assert!(refused("/page").await.contains("no calendar at this address"));
    assert!(refused("/nothing").await.contains("no calendar at this address"));

    // Without a name it gets its own.
    let added = emil.add_calendar(&calendar("", Audience::Home, followed("/moved"))).await.unwrap();
    assert_eq!(added.details.name, "Hill School");
    let on = async || agenda(&emil, date(2027, 5, 1), date(2027, 6, 1), &[added.id]).await;
    let before = on().await;
    assert_eq!(list(&before), ["Sports day 05-04T00", "Photos 05-06T00"]);

    // Only the school changes it.
    let id = before[0].event.unwrap();
    let delete = DeleteEvent { scope: Scope::All, original: None, undo: None };
    assert_eq!(refusal(emil.delete_event(id, &delete).await.unwrap_err()), ProblemCode::BadRequest);
    assert!(emil.add_event(&event(added.id, "Party", days(date(2027, 5, 7), date(2027, 5, 7)), None)).await.is_err());

    // The hub looks again when it is time, and an event that moved is still the same one.
    school.says(&[("a", "Sports day", "20270511"), ("c", "Concert in the hall", "20270520")]);
    let calendars = hub.running.calendars();
    let due = "update followed_calendars set checked_at = now() - interval '2 hours'";
    sqlx::query(due).execute(&mut hub.home().await).await.unwrap();
    calendars.look_at_followed().await;
    let after = on().await;
    assert_eq!(list(&after), ["Sports day 05-11T00", "Concert in the hall 05-20T00"]);
    assert_eq!(after[0].event, Some(id));
    sqlx::query(due).execute(&mut hub.home().await).await.unwrap();
    calendars.look_at_followed().await;
    calendars.look_at_followed().await;
    assert_eq!(school.asked.lock()[1..], [false, true], "it asks for changes only, and not too often");

    // Whoever stops following can keep what is there.
    let details = CalendarDetails { content: CalendarContent::Events, ..added.details.clone() };
    emil.change_calendar(added.id, &EditCalendar { version: added.version, details }).await.unwrap();
    emil.delete_event(id, &delete).await.unwrap();
    assert_eq!(list(&on().await), ["Concert in the hall 05-20T00"]);
}

#[tokio::test]
async fn changes_can_be_taken_back() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let home = named(&emil, "Family").await.id;
    let may = async || list(&agenda(&emil, date(2027, 5, 1), date(2027, 6, 1), &[]).await);

    // A series with a changed occurrence and a guest.
    let person = emil.people().await.unwrap().remove(0).person.id;
    let guest = vec![Participant { person, reply: Reply::Yes }];
    let when = times(date(2027, 5, 4), 16, 17);
    let swim = EventDetails { people: guest.clone(), ..event(home, "Swimming", when, weekly("FREQ=WEEKLY;COUNT=3")) };
    let swim = emil.add_event(&swim).await.unwrap();
    let original = Some(date(2027, 5, 11).at(16, 0, 0, 0));
    let when = times(date(2027, 5, 12), 9, 10);
    let details = EventDetails { when, repeat: None, ..swim.details.clone() };
    let edit = EditEvent {
        version: swim.version,
        scope: Scope::This,
        original,
        undo: None,
        details,
        attachments: Default::default(),
    };
    emil.change_event(swim.id, &edit).await.unwrap();
    let before = may().await;
    assert_eq!(before, ["Swimming 05-04T16", "Swimming 05-12T09", "Swimming 05-18T16"]);

    for scope in [Scope::This, Scope::ThisAndLater, Scope::All] {
        let undo = Uuid::now_v7();
        let original = Some(date(2027, 5, 11).at(16, 0, 0, 0));
        emil.delete_event(swim.id, &DeleteEvent { scope, original, undo: Some(undo) }).await.unwrap();
        assert!(may().await.len() < before.len());
        // Only who did it can take it back, and only once.
        assert_eq!(refusal(anna.undo_event_change(undo).await.unwrap_err()), ProblemCode::NotFound);
        emil.undo_event_change(undo).await.unwrap();
        assert_eq!(may().await, before, "{scope:?}");
        assert_eq!(emil.event(swim.id).await.unwrap().details.people, guest);
        assert_eq!(refusal(emil.undo_event_change(undo).await.unwrap_err()), ProblemCode::NotFound);
    }

    // From the calendar of the family to a private one, and back.
    let personal = named(&emil, "Personal").await.id;
    let game = emil.add_event(&event(home, "Game", times(date(2027, 5, 20), 18, 20), None)).await.unwrap();
    let undo = Some(Uuid::now_v7());
    let details = EventDetails { calendar: personal, ..game.details.clone() };
    let edit = EditEvent {
        version: game.version,
        scope: Scope::All,
        original: None,
        undo,
        details,
        attachments: Default::default(),
    };
    let moved = emil.change_event(game.id, &edit).await.unwrap();
    assert!(anna.search_events("Game").await.unwrap().is_empty());
    emil.undo_event_change(undo.unwrap()).await.unwrap();
    assert_eq!(anna.search_events("Game").await.unwrap().len(), 1);
    assert_eq!((moved.details.calendar, emil.search_events("Game").await.unwrap().len()), (personal, 1));

    // Somebody shows everyone a private event by mistake. After Undo, nothing says that it was there.
    let gift = emil.add_event(&event(personal, "Gift", times(date(2027, 5, 20), 18, 20), None)).await.unwrap();
    let undo = Some(Uuid::now_v7());
    let details = EventDetails { calendar: home, ..gift.details.clone() };
    let edit = EditEvent {
        version: gift.version,
        scope: Scope::All,
        original: None,
        undo,
        details,
        attachments: Default::default(),
    };
    emil.change_event(gift.id, &edit).await.unwrap();
    assert_eq!(anna.search_events("Gift").await.unwrap().len(), 1);
    emil.undo_event_change(undo.unwrap()).await.unwrap();
    assert!(anna.search_events("Gift").await.unwrap().is_empty());
    let noted: i64 = sqlx::query_scalar("select count(*) from hub.changes where concat(was, became) like '%Gift%'")
        .fetch_one(&mut hub.home().await)
        .await
        .unwrap();
    assert_eq!(noted, 0);

    // What somebody else did since is worth more.
    let game = emil.search_events("Game").await.unwrap().remove(0);
    let undo = Some(Uuid::now_v7());
    let details = EventDetails { title: "Final".into(), ..game.details.clone() };
    let edit = EditEvent {
        version: game.version,
        scope: Scope::All,
        original: None,
        undo,
        details,
        attachments: Default::default(),
    };
    let game = emil.change_event(game.id, &edit).await.unwrap();
    let details = EventDetails { location: "Stadium".into(), ..game.details.clone() };
    let edit = EditEvent {
        version: game.version,
        scope: Scope::All,
        original: None,
        undo: None,
        details,
        attachments: Default::default(),
    };
    anna.change_event(game.id, &edit).await.unwrap();
    assert_eq!(refusal(emil.undo_event_change(undo.unwrap()).await.unwrap_err()), ProblemCode::Conflict);
}

#[tokio::test]
async fn icons_of_calendars_and_events() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let mut football = calendar("Football", Audience::Home, CalendarContent::Events);
    football.details.icon = Some("a football".into());
    assert_eq!(refusal(emil.add_calendar(&football).await.unwrap_err()), ProblemCode::BadRequest);
    // Without the mark for a picture, as some programs write it.
    football.details.icon = Some("❤".into());
    let football = emil.add_calendar(&football).await.unwrap();
    assert_eq!(football.details.icon.as_deref(), Some("❤️"));
    let details = CalendarDetails { icon: Some("⚽".into()), ..football.details };
    let football =
        emil.change_calendar(football.id, &EditCalendar { version: football.version, details }).await.unwrap();
    assert_eq!(named(&emil, "Football").await, football);

    // An event only has one if it is another than that of its calendar.
    let day = date(2027, 5, 4);
    emil.add_event(&event(football.id, "Practice", times(day, 16, 17), None)).await.unwrap();
    let cup = EventDetails { icon: Some("🏆".into()), ..event(football.id, "Cup", times(day, 18, 19), None) };
    let cup = emil.add_event(&cup).await.unwrap();
    let shown = agenda(&emil, day, date(2027, 5, 5), &[football.id]).await;
    let icons: Vec<_> = shown.iter().map(|occurrence| occurrence.icon.as_deref()).collect();
    assert_eq!(icons, [None, Some("🏆")]);
    let details = EventDetails { icon: None, ..cup.details };
    let edit = EditEvent {
        version: cup.version,
        scope: Scope::All,
        original: None,
        undo: None,
        details,
        attachments: Default::default(),
    };
    assert_eq!(emil.change_event(cup.id, &edit).await.unwrap().details.icon, None);

    // Days that everybody knows bring their own.
    let sky = CalendarContent::SpecialDays { days: vec!["christmas-eve".into()] };
    let sky = emil.add_calendar(&calendar("Feasts", Audience::Home, sky)).await.unwrap();
    let shown = agenda(&emil, date(2027, 12, 24), date(2027, 12, 25), &[sky.id]).await;
    assert_eq!(shown[0].icon.as_deref(), Some("🎄"));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_there_is_to_do_is_in_a_calendar_of_its_own() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    // Every home has it from the first day, and nobody had to add it.
    let all = emil.calendars().await.unwrap();
    let mut both = all.into_iter().filter(|calendar| calendar.details.name == "To-do");
    let to_do = both.find(|calendar| calendar.audience == Audience::Home).unwrap();
    let CalendarContent::Provided { by, .. } = &to_do.details.content else { panic!("{:?}", to_do.details) };
    let screen = by.strip_prefix("screen:").unwrap().parse().unwrap();

    let act = |action: &str, values: Value| Touch {
        act: Some(Doing {
            action: action.into(),
            with: Default::default(),
            values: serde_json::from_value(values).unwrap(),
            ..Doing::default()
        }),
        ..Touch::default()
    };
    emil.screen(screen, &act("add", json!({ "name": "Clean the attic" }))).await.unwrap();
    let (day, next) = (date(2027, 5, 4), date(2027, 5, 5));
    let only = [to_do.id];
    let seen = |from: Date, to: Date| agenda(&emil, from, to, &only);
    assert!(seen(date(2027, 1, 1), date(2028, 1, 1)).await.is_empty(), "without a day it stays in the list");
    let due = json!({ "name": "Take out the bins", "who": "", "due": "2027-05-04" });
    emil.screen(screen, &act("add", due)).await.unwrap();

    let shown = seen(day, next).await;
    let [bins] = &shown[..] else { panic!("{shown:?}") };
    assert_eq!((bins.title.as_str(), &bins.look), ("Take out the bins", &Look::Task { done: false }));
    let touch = |with: &Option<Value>, when| TouchProvided {
        with: with.clone().unwrap(),
        title: None,
        when,
        repeat: None,
        time_zone: "Europe/Copenhagen".into(),
    };
    emil.touch_provided(to_do.id, &touch(&bins.check, None)).await.unwrap();
    assert_eq!(seen(day, next).await[0].look, Look::Task { done: true });
    let moved = touch(&bins.to_move, Some(When::Days { first: next, last: next }));
    emil.touch_provided(to_do.id, &moved).await.unwrap();
    assert!(seen(day, next).await.is_empty());
    assert_eq!(seen(next, date(2027, 5, 6)).await.len(), 1);

    // A task can be added right there.
    let new = TouchProvided {
        title: Some("Call grandma".into()),
        ..touch(&to_do.to_add, Some(When::Days { first: day, last: day }))
    };
    emil.touch_provided(to_do.id, &new).await.unwrap();
    assert_eq!(seen(day, next).await[0].title, "Call grandma");
    // What repeats is there each time, and only the next one can be checked off.
    let repeat = weekly("FREQ=WEEKLY");
    let plants = TouchProvided {
        title: Some("Water the plants".into()),
        repeat,
        ..touch(&to_do.to_add, Some(When::Days { first: date(2027, 9, 7), last: date(2027, 9, 7) }))
    };
    emil.touch_provided(to_do.id, &plants).await.unwrap();
    let shown = seen(date(2027, 9, 1), date(2027, 10, 1)).await;
    assert_eq!(shown.iter().map(|one| one.check.is_some()).collect::<Vec<_>>(), [true, false, false, false]);
    emil.touch_provided(to_do.id, &touch(&shown[0].check, None)).await.unwrap();
    let shown = seen(date(2027, 9, 1), date(2027, 10, 1)).await;
    let done = shown.iter().map(|one| one.look == Look::Task { done: true });
    assert_eq!(done.collect::<Vec<_>>(), [true, false, false, false]);

    let nameless = TouchProvided { title: Some(" ".into()), ..new };
    assert!(emil.touch_provided(to_do.id, &nameless).await.is_err());

    // It goes by the name of the page, unless somebody has called it something else.
    let mut home = hub.home().await;
    let rename = async |home: &mut PgConnection, name: &str| {
        sqlx::query("update screens set name = $1 where screen = $2")
            .bind(name)
            .bind(screen)
            .execute(home)
            .await
            .unwrap()
    };
    let of_page = async || emil.calendars().await.unwrap().into_iter().find(|one| one.id == to_do.id).unwrap();
    rename(&mut home, "Jobs").await;
    assert_eq!(of_page().await.details.name, "Jobs");
    let mut details = of_page().await.details;
    details.name = "What we do".into();
    let change = EditCalendar { version: of_page().await.version, details };
    emil.change_calendar(to_do.id, &change).await.unwrap();
    rename(&mut home, "Tasks").await;
    assert_eq!(of_page().await.details.name, "What we do");

    // It is only offered once.
    let gone = emil.delete_calendar(to_do.id).await.unwrap().change;
    assert!(emil.calendars().await.unwrap().iter().all(|calendar| calendar.id != to_do.id));
    emil.undo_change(gone).await.unwrap();
    assert_eq!(of_page().await.details.name, "What we do");
}

#[tokio::test]
async fn each_person_has_places_elsewhere() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let jaipur = Location {
        address: "Jaipur, Rajasthan, India".into(),
        latitude: 26.9155,
        longitude: 75.819,
        country: Some("IN".into()),
    };
    let show = async |session: &Session, place: &Location, shown_in| {
        session.show_location(&ShowPlace { place: place.clone(), shown_in }).await
    };
    let first = show(&emil, &jaipur, ShownIn::CLOCK).await.unwrap();
    assert!(first.is_new && !show(&emil, &jaipur, ShownIn::CLOCK).await.unwrap().is_new);
    let known = emil.saved_places().await.unwrap();
    let [place] = &known[..] else { panic!("{known:?}") };
    assert_eq!((place.place.name.as_str(), place.time_zone.as_deref()), ("Jaipur", Some("Asia/Kolkata")));
    assert_eq!((place.audience, place.shown_in), (Audience::Private, ShownIn::CLOCK));
    assert_eq!(place.place.country.as_deref(), Some("IN"));
    assert!(anna.saved_places().await.unwrap().is_empty(), "nobody else sees them");
    assert!(anna.show_place(place.id, ShownIn::WEATHER).await.unwrap_err().is_not_found());

    // It is one place wherever it is shown, and stays on the map without any of that.
    let shown = show(&emil, &jaipur, ShownIn::WEATHER).await.unwrap().place;
    assert_eq!((shown.id, shown.shown_in), (place.id, ShownIn { clock: true, weather: true }));
    emil.show_place(place.id, ShownIn::default()).await.unwrap();
    let after = emil.saved_places().await.unwrap();
    assert_eq!((after.len(), after[0].shown_in, after[0].time_zone.as_ref()), (1, ShownIn::default(), None));

    // Everyone sees one of the family's where they want.
    let cabin = SavePlace { audience: Audience::Home, place: NewPlace { name: "Cabin".into(), ..place.place.clone() } };
    let cabin = anna.save_place(&cabin).await.unwrap().id;
    anna.show_place(cabin, ShownIn::CLOCK).await.unwrap();
    let shown_to = async |session: &Session| {
        let all = session.saved_places().await.unwrap();
        all.into_iter().find(|saved| saved.id == cabin).unwrap().shown_in
    };
    assert_eq!((shown_to(&anna).await, shown_to(&emil).await), (ShownIn::CLOCK, ShownIn::default()));

    // There is room for four, and undoing it takes the place away again if it was not saved before.
    for north in 1..=3 {
        let place = Location {
            address: format!("Town {}, Norway", ["A", "B", "C"][north - 1]),
            latitude: 59. + north as f64,
            longitude: 10.,
            country: None,
        };
        show(&anna, &place, ShownIn::CLOCK).await.unwrap();
    }
    assert!(show(&anna, &jaipur, ShownIn::CLOCK).await.is_ok(), "It is where the cabin is, which is there already");
    let paris = Location { address: "Paris, France".into(), latitude: 48.86, longitude: 2.35, country: None };
    assert!(show(&anna, &paris, ShownIn::CLOCK).await.is_err());
    assert!(show(&anna, &paris, ShownIn::WEATHER).await.unwrap().is_new);
}
