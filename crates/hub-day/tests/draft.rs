//! What a change would lead to, before anybody makes it.

use std::{path::PathBuf, sync::Arc, time::Instant};

use hub_accounts::Accounts;
use hub_calendar::{Calendars, Viewer};
use hub_day::{Days, Setup};
use hub_home::{Draft, Home, HomeError, PrivateHomes, RestorePoints};
use hub_internet::Internet;
use hub_live::{Live, To};
use hub_notice::{Asked, Lookout, Notices};
use hub_postgres::{AccountDatabases, Database, Engine};
use hub_protocol::{calendar::*, notices::Notice};
use hub_safe::Safe;
use hub_vault::Vault;
use hub_weather::WeatherService;
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use sqlx::{Connection, PgPool};
use uuid::Uuid;

struct Hub {
    home: Home,
    private: PrivateHomes,
    vault: Vault,
    weather: WeatherService,
    accounts: Accounts,
    live: Live,
    _engine: Engine,
    folder: tempfile::TempDir,
}

impl Hub {
    async fn start() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
        let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
        let admin = engine.admin().clone();
        let live = Live::default();
        let home = Database { name: "home", role: "hub_ai", password: "home", max_connections: 20 };
        let vault = Database { name: "vault", role: "hub_vault", password: "vault", max_connections: 5 };
        let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
        home.ensure(&administrator).await.unwrap();
        vault.ensure(&administrator).await.unwrap();
        administrator.close().await;
        let vault = Vault::open(vault.pool(&admin), "Home", live.clone()).await.unwrap();
        let points = RestorePoints::new(admin.clone(), &home);
        let home = Home::open(home.pool(&admin), &points, &live, To::Everyone).await.unwrap();
        let databases = AccountDatabases::new(admin, |_| Ok("password".into()));
        let private = PrivateHomes::new(
            &databases,
            vec![
                Arc::new(|home| Box::pin(async { Ok(hub_calendar::furnish(home, Audience::OnlyMe).await?) })),
                Arc::new(|home| Box::pin(async { Ok(hub_notice::furnish(home).await?) })),
                Arc::new(|home| Box::pin(hub_day::furnish(home, Audience::OnlyMe))),
            ],
            live.clone(),
        );
        hub_calendar::furnish(home.clone(), Audience::Family).await.unwrap();
        hub_day::furnish(home.clone(), Audience::Family).await.unwrap();
        // Nobody answers there, so there is no weather.
        let weather = folder.path().join("weather");
        let nowhere = "http://127.0.0.1:9".into();
        let weather = WeatherService::open(weather, nowhere, home.clone(), vault.clone(), live.clone()).unwrap();
        let safe = Safe::open(folder.path().join("safe"), &hub_blobs::Key::generate().unwrap()).unwrap();
        let accounts = Accounts::new(safe, Internet::new(true).unwrap(), None);
        Self { home, private, vault, weather, accounts, live, _engine: engine, folder }
    }

    fn calendars(&self, home: &Home) -> Calendars {
        let internet = Internet::new(true).unwrap();
        let accounts = self.accounts.clone();
        Calendars::new(home.clone(), self.private.clone(), internet, Default::default(), accounts, self.live.clone())
    }

    /// The same part of the hub that looks after the day of everybody, only with another home.
    async fn notices(&self, home: &Home, asked: &Asked) -> Vec<Notice> {
        let days = Days::new(Setup {
            home: home.clone(),
            private_homes: self.private.clone(),
            vault: self.vault.clone(),
            calendars: self.calendars(home),
            weather: self.weather.clone(),
            notices: Notices::new(self.private.clone(), self.live.clone()),
            has_ai: Box::new(|| false),
            ask: Box::new(|_, _, _| Box::pin(async { None })),
        });
        days.look(asked).await.unwrap()
    }

    async fn account(&self, person: Uuid) {
        let mut vault =
            sqlx::postgres::PgConnection::connect_with(&self._engine.admin().clone().database("vault")).await.unwrap();
        sqlx::query("insert into users (id, person_id, username, role, password_record, wrapped_account_key) values ($1, $1, $2, 'member', '', '')")
            .bind(person)
            .bind(person.to_string())
            .execute(&mut vault)
            .await
            .unwrap();
    }
}

fn at(day: Date, hours: (i8, i8)) -> When {
    When::Times {
        start: day.at(hours.0, 0, 0, 0),
        end: day.at(hours.1, 0, 0, 0),
        time_zone: "Europe/Copenhagen".into(),
        end_time_zone: None,
    }
}

fn plan(calendar: Uuid, title: &str, when: When, people: &[Uuid]) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when,
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: people.iter().map(|person| Participant { person: *person, reply: Reply::Yes }).collect(),
        about: vec![],
        meeting: None,
    }
}

fn kinds(notices: &[Notice]) -> Vec<&str> {
    notices.iter().map(|notice| notice.title.as_str()).collect()
}

/// What the AI writes to move an event, as it does today.
async fn move_to(home: &Home, draft: &Draft, event: Uuid, day: Date, hours: (i8, i8)) -> Draft {
    let draft = home
        .try_out::<HomeError>(draft, async |tx| {
            sqlx::query("update events set starts = $2::timestamp, ends = $3::timestamp where id = $1")
                .bind(event)
                .bind(jiff_sqlx::DateTime::from(day.at(hours.0, 0, 0, 0)))
                .bind(jiff_sqlx::DateTime::from(day.at(hours.1, 0, 0, 0)))
                .execute(tx)
                .await?;
            Ok(())
        })
        .await;
    draft.unwrap().expect("it is a small change")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_shows_what_it_leads_to_before_it_is_made() {
    let hub = Hub::start().await;
    let home = &hub.home;
    let [bob, alice, leo] = [(); 3].map(|()| Uuid::now_v7());
    for (id, name) in [(bob, "Bob"), (alice, "Alice"), (leo, "Leo")] {
        home.ensure_person(id, name).await.unwrap();
    }
    hub.account(bob).await;
    hub.account(alice).await;
    hub.vault.look_after(leo, &[bob, alice]).await.unwrap();

    let zone = TimeZone::get("Europe/Copenhagen").unwrap();
    let asked = Asked { user: bob, person: bob, now: Timestamp::now(), zone: zone.clone(), clock_24: true };
    let viewer = Viewer { user: bob, person: bob };
    let calendars = hub.calendars(home);
    let family = calendars.calendars(viewer).await.unwrap();
    let family = family.iter().find(|calendar| calendar.details.name == "Family").unwrap().id;
    let day = asked.today().saturating_add(5.days());
    let add = async |title: &str, when, people: &[Uuid]| {
        calendars.add_event(viewer, plan(family, title, when, people), &zone).await.unwrap().id
    };
    let dentist = add("Dentist with Leo", at(day, (14, 15)), &[leo]).await;
    add("Quarterly review", at(day, (13, 16)), &[alice]).await;
    let visit = add("Client visit", at(day.tomorrow().unwrap(), (13, 16)), &[bob]).await;
    // A household has more than three events.
    for week in 0..50 {
        let when = at(day.saturating_add((7 * week + 2).days()), (9, 10));
        add(&format!("Meeting {week}"), when, &[bob]).await;
    }
    assert_eq!(kinds(&hub.notices(home, &asked).await), [""; 0], "everything fits together");

    // Bob asks what happens if the client comes a day earlier.
    let draft = move_to(home, &Draft::default(), visit, day, (13, 16)).await;
    let there = hub.notices(&home.with_draft(draft.clone()), &asked).await;
    assert_eq!(kinds(&there), ["Nobody can take Leo at 14:00"]);
    assert_eq!(kinds(&hub.notices(home, &asked).await), [""; 0], "nobody has changed anything");
    println!("{}: {}", there[0].title, there[0].text);

    // The next change stands on the first one, and solves it.
    let better = move_to(home, &draft, dentist, day, (17, 18)).await;
    let solved = hub.notices(&home.with_draft(better.clone()), &asked).await;
    assert_eq!(kinds(&solved), [""; 0]);

    // What others do meanwhile is there too, without anybody doing something about it.
    add("Parents' evening", at(day, (16, 19)), &[bob]).await;
    add("Choir", at(day, (16, 19)), &[alice]).await;
    let there = hub.notices(&home.with_draft(better.clone()), &asked).await;
    assert!(kinds(&there).contains(&"Nobody can take Leo at 17:00"), "{:?}", kinds(&there));

    // Nothing can be written there.
    let look = home.with_draft(better.clone());
    let mut connection = look.connection().await.unwrap();
    for change in ["delete from events", "update people set birthday = null", "delete from public.links"] {
        assert!(sqlx::raw_sql(change).execute(&mut *connection).await.is_err(), "{change}");
    }
    drop(connection);

    // Somebody who looks at a draft never keeps others from changing the same things.
    let connection = look.connection().await.unwrap();
    let mut other = home.connection().await.unwrap();
    sqlx::raw_sql("set statement_timeout = 1000").execute(&mut *other).await.unwrap();
    let same = sqlx::query("update events set notes = 'Bring the contract' where id = $1").bind(visit);
    same.execute(&mut *other).await.expect("nobody waits");
    sqlx::raw_sql("reset statement_timeout").execute(&mut *other).await.unwrap();
    drop((connection, other));

    let starts = "select starts::text from events where id = $1";
    let is = async |event: Uuid| -> String {
        sqlx::query_scalar(starts).bind(event).fetch_one(&mut *home.connection().await.unwrap()).await.unwrap()
    };
    assert_eq!(is(visit).await, format!("{} 13:00:00", day.tomorrow().unwrap()));

    // How long it takes to look, with 2 changes and with 60.
    let mut large = better.clone();
    let meetings: Vec<Uuid> =
        sqlx::query_scalar("select id from entities where kind = 'event' and name like 'Meeting%'")
            .fetch_all(&mut *home.connection().await.unwrap())
            .await
            .unwrap();
    for meeting in meetings {
        large = move_to(home, &large, meeting, day.saturating_add(3.days()), (9, 10)).await;
    }
    for (what, home) in [
        ("as it is", home.clone()),
        ("a draft with 2 changes", home.with_draft(better.clone())),
        (&*format!("a draft with {} changes", large.changes().len()), home.with_draft(large.clone())),
    ] {
        let mut times = vec![];
        for _ in 0..5 {
            let start = Instant::now();
            hub.notices(&home, &asked).await;
            times.push(start.elapsed());
        }
        times.sort();
        println!("{what}: {:?} in the middle, {:?} at most", times[2], times[4]);
    }

    // Somebody has changed both events since. Then nothing of it is made, and Bob hears that it does not fit any more.
    let other = move_to(home, &Draft::default(), dentist, day, (10, 11)).await;
    assert_eq!(home.apply(&other).await.unwrap(), 0);
    assert_eq!(home.apply(&better).await.unwrap(), 2);
    assert_eq!(is(visit).await, format!("{} 13:00:00", day.tomorrow().unwrap()));

    // Made anew, exactly what was shown is what happens.
    let again = move_to(home, &Draft::default(), visit, day, (13, 16)).await;
    let shown = hub.notices(&home.with_draft(again.clone()), &asked).await;
    assert_eq!(home.apply(&again).await.unwrap(), 0);
    assert_eq!(is(visit).await, format!("{day} 13:00:00"));
    assert_eq!(kinds(&hub.notices(home, &asked).await), kinds(&shown));
    drop(hub.folder);
}
