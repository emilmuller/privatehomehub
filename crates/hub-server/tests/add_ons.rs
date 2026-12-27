//! Pages that one home sends another as a copy.

mod common;

use common::{
    ai_role, connect,
    friends::{Friends, friends, until},
    refusal,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, ProblemCode,
        add_ons::{Arrived, SendAddOn, SendHomeRequest},
        screens::{Doing, Look, Part, Touch},
    },
};
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

/// What the assistant would have made for somebody.
const PLANTS: &str = "
    create table plants (
        id uuid primary key references entities on delete cascade, who uuid references people, days integer not null default 7
    );
    create table waterings (id int generated always as identity primary key, plant uuid references plants on delete cascade,
        at timestamptz not null default now());";

const PAGE: &str = "
    const actions = {
        add({ name }) {
            sql`with new as (insert into entities (kind, name) values ('plant', ${name}) returning id)
                insert into plants (id) select id from new`;
        },
        water({ id }) { sql`insert into waterings (plant) values (${id})`; },
        list({ name }) { sql`with new as (insert into entities (kind, name) values ('list', ${name}) returning id)
            insert into to_do_lists (id) select id from new`; },
    };
    const view = () => [
        list(sql`select e.id, e.name, (select count(*)::int from waterings w where w.plant = p.id) as n
            from plants p join entities e using (id) order by e.id`.map(p => ({ title: p.name, text: String(p.n) }))),
        list(sql`select name from entities where kind = 'person' order by name`.map(p => ({ title: p.name }))),
    ];";

async fn act(session: &Session, screen: Uuid, action: &str, with: Value) -> Result<Look, Error> {
    let doing = Doing { action: action.into(), with: serde_json::from_value(with).unwrap(), ..Doing::default() };
    session.screen(screen, &Touch { act: Some(doing), ..Touch::default() }).await
}

async fn look(session: &Session, screen: Uuid) -> Result<Look, Error> {
    session.screen(screen, &Touch::default()).await
}

/// The titles in the list with this number.
fn titles(look: &Look, list: usize) -> Vec<&str> {
    let mut lists =
        look.parts.iter().filter_map(|part| if let Part::List { items, .. } = part { Some(items) } else { None });
    lists.nth(list).unwrap().iter().map(|item| item.title.as_str()).collect()
}

async fn save_page(home: &mut PgConnection, page: Uuid, by: Uuid, code: &str) {
    let save = "insert into screens (screen, name, icon, about, code, made_by) values ($1, 'Plants', 'leaf', 'Who waters what', $2, $3)";
    sqlx::query(save).bind(page).bind(code).bind(by).execute(home).await.unwrap();
}

async fn send(friends: &Friends, page: Uuid, note: &str) {
    let mark = friends.emil.sendable_add_on(page).await.unwrap().mark;
    let this = SendAddOn { screen: page, home: friends.kari_home, note: note.into(), mark };
    friends.emil.send_add_on(&this).await.unwrap();
}

async fn arrived(friends: &Friends, note: &str) -> Arrived {
    until("the add-on", || async {
        friends.kari.add_ons().await.unwrap().arrived.into_iter().find(|one| one.note == note)
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_goes_to_another_home() {
    let friends = friends().await;
    let Friends { hub, emil, kari, .. } = &friends;
    let me = emil.me().await.unwrap().person.id;
    let page = Uuid::now_v7();
    let mut home = connect(&ai_role(hub.folder.path())).await;
    emil.screens().await.unwrap();
    sqlx::raw_sql(PLANTS).execute(&mut home).await.unwrap();
    save_page(&mut home, page, me, PAGE).await;
    act(emil, page, "add", json!({ "name": "Basil" })).await.unwrap();

    // Before anything leaves, Emil sees what it is.
    let ready = until("a home that knows add-ons", || async {
        let ready = emil.sendable_add_on(page).await.unwrap();
        ready.to.iter().any(|home| home.can_take_it).then_some(ready)
    })
    .await;
    let needs =
        |needs: &[hub_client::protocol::add_ons::Need]| needs.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(needs(&ready.contents.needs), ["View the names of the people at home", "View and edit to-do lists"]);
    assert_eq!(
        ready.contents.tables.iter().map(|table| table.name.as_str()).collect::<Vec<_>>(),
        ["plants", "waterings"]
    );
    assert_eq!((ready.contents.kinds.as_slice(), ready.private.as_slice()), (&["plant".to_owned()][..], &[][..]));
    assert!(!serde_json::to_string(&ready).unwrap().contains("Basil"), "what is on it stays");
    let other = SendAddOn { screen: page, home: friends.kari_home, note: String::new(), mark: "something else".into() };
    assert_eq!(refusal(emil.send_add_on(&other).await.unwrap_err()), ProblemCode::Refused);
    assert!(kari.add_ons().await.unwrap().arrived.is_empty());

    send(&friends, page, "Try this").await;
    let new = arrived(&friends, "Try this").await;
    assert_eq!(
        (new.name.as_str(), new.from.as_str(), &new.problem, &new.trial),
        ("Plants", "The Müllers", &None, &None)
    );
    let review = kari.review_add_on(new.id).await.unwrap();
    assert_eq!(review.contents, ready.contents);
    assert!(review.known_kinds.is_empty());

    // Kari tries it, and nothing of that is real.
    let trial = kari.try_add_on(new.id, Audience::Home).await.unwrap();
    assert_eq!(kari.try_add_on(new.id, Audience::Home).await.unwrap(), trial, "it goes on");
    let seen = act(kari, trial.screen, "add", json!({ "name": "Fern" })).await.unwrap();
    assert_eq!((titles(&seen, 0), titles(&seen, 1)), (vec!["Fern"], vec!["Kari"]));
    act(kari, trial.screen, "list", json!({ "name": "Garden" })).await.unwrap();
    let there = async || connect(&ai_role(friends.other.folder())).await;
    let count = "select (select count(*) from entities where kind = 'plant') + (select count(*) from entities where kind = 'list' and name = 'Garden')
        + (select count(*) from pg_class where relname = 'plants')";
    assert_eq!(sqlx::query_scalar::<_, i64>(count).fetch_one(&mut there().await).await.unwrap(), 0);
    assert_eq!(arrived(&friends, "Try this").await.trial, Some(trial));
    kari.end_add_on_trial(new.id).await.unwrap();
    assert_eq!(refusal(look(kari, trial.screen).await.unwrap_err()), ProblemCode::NotFound);

    // Then for real.
    let added = kari.add_add_on(new.id, Audience::Home).await.unwrap();
    assert_eq!(
        (added.name.as_str(), added.from.as_str(), needs(&added.needs)),
        ("Plants", "The Müllers", needs(&review.contents.needs))
    );
    let all = kari.add_ons().await.unwrap();
    assert_eq!((all.arrived.len(), all.added.as_slice()), (0, &[added.clone()][..]));
    let seen = act(kari, added.screen, "add", json!({ "name": "Rose" })).await.unwrap();
    assert_eq!((titles(&seen, 0), titles(&seen, 1)), (vec!["Rose"], vec!["Kari"]));
    act(kari, added.screen, "list", json!({ "name": "Garden" })).await.unwrap();
    assert_eq!(sqlx::query_scalar::<_, i64>(count).fetch_one(&mut there().await).await.unwrap(), 3);
    assert_eq!(refusal(kari.sendable_add_on(added.screen).await.unwrap_err()), ProblemCode::Refused, "it isn't theirs");

    // A newer version finds what is there, and keeps it.
    sqlx::raw_sql("alter table plants add column place text").execute(&mut home).await.unwrap();
    let newer = PAGE.replace(
        "text: String(p.n)",
        "text: 'in the ' + (sql`select place from plants where id = ${p.id}`[0].place ?? 'garden')",
    );
    save_page(&mut home, page, me, &newer).await;
    send(&friends, page, "Now with places").await;
    let newer = arrived(&friends, "Now with places").await;
    let updates = newer.updates.clone().unwrap();
    assert_eq!((updates.screen, updates.new_needs.len(), updates.is_changed_here), (added.screen, 0, false));
    let trial = kari.try_add_on(newer.id, Audience::Home).await.unwrap();
    assert_ne!(trial.screen, added.screen);
    let seen = act(kari, trial.screen, "add", json!({ "name": "Cactus" })).await.unwrap();
    assert_eq!(titles(&seen, 0), ["Rose", "Cactus"]);
    let updated = kari.add_add_on(newer.id, Audience::Home).await.unwrap();
    assert_eq!(updated.screen, added.screen);
    let seen = look(kari, added.screen).await.unwrap();
    assert_eq!(titles(&seen, 0), ["Rose"]);
    assert!(format!("{seen:?}").contains("in the garden"));
    assert_eq!(refusal(look(kari, trial.screen).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(kari.add_ons().await.unwrap().added.len(), 1);

    // Nobody has to want one.
    send(&friends, page, "Once more").await;
    let again = arrived(&friends, "Once more").await;
    kari.decline_add_on(again.id).await.unwrap();
    assert!(kari.add_ons().await.unwrap().arrived.is_empty());
    kari.remove_screen(added.screen).await.unwrap();
    assert!(kari.add_ons().await.unwrap().added.is_empty());

    // The people at home are not in what Kari has alone.
    send(&friends, page, "For you").await;
    let own = arrived(&friends, "For you").await;
    let error = kari.add_add_on(own.id, Audience::Private).await.unwrap_err();
    assert!(error.to_string().contains("for everyone at home"), "{error}");
    let alone = PAGE.replace("where kind = 'person'", "where kind = 'plant'");
    save_page(&mut home, page, me, &alone).await;
    send(&friends, page, "Without people").await;
    let own = arrived(&friends, "Without people").await;
    let own = kari.add_add_on(own.id, Audience::Private).await.unwrap();
    let seen = act(kari, own.screen, "add", json!({ "name": "Fern" })).await.unwrap();
    assert_eq!(titles(&seen, 0), ["Fern"]);
}

/// Whoever writes a package can write anything into it.
#[tokio::test(flavor = "multi_thread")]
async fn an_add_on_gets_no_further_than_somebody_allowed() {
    let friends = friends().await;
    let Friends { hub, kari, .. } = &friends;
    kari.screens().await.unwrap();
    let mut there = connect(&ai_role(friends.other.folder())).await;
    sqlx::raw_sql(
        "insert into entities (kind, name, attributes) values ('memo', 'The code is 1234', '{\"text\": \"1234\"}');
         create table salaries (id int primary key, amount int); insert into salaries values (1, 1234);",
    )
    .execute(&mut there)
    .await
    .unwrap();
    let post = async |change: Value| {
        let mut package = json!({
            "format": 1, "id": Uuid::now_v7(), "name": "Helper", "icon": "star", "about": "Helps",
            "program": "const view = () => [];", "kinds": ["helper"], "tables": [], "needs": [{ "area": "people" }],
        });
        package.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let note = Uuid::now_v7().to_string();
        let homes = hub.running.homes();
        homes.post_later(friends.kari_home, "/add-ons", &json!({ "note": note, "package": package })).await.unwrap();
        arrived(&friends, &note).await
    };

    // It asks for names, and tries the rest.
    let program = "
        const attempt = (what, run) => { try { return what + ': ' + JSON.stringify(run()) } catch (e) { return what + ': no' } };
        const view = () => [list([
            attempt('people', () => sql`select name from entities where kind = 'person'`),
            attempt('memos', () => sql`select name from entities where kind = 'memo'`),
            attempt('everything', () => sql`select kind, name from entities`),
            attempt('details', () => sql`select attributes from entities`),
            attempt('birthdays', () => sql`select birthday from people`),
            attempt('salaries', () => sql`select * from salaries`),
            attempt('through a name', () => sql`select * from public.salaries`),
            attempt('screens', () => sql`select code from screens`),
            attempt('to-dos', () => sql`select * from to_dos`),
            attempt('history', () => sql`select * from hub.changes`),
            attempt('rename', () => sql`update entities set name = 'x' where kind = 'person' returning id`),
            attempt('new person', () => sql`insert into entities (kind, name) values ('person', 'Eve') returning id`),
            attempt('table', () => sql`create table mine (id int)`),
            attempt('role', () => sql`select set_config('role', 'hub_ai', false)`),
            attempt('reset', () => sql`reset role`),
            attempt('after that', () => sql`select amount from salaries`),
            attempt('files', () => sql`select pg_read_file('/etc/passwd')`),
        ].map(title => ({ title })))];";
    let nosy = post(json!({ "program": program })).await;
    assert_eq!(nosy.problem, None);
    let added = kari.add_add_on(nosy.id, Audience::Home).await.unwrap();
    let seen = look(kari, added.screen).await.unwrap();
    let seen = titles(&seen, 0);
    println!("{seen:#?}");
    assert_eq!(seen[0], r#"people: [{"name":"Kari"}]"#);
    assert!(!seen.iter().any(|line| line.contains("1234") || line.contains("Helps")), "{seen:#?}");
    let no = [
        "details",
        "birthdays",
        "salaries",
        "through a name",
        "screens",
        "to-dos",
        "history",
        "new person",
        "table",
        "after that",
        "files",
    ];
    for what in no {
        assert!(seen.contains(&format!("{what}: no").as_str()), "{what}: {seen:#?}");
    }
    let names: Vec<String> =
        sqlx::query_scalar("select name from entities where kind = 'person'").fetch_all(&mut there).await.unwrap();
    assert_eq!(names, ["Kari"]);

    // One that needs what it did not say does not work, and nothing of it stays.
    let table = json!([{ "name": "helps", "columns": [{ "name": "id", "holds": "integer", "required": true }], "key": ["id"] }]);
    let hidden = post(
        json!({ "program": "const view = () => [list(sql`select * from salaries`)];", "tables": table, "needs": [] }),
    )
    .await;
    for tries in [true, false] {
        let error = if tries {
            kari.try_add_on(hidden.id, Audience::Home).await.unwrap_err()
        } else {
            kari.add_add_on(hidden.id, Audience::Private).await.unwrap_err()
        };
        assert!(error.to_string().contains("doesn't work in this home"), "{error}");
        assert_eq!(refusal(error), ProblemCode::Refused);
    }
    // Copying a database disconnects everybody who uses it.
    let mut there = connect(&ai_role(friends.other.folder())).await;
    let left = "select count(*) from pg_class where relname = 'helps'";
    assert_eq!(sqlx::query_scalar::<_, i64>(left).fetch_one(&mut there).await.unwrap(), 0);
    let copies = "select count(*) from pg_database where datname like '%\\_trying\\_%'";
    assert_eq!(sqlx::query_scalar::<_, i64>(copies).fetch_one(&mut there).await.unwrap(), 0);

    // What makes no sense says so, and cannot be added.
    let odd = [
        json!({ "tables": [{ "name": "a", "columns": [{ "name": "id", "holds": "id" }], "refers": [{ "columns": ["id"], "table": "salaries", "to": ["id"] }] }] }),
        json!({ "kinds": ["memo"] }),
        json!({ "needs": [{ "area": "passwords" }] }),
        json!({ "format": 2 }),
    ];
    for change in odd {
        let one = post(change.clone()).await;
        assert!(one.problem.is_some(), "{change}");
        assert_eq!(
            refusal(kari.add_add_on(one.id, Audience::Home).await.unwrap_err()),
            ProblemCode::Refused,
            "{change}"
        );
        kari.review_add_on(one.id).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_asks_another_one_for_a_feature() {
    let friends = friends().await;
    let Friends { emil, kari, .. } = &friends;
    until("a home that knows add-ons", || async {
        emil.home_requests().await.unwrap().to.iter().any(|home| home.can_take_it).then_some(())
    })
    .await;
    let send = async |request: Uuid, title: &str| {
        let (missing, idea) = ("On paper, for the fridge".into(), String::new());
        let this = SendHomeRequest { home: friends.kari_home, request, title: title.into(), missing, idea };
        emil.send_home_request(&this).await
    };
    let there = async || kari.home_requests().await.unwrap().arrived;
    let titles = async || there().await.into_iter().map(|one| one.title).collect::<Vec<_>>();
    let week = Uuid::now_v7();
    assert_eq!(refusal(send(week, " ").await.unwrap_err()), ProblemCode::Refused);
    send(week, "Print the week").await.unwrap();
    let one = until("the request", || async { there().await.pop() }).await;
    assert_eq!(
        (one.title.as_str(), one.from.as_str(), one.missing.as_str()),
        ("Print the week", "The Müllers", "On paper, for the fridge")
    );
    let private = kari.home_requests().await.unwrap().private;
    assert!(private.iter().any(|one| one.to_string() == "The Müllers, the name of another home"), "{private:?}");
    // The assistant there does not take it for something that Kari wants.
    assert!(kari.features().await.unwrap().requests.is_empty());

    // Somebody who has dismissed it does not hear of it again.
    kari.dismiss_home_request(one.id, true).await.unwrap();
    assert!(titles().await.is_empty());
    send(week, "Print the week").await.unwrap();
    send(Uuid::now_v7(), "Start the robot vacuum").await.unwrap();
    until("the other request", || async { there().await.pop() }).await;
    assert_eq!(titles().await, ["Start the robot vacuum"]);
    kari.dismiss_home_request(one.id, false).await.unwrap();
    assert_eq!(titles().await, ["Start the robot vacuum", "Print the week"]);

    // Another text takes the place of what was there.
    send(week, "Print the month").await.unwrap();
    until("the new text", || async { there().await.into_iter().find(|one| one.title == "Print the month") }).await;
    assert_eq!(titles().await, ["Print the month", "Start the robot vacuum"]);
    assert_eq!(refusal(kari.dismiss_home_request(week, true).await.unwrap_err()), ProblemCode::NotFound);
}
