//! The wiki the way the apps see it.

mod common;

use common::{TestHub, connect, family, friends::until, hears, role};
use futures::StreamExt;
use hub_client::{
    Session,
    protocol::{
        Audience, Changed,
        activity::{Area, Filter},
        calendar::{EventDetails, NewCalendar, When},
        changes::{Change, How},
        homes::WIKI,
        search::{Find, Found},
        wiki::*,
    },
};
use serde_json::json;
use uuid::Uuid;

fn new_page(of: Audience, name: &str, text: &str) -> SaveWikiPage {
    SaveWikiPage {
        of,
        id: None,
        folder: "House".into(),
        name: name.into(),
        about: "What we know about it".into(),
        always: false,
        applies_to: None,
        private: of == Audience::Private,
        text: text.into(),
        version: 0,
        shown: vec![],
        sources: vec![],
    }
}

/// What somebody sends who has changed the text of a page.
fn changed(page: &WikiPage, from: &str, to: &str) -> SaveWikiPage {
    SaveWikiPage {
        id: Some(page.card.id),
        folder: page.card.folder.clone(),
        about: page.card.about.clone(),
        text: page.text.replace(from, to),
        version: page.version,
        shown: page.lines.iter().map(|line| line.number).collect(),
        sources: page.sources.iter().map(|source| source.id).collect(),
        ..new_page(page.card.of, &page.card.name, "")
    }
}

async fn names(session: &Session) -> Vec<String> {
    session.wiki().await.unwrap().into_iter().map(|card| card.name).collect()
}

async fn finds(session: &Session, text: &str) -> Vec<String> {
    let find = Find { text: text.into(), most: 10, ..Find::default() };
    session.find(&find).await.unwrap().finds.into_iter().map(|found| found.title).collect()
}

/// The wiki's part of Activity, the last change first.
async fn done(session: &Session) -> Vec<Change> {
    let activity = session.activity_in(Some(Area::Wiki), None, Filter::Everything).await.unwrap();
    activity.items.into_iter().flat_map(|item| item.changes).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_family_writes_together() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let mut news = anna.changes();
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    let boiler = new_page(Audience::Home, "Boiler", "Serviced in May\nThe valve is behind the panel");
    let boiler = emil.save_wiki_page(&boiler).await.unwrap().page;
    assert!(hears(&mut news, "wiki").await);
    assert_eq!(names(&anna).await, ["Boiler"]);
    assert_eq!(finds(&anna, "valve panel").await, ["Boiler"]);

    // Both have the same version in front of them.
    let hers = anna.wiki_page(Audience::Home, boiler.card.id).await.unwrap();
    anna.save_wiki_page(&changed(&hers, "May", "June")).await.unwrap();
    let saved = emil.save_wiki_page(&changed(&boiler, "the panel", "the white panel")).await.unwrap();
    assert!(saved.both.is_empty());
    let texts: Vec<&str> = saved.page.lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, ["Serviced in June", "The valve is behind the white panel"]);
    assert_eq!(saved.page.lines[0].by, Some(anna.me().await.unwrap().person.name));

    // What somebody writes for themselves is nobody else's business.
    let diary = new_page(Audience::Private, "Diary", "The surprise is in the attic");
    let diary = emil.save_wiki_page(&diary).await.unwrap().page;
    assert_eq!(names(&emil).await, ["Boiler", "Diary"]);
    assert_eq!(names(&anna).await, ["Boiler"]);
    assert_eq!(finds(&emil, "surprise attic").await, ["Diary"]);
    assert!(finds(&anna, "surprise attic").await.is_empty());
    for of in [Audience::Home, Audience::Private] {
        match anna.wiki_page(of, diary.card.id).await {
            Err(error) => assert!(error.is_not_found(), "{error}"),
            Ok(page) => panic!("{page:?}"),
        }
    }

    anna.remove_wiki_page(Audience::Home, boiler.card.id).await.unwrap();
    assert_eq!(names(&emil).await, ["Diary"]);
    let back = emil.go_back_in_wiki(Audience::Home, boiler.card.id, 1).await.unwrap();
    assert_eq!(back.lines[0].text, "Serviced in May");
    assert_eq!(done(&anna).await.len(), 5);
    assert_eq!(done(&emil).await.len(), 6, "Only Emil knows of the diary");
    hub.running.stop().await.unwrap();
}

/// What was done in the wiki is in Activity, and somebody can undo each of it there.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_in_the_wiki_can_be_undone() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let page = new_page(Audience::Home, "Boiler", "Serviced in May\nThe valve is behind the panel");
    let page = emil.save_wiki_page(&page).await.unwrap().page;
    let id = page.card.id;
    let texts = async || {
        let page = emil.wiki_page(Audience::Home, id).await.unwrap();
        (page.card.name, page.lines.into_iter().map(|line| line.text).collect::<Vec<_>>())
    };
    let renamed = SaveWikiPage { name: "Heating".into(), ..changed(&page, "May", "June") };
    anna.save_wiki_page(&renamed).await.unwrap();
    let hers = done(&emil).await.remove(0);
    assert_eq!(hers.by.as_ref().map(|by| by.name.as_str()), Some("Anna"));
    let thing = &hers.things[0];
    assert_eq!((thing.name.as_str(), thing.how, thing.source()), ("Heating", How::Changed, WIKI));
    let fields: Vec<&str> = thing.fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(fields, ["Name", "Text"]);
    // Edits from before Activity had them only know the account.
    let mut wiki = connect(&role(hub.folder.path(), "wiki", "hub_wiki")).await;
    sqlx::query("update edits set person = null").execute(&mut wiki).await.unwrap();
    for (change, who) in done(&emil).await.into_iter().zip([&anna, &emil]) {
        assert_eq!(change.by.unwrap().id, who.me().await.unwrap().person.id);
    }

    // As often as somebody wants, and it stays one line in Activity.
    let (before, after) = (("Boiler", "Serviced in May"), ("Heating", "Serviced in June"));
    for _ in 0..2 {
        assert_eq!(emil.undo_change(hers.id).await.unwrap().stayed, 0);
        let (name, lines) = texts().await;
        assert_eq!((name.as_str(), lines[0].as_str(), lines.len()), (before.0, before.1, 2));
        assert!(emil.undo_change(hers.id).await.is_err());
        let undone = emil.change(hers.id).await.unwrap().undone.unwrap();
        assert_eq!(undone.by.unwrap().id, emil.me().await.unwrap().person.id);
        emil.redo_change(hers.id).await.unwrap();
        let (name, lines) = texts().await;
        assert_eq!((name.as_str(), lines[0].as_str(), lines.len()), (after.0, after.1, 2));
    }
    assert_eq!(done(&emil).await.len(), 2);

    // What somebody has changed since stays.
    let now = emil.wiki_page(Audience::Home, id).await.unwrap();
    emil.save_wiki_page(&changed(&now, "June", "July")).await.unwrap();
    assert_eq!(anna.undo_change(hers.id).await.unwrap().stayed, 1);
    assert_eq!(
        texts().await,
        ("Boiler".into(), vec!["Serviced in July".into(), "The valve is behind the panel".into()])
    );

    // A deleted page comes back as it was, and undoing a new one deletes it.
    anna.remove_wiki_page(Audience::Home, id).await.unwrap();
    let gone = done(&emil).await.remove(0);
    assert_eq!(gone.things[0].how, How::Deleted);
    emil.undo_change(gone.id).await.unwrap();
    assert_eq!(texts().await.1[0], "Serviced in July");
    let new = emil.save_wiki_page(&new_page(Audience::Home, "Attic", "Cold in winter")).await.unwrap().page;
    let added = done(&emil).await.remove(0);
    assert_eq!((added.things[0].how, added.things[0].id), (How::Added, Some(new.card.id)));
    emil.undo_change(added.id).await.unwrap();
    assert_eq!(names(&anna).await, ["Boiler"]);
    emil.redo_change(added.id).await.unwrap();
    assert_eq!(names(&anna).await, ["Attic", "Boiler"]);
    hub.running.stop().await.unwrap();
}

/// What somebody has for themselves goes to others when they say so, and comes back.
#[tokio::test(flavor = "multi_thread")]
async fn people_choose_who_sees_a_page_or_a_memory() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let customers = new_page(Audience::Private, "Customers", "Nordlys has signed\nCall them in May");
    let page = emil.save_wiki_page(&customers).await.unwrap().page.card.id;
    let coffee = NewWikiMemo { of: Audience::Private, text: "Emil drinks oolong at work".into() };
    let memo = emil.add_wiki_memo(&coffee).await.unwrap().id;
    // One dialog of the app shows both, and says nothing to anybody else.
    let sharing = emil.sharing(WIKI, &page.to_string()).await.unwrap();
    assert_eq!((sharing.name.as_str(), sharing.audience, sharing.can_move), ("Customers", Audience::Private, true));
    assert!(sharing.ways.is_empty() && sharing.why_not.unwrap().contains("people at home"));
    assert_eq!(emil.sharing(WIKI, &memo.to_string()).await.unwrap().name, "Emil drinks oolong at work");
    for item in [page, memo] {
        assert!(anna.sharing(WIKI, &item.to_string()).await.unwrap_err().is_not_found());
        assert!(anna.show_to(WIKI, &item.to_string(), Audience::Home).await.unwrap_err().is_not_found());
    }

    let mut news = anna.changes();
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    let anna_id = anna.me().await.unwrap().person.id;
    let us = Audience::Circle(emil.choose_people(None, vec![anna_id]).await.unwrap().id);
    for item in [page, memo] {
        emil.show_to(WIKI, &item.to_string(), us).await.unwrap();
    }
    assert!(hears(&mut news, "wiki").await);
    let cards = anna.wiki().await.unwrap();
    assert!(cards.iter().any(|card| card.id == page && card.of == us), "{cards:?}");
    let seen = anna.wiki_page(us, page).await.unwrap();
    assert!(seen.lines.iter().all(|line| line.by.is_some()));
    until("Anna finds both", async || {
        let found = (finds(&anna, "nordlys signed").await, finds(&anna, "oolong").await);
        (found.0 == ["Customers"] && found.1.len() == 1).then_some(())
    })
    .await;
    let memos = anna.wiki_memos(None, None).await.unwrap();
    assert!(memos.iter().any(|one| one.id == memo && one.of == us));
    let shared = emil.shared_wiki_memos(None).await.unwrap();
    assert_eq!(shared.iter().map(|one| (one.id, one.of)).collect::<Vec<_>>(), [(memo, us)]);
    assert!(anna.shared_wiki_memos(None).await.unwrap().is_empty());
    assert!(!anna.sharing(WIKI, &memo.to_string()).await.unwrap().can_move, "Emil said it");
    assert!(anna.show_to(WIKI, &page.to_string(), Audience::Private).await.is_err());

    for item in [page, memo] {
        emil.show_to(WIKI, &item.to_string(), Audience::Private).await.unwrap();
    }
    assert!(names(&anna).await.is_empty() && anna.wiki_memos(None, None).await.unwrap().is_empty());
    assert!(done(&anna).await.iter().all(|change| change.things.iter().all(|thing| thing.kind != WIKI)));
    until("nobody finds them any more", async || {
        (finds(&anna, "nordlys signed").await.is_empty() && finds(&anna, "oolong").await.is_empty()).then_some(())
    })
    .await;
    until("Emil finds both", async || {
        (finds(&emil, "nordlys signed").await == ["Customers"] && !finds(&emil, "oolong").await.is_empty())
            .then_some(())
    })
    .await;
    hub.running.stop().await.unwrap();
}

/// What somebody finds who looks for a source for a page of these people, once it is there.
async fn source_for(session: &Session, page: Audience, text: &str) -> Found {
    let find = Find { text: text.into(), most: 10, source_for: Some(page), ..Find::default() };
    until(text, async || session.find(&find).await.unwrap().finds.into_iter().next()).await
}

/// Whatever the hub keeps can prove what a page says, and everybody who reads the page can open it.
#[tokio::test(flavor = "multi_thread")]
async fn anything_in_the_hub_can_be_a_source() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    // The assistant has made a table that nobody knew of, and a page for it.
    let mut home = hub.home().await;
    let made = "create table bottles (id uuid primary key default uuidv7(), name text, opened date, notes text,
                    shop_id uuid references entities);
                insert into screens (screen, name, code, why)
                    values (uuidv7(), 'Wine', 'const view = () => [String(sql`select from bottles`.length)]', 'New');";
    sqlx::raw_sql(made).execute(&mut home).await.unwrap();
    let row = "with shop as (insert into entities (kind, name) values ('shop', 'Corner shop') returning id)
               insert into bottles (name, opened, notes, shop_id)
                   select 'Barolo', '2026-02-03', 'Tastes of mushrooms', id from shop";
    sqlx::raw_sql(row).execute(&mut home).await.unwrap();
    let private = hub.running.private_homes().open(emil.me().await.unwrap().user_id).await.unwrap();
    private.home.announce_new_tables(&mut home).await.unwrap();
    let details = serde_json::from_value(json!({ "name": "Family", "color": "#3F7AE0" })).unwrap();
    let calendar = emil.add_calendar(&NewCalendar { audience: Audience::Home, details }).await.unwrap();
    let day = "2027-01-05".parse().unwrap();
    let when = When::Days { first: day, last: day };
    let event = json!({ "calendar": calendar.id, "title": "Chimney sweep", "when": when });
    let event: EventDetails = serde_json::from_value(event).unwrap();
    emil.add_event(&event).await.unwrap();
    let device = tempfile::tempdir().unwrap();
    for (name, says, audience) in [
        ("Stove.txt", "Burn only dry birch in the stove", Audience::Home),
        ("Salary.txt", "The bonus comes in March", Audience::Private),
    ] {
        let path = device.path().join(name);
        std::fs::write(&path, says).unwrap();
        emil.upload(&path, audience, None, |_| ()).await.unwrap();
    }
    let memo = NewWikiMemo { of: Audience::Home, text: "Grandma lights the candles on Friday".into() };
    emil.add_wiki_memo(&memo).await.unwrap();

    let mut sources = Vec::new();
    for (text, kind) in
        [("mushrooms", "bottles"), ("chimney sweep", "event"), ("dry birch", "file"), ("candles", "memo")]
    {
        let found = source_for(&emil, Audience::Home, text).await;
        assert_eq!(found.kind, kind);
        let thing = NewWikiSource::Thing { source: found.source.clone(), id: found.id };
        sources.push(emil.add_wiki_source(Audience::Home, &thing).await.unwrap());
        // Everything can be opened, also by whoever did not add it.
        let entry = anna.entry(&found.source, found.id).await.unwrap();
        assert_eq!(entry.about.title, found.title);
    }
    let web = NewWikiSource::Web { address: "wine.invalid/barolo".into() };
    sources.push(emil.add_wiki_source(Audience::Home, &web).await.unwrap());
    let text: Vec<String> = (1..=sources.len()).map(|n| format!("Fact {n} [^{n}]")).collect();
    let page = SaveWikiPage {
        sources: sources.iter().map(|source| source.id).collect(),
        ..new_page(Audience::Home, "Facts", &text.join("\n"))
    };
    let page = emil.save_wiki_page(&page).await.unwrap().page;
    let seen = anna.wiki_page(Audience::Home, page.card.id).await.unwrap();
    assert_eq!(seen.lines.len(), sources.len());
    for (line, source) in seen.lines.iter().zip(&sources) {
        let first = &seen.sources[line.sources[0].source as usize - 1];
        assert_eq!((first.id, first.thing, &first.address), (source.id, source.thing, &source.address));
    }

    // A row says what is in its columns, which page shows it, and which pages rest on it.
    let bottle = sources[0].thing.unwrap();
    let parts = anna.entry("home", bottle).await.unwrap().parts;
    let says: Vec<_> =
        parts.iter().map(|part| (part.name.as_deref().unwrap_or_default(), part.text.as_str())).collect();
    assert_eq!(says, [("opened", "2026-02-03"), ("notes", "Tastes of mushrooms"), ("shop", "Corner shop")]);
    let screens = anna.screens().await.unwrap();
    let wine = screens.iter().find(|screen| screen.name == "Wine").unwrap().id;
    assert_eq!(anna.screen_showing(bottle).await.unwrap(), Some(wine));
    assert_eq!(anna.screen_showing(Uuid::now_v7()).await.unwrap(), None);
    let rests_on = Find { kinds: vec!["wiki".into()], with: vec![bottle], most: 5, ..Find::default() };
    until("the page that rests on it", async || {
        let found = anna.find(&rests_on).await.unwrap().finds;
        found.first().map(|page| assert_eq!(page.title, "Facts"))
    })
    .await;

    // Nobody is offered what others on the page cannot see, or what the assistant wrote.
    let salary = source_for(&emil, Audience::Private, "bonus March").await;
    for (session, page, text) in [(&emil, Audience::Home, "bonus March"), (&anna, Audience::Private, "bonus March")] {
        let find = Find { text: text.into(), most: 10, source_for: Some(page), ..Find::default() };
        let found = session.find(&find).await.unwrap().finds;
        assert!(found.iter().all(|found| found.id != salary.id), "{found:?}");
    }
    assert!(anna.entry(&salary.source, salary.id).await.unwrap_err().is_not_found());
    let salary = NewWikiSource::Thing { source: salary.source, id: salary.id };
    let refused = emil.add_wiki_source(Audience::Home, &salary).await.unwrap_err().to_string();
    assert!(refused.contains("Share it first"), "{refused}");
    let find = Find { text: "Facts".into(), most: 10, source_for: Some(Audience::Home), ..Find::default() };
    assert!(emil.find(&find).await.unwrap().finds.iter().all(|found| found.kind != "wiki"));
    hub.running.stop().await.unwrap();
}
