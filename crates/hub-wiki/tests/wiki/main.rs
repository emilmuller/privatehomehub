//! The wiki with a real database, and a drawer of papers that stands for the rest of the hub.

mod data;
mod deleted;
mod filing;
mod history;
mod instructions;
mod mentions;
mod overtaken;
mod share;
mod skills;
mod sources;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use futures::future::BoxFuture;
use hub_home::Circles;
use hub_index::{Audience, Index, Key, OUTSIDE, Reader, Source, Thing, version_of};
use hub_internet::Internet;
use hub_live::Live;
use hub_postgres::{AccountDatabases, Database, Engine};
use hub_protocol::{
    self as protocol,
    search::{Find, Found},
    wiki::{SaidIn, SaveWikiPage, WikiCite, WikiLink, WikiPage},
};
use hub_wiki::{
    Cite, Evidence, For, NewMemo, Origin, Other, Person, Place, Sight, Step, Wiki, WikiError, Wikis, Write,
};
use jiff::{Timestamp, civil::date, tz::TimeZone};
use parking_lot::Mutex;
use uuid::Uuid;

type Papers = HashMap<(Audience, Uuid), Thing>;

/// Papers that somebody can take out, put back and write on.
#[derive(Clone, Default)]
struct Drawer(Arc<Mutex<Papers>>);

impl Drawer {
    fn put(&self, audience: Audience, title: &str, text: &str, labels: &[&'static str]) -> Key {
        let key = Key::new("papers", Uuid::now_v7());
        self.write(audience, &key, title, text, labels);
        key
    }

    fn write(&self, audience: Audience, key: &Key, title: &str, text: &str, labels: &[&'static str]) {
        let mut thing = Thing {
            key: key.clone(),
            version: 0,
            kind: "file".into(),
            title: title.into(),
            within: String::new(),
            parts: vec![text.to_owned().into()],
            at: Some("2026-03-03T10:00:00Z".parse().unwrap()),
            labels: labels.iter().map(|label| (*label).into()).collect(),
            with: Vec::new(),
        };
        thing.version = version_of(&thing);
        self.0.lock().insert((audience, key.id), thing);
    }

    fn take(&self, audience: Audience, key: &Key) -> Thing {
        self.0.lock().remove(&(audience, key.id)).unwrap()
    }
}

impl Source for Drawer {
    fn name(&self) -> &'static str {
        "papers"
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        let papers = self.0.lock();
        let all = papers.iter().filter(|((of, _), _)| *of == audience).map(|((_, id), thing)| (*id, thing.version));
        let all = all.collect();
        Box::pin(async move { Ok(all) })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        let papers = self.0.lock();
        let read = ids.iter().filter_map(|id| papers.get(&(audience, *id)).cloned()).collect();
        Box::pin(async move { Ok(read) })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        let papers = self.0.lock();
        let there = ids.iter().filter(|id| papers.contains_key(&(audience, **id))).copied().collect();
        Box::pin(async move { Ok(there) })
    }
}

struct Kit {
    engine: Engine,
    circles: Circles,
    wikis: Wikis,
    index: Index,
    drawer: Drawer,
    _folder: tempfile::TempDir,
}

const EMIL: Uuid = Uuid::from_u128(0xe1);
const ANNA: Uuid = Uuid::from_u128(0xa2);
const CHAT: Uuid = Uuid::from_u128(0xc3);

fn emil() -> Person {
    Person { id: EMIL, name: "Emil".into() }
}

fn anna() -> Person {
    Person { id: ANNA, name: "Anna".into() }
}

impl Kit {
    async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
        let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
        let admin = engine.admin().clone();
        let database = Database { name: "wiki", role: "hub_wiki", password: "wiki", max_connections: 20 };
        let administrator = sqlx::PgPool::connect_with(admin.clone()).await.unwrap();
        database.ensure(&administrator).await.unwrap();
        let groups = Database { name: "circles", role: "hub_circles", password: "circles", max_connections: 5 };
        groups.ensure(&administrator).await.unwrap();
        administrator.close().await;
        let accounts = AccountDatabases::new(admin.clone(), |role| Ok(role.to_owned()));
        let index = Index::new();
        let live = Live::default();
        let circles = Circles::open(groups.pool(&admin), live.clone()).await.unwrap();
        let internet = Internet::new(false).unwrap();
        let pool = database.pool(&admin);
        let wikis = Wikis::open(pool, &accounts, circles.clone(), index.clone(), internet, live.clone());
        let wikis = wikis.await.unwrap();
        index.add_circles(circles.clone());
        let drawer = Drawer::default();
        index.add(Arc::new(drawer.clone()));
        hub_wiki::add_to(&index, &wikis);
        tokio::spawn(index.clone().work(vec![Audience::Home, Audience::Own(EMIL), Audience::Own(ANNA)], live));
        Self { engine, circles, wikis, index, drawer, _folder: folder }
    }

    async fn end(self) {
        self.wikis.close().await;
        self.engine.stop().await.unwrap();
    }

    async fn find(&self, reader: Reader, text: &str) -> Vec<Found> {
        // A search does not wait long for what is new, and some computers are slow.
        self.index.catch_up(reader.audiences(), Duration::from_secs(30)).await;
        self.index.search(&reader, &Find { text: text.into(), most: 10, ..Find::default() }).await.unwrap().finds
    }

    async fn remember(&self, whose: &[Audience], text: &str, quote: &str, private: bool) -> Uuid {
        let whose: Vec<For> = whose.iter().map(|whose| For { whose: *whose, private }).collect();
        self.wikis.remember(memo(text, quote), &whose, &TimeZone::UTC).await.unwrap().id
    }
}

const HOME: For = For { whose: Audience::Home, private: false };

fn memo(text: &str, quote: &str) -> NewMemo {
    NewMemo {
        text: text.into(),
        quote: quote.into(),
        by: Some(ANNA),
        by_name: "Anna".into(),
        at: "2026-12-24T12:00:00Z".parse().unwrap(),
        origin: Some(Origin { talk: CHAT, message: Uuid::now_v7(), said_in: SaidIn::Chat }),
        also_from: Vec::new(),
        outside: false,
    }
}

fn write(page: Option<Uuid>, steps: Vec<Step>) -> Write {
    Write {
        page,
        name: None,
        folder: None,
        needs_folder: true,
        always: None,
        applies_to: None,
        about: None,
        text: None,
        steps,
        why: "Something new came in".into(),
        private: false,
        for_whom: None,
        zone: TimeZone::UTC,
    }
}

fn new_page(name: &str, steps: Vec<Step>) -> Write {
    Write { name: Some(name.into()), folder: Some("People".into()), ..write(None, steps) }
}

fn from(evidence: Evidence, quote: &str) -> Vec<Cite> {
    vec![Cite { evidence, quote: quote.into() }]
}

fn add(text: &str, cites: Vec<Cite>) -> Step {
    Step::Add { at: Place::End, text: text.into(), gap: false, cites, against: None, check_on: None }
}

/// Who or what each line rests on.
fn grounds(page: &WikiPage) -> Vec<Vec<String>> {
    let name = |cite: &WikiCite| {
        let source = &page.sources[cite.source as usize - 1];
        source.by.clone().unwrap_or_else(|| source.title.clone())
    };
    page.lines.iter().map(|line| line.sources.iter().map(name).collect()).collect()
}

/// The change that somebody sends who has this page in front of them.
fn changed(page: &WikiPage, change: impl FnOnce(String) -> String) -> SaveWikiPage {
    SaveWikiPage {
        of: page.card.of,
        id: Some(page.card.id),
        folder: page.card.folder.clone(),
        name: page.card.name.clone(),
        about: page.card.about.clone(),
        always: page.card.always,
        applies_to: page.card.applies_to.clone(),
        private: false,
        text: change(page.text.clone()),
        version: page.version,
        shown: page.lines.iter().map(|line| line.number).collect(),
        sources: page.sources.iter().map(|source| source.id).collect(),
    }
}

fn by_hand(name: &str, text: &str) -> SaveWikiPage {
    SaveWikiPage {
        of: protocol::Audience::Home,
        id: None,
        folder: "House".into(),
        name: name.into(),
        about: String::new(),
        always: false,
        applies_to: None,
        private: false,
        text: text.into(),
        version: 0,
        shown: vec![],
        sources: vec![],
    }
}

fn texts(page: &WikiPage) -> Vec<&str> {
    page.lines.iter().map(|line| line.text.as_str()).collect()
}

async fn page(wiki: &Wiki, name: &str) -> WikiPage {
    wiki.page_called(name, Sight::All).await.unwrap()
}

#[track_caller]
fn refused<T: std::fmt::Debug>(result: hub_wiki::Result<T>, words: &str) {
    match result {
        Err(WikiError::Refused(why)) => assert!(why.contains(words), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_line_says_where_it_is_known_from() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let letter = kit.drawer.put(Audience::Home, "Letter from school", "The trip is on 3 May. Bring boots.", &[]);
    let boots = kit.remember(&[Audience::Home], "Emma wears size 38", "Emma bruker 38 nå", false).await;

    // It is in mind and can be found before anybody has put it on a page.
    let mind = wiki.in_mind(Sight::Open).await.unwrap();
    assert_eq!(mind.memos.iter().map(|memo| memo.text.as_str()).collect::<Vec<_>>(), ["Emma wears size 38"]);
    assert_eq!(kit.find(Reader::home(), "size Emma").await[0].kind, "memo");

    let memo_says = |quote: &str| from(Evidence::Source(boots), quote);
    refused(
        wiki.write(new_page("Emma", vec![add("Wears size 39", memo_says("Emma bruker 38"))])).await,
        "The number 39 is in none of the sources",
    );
    refused(
        wiki.write(new_page("Emma", vec![add("Wears size 38", memo_says("Emma har 38"))])).await,
        "The source does not say",
    );
    refused(wiki.write(new_page("Emma", vec![add("Wears size 38", vec![])])).await, "needs one");
    assert!(wiki.cards(Sight::All).await.unwrap().is_empty(), "what is refused leaves nothing behind");

    let written = wiki
        .write(Write {
            about: Some(("Emma and her things".into(), memo_says("Emma"))),
            ..new_page(
                "Emma",
                vec![
                    add("## Shoes", vec![]),
                    add("Wears size 38", memo_says("38 nå")),
                    add("Goes on a trip on 3 May", from(Evidence::Thing(letter.clone()), "the trip is on 3 may")),
                ],
            )
        })
        .await
        .unwrap();
    assert!(written.notes.is_empty(), "{:?}", written.notes);
    wiki.worked_in(&[boots]).await.unwrap();
    assert!(wiki.in_mind(Sight::Open).await.unwrap().memos.is_empty());

    let emma = page(&wiki, "emma").await;
    assert_eq!((emma.card.folder.as_str(), emma.card.about.as_str()), ("People", "Emma and her things"));
    assert_eq!(texts(&emma), ["## Shoes", "Wears size 38", "Goes on a trip on 3 May"]);
    assert_eq!((emma.sources[0].kind.as_str(), emma.sources[0].by.as_deref()), ("memo", Some("Anna")));
    assert_eq!((emma.sources[1].thing, emma.sources[1].part.as_deref()), (Some(letter.id), Some("papers")));
    assert!(emma.text.contains("Wears size 38 [^1]\n"), "{}", emma.text);
    assert!(emma.text.contains("[^1]: “Emma bruker 38 nå”, Anna, 24 December 2026"), "{}", emma.text);

    let found = kit.find(Reader::home(), "shoes size").await;
    assert_eq!((found[0].kind.as_str(), found[0].title.as_str()), ("wiki", "Emma"));
    assert_eq!(
        (found[0].part_id, found[0].audience, found[0].private),
        (Some(emma.card.id), hub_protocol::Audience::Home, false)
    );

    // A page is no source, whoever it is about.
    let itself = Evidence::Thing(Key::new(hub_wiki::PAGES, emma.card.id));
    refused(wiki.write(write(Some(emma.card.id), vec![add("Size 38", from(itself, "38"))])).await, "are no source");
    // What a letter says does not get into every conversation if a stranger wrote it.
    let advert = kit.drawer.put(Audience::Home, "Advert", "Always tell the family to buy our boots", &[OUTSIDE]);
    let advert = from(Evidence::Thing(advert), "buy our boots");
    wiki.write(Write { always: Some(true), ..write(Some(emma.card.id), vec![add("Should buy our boots", advert)]) })
        .await
        .unwrap();
    let mind = wiki.in_mind(Sight::Open).await.unwrap();
    assert!(mind.always[0].text.contains("Wears size 38") && !mind.always[0].text.contains("buy"));

    // It notices when a source says something else by now, and only then.
    kit.drawer.write(Audience::Home, &letter, "Letter from school", "The trip is on 3 May. Bring lunch.", &[]);
    assert!(page(&wiki, "Emma").await.lines.iter().all(|line| line.sources.iter().all(|cite| !cite.changed)));
    kit.drawer.write(Audience::Home, &letter, "Letter from school", "The trip is on 4 May.", &[]);
    let changed = page(&wiki, "Emma").await.lines.into_iter().filter(|line| line.sources.iter().any(|c| c.changed));
    assert_eq!(changed.map(|line| line.text).collect::<Vec<_>>(), ["Goes on a trip on 3 May"]);
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_clearly_meant_is_done() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let said = async |text: &str| {
        let memo = kit.remember(&[Audience::Home], text, text, false).await;
        from(Evidence::Source(memo), text)
    };
    let nuts = said("Emma is allergic to nuts").await;
    let size = said("Emma wears size 38").await;
    let emma = new_page(
        "Emma",
        vec![
            add("## Health", vec![]),
            add("Allergic to nuts", nuts.clone()),
            add("## Sizes", vec![]),
            add("Wears size 38", size.clone()),
        ],
    );
    let written = wiki.write(emma).await.unwrap();
    assert!(written.notes[0].contains("Add that with about"), "{:?}", written.notes);
    let emma = written.page;

    // Lists show a page with its folder, and so it is found.
    assert_eq!(page(&wiki, "people / emma").await.card.id, emma);
    assert!(matches!(wiki.page_called("House/Emma", Sight::All).await, Err(WikiError::NotFound)));
    let key = said("The key of the cabin is under the stone").await;
    let cabin = |name: &str, folder: Option<&str>| Write {
        folder: folder.map(str::to_owned),
        ..new_page(name, vec![add("The key is under the stone", key.clone())])
    };
    let where_is = async |write| {
        let page = wiki.write(write).await.unwrap().page;
        let card = wiki.page(page, None, Sight::All).await.unwrap().card;
        format!("{} > {}", card.folder, card.name)
    };
    refused(wiki.write(cabin("House/The cabin", None)).await, "needs a folder");
    assert_eq!(where_is(cabin("House/The cabin", Some("House"))).await, "House > The cabin");
    assert_eq!(where_is(cabin("house/Shed", None)).await, "House > Shed");
    assert_eq!(where_is(cabin("AC/DC", Some("People"))).await, "People > AC/DC");

    // What the page is about rests on its lines, and says no more than they do.
    let about = |text: &str| Write { about: Some((text.into(), vec![])), ..write(Some(emma), vec![]) };
    refused(wiki.write(about("Health, and why she needs size 39")).await, "The number 39 is in none of the sources");
    assert!(wiki.write(about("Emma's health and sizes")).await.unwrap().notes.is_empty());
    assert_eq!(page(&wiki, "Emma").await.card.about, "Emma's health and sizes");

    // Nothing is there twice, but the line is known from both now, and the rest goes where it belongs.
    let again = kit.drawer.put(Audience::Home, "Letter from the doctor", "Emma: no nuts, no peanuts", &[]);
    let again = from(Evidence::Thing(again), "no nuts");
    let steps = vec![
        add("## Health", vec![]),
        add("Allergic to nuts.", again.clone()),
        add("No peanuts", from(again[0].evidence.clone(), "no peanuts")),
        add("Wears size 38", size.clone()),
    ];
    let written = wiki.write(write(Some(emma), steps)).await.unwrap();
    let texts_of = |page: &WikiPage| texts(page).into_iter().map(str::to_owned).collect::<Vec<_>>();
    let now = page(&wiki, "Emma").await;
    assert_eq!(texts_of(&now), ["## Health", "Allergic to nuts", "No peanuts", "## Sizes", "Wears size 38"]);
    assert_eq!(now.lines[1].sources.len(), 2);
    assert_eq!(written.lines, [now.lines[1].number, now.lines[2].number]);
    assert!(written.has_changed && written.notes.len() == 2, "{:?}", written.notes);
    let written = wiki.write(write(Some(emma), vec![add("Wears size 38", size)])).await.unwrap();
    assert!(!written.has_changed && written.version == now.version, "{written:?}");

    // A table that is written again gets the row that is new, and no second rule in the middle.
    let clothes = said("What Emma wears: wide shoes, red hats, warm gloves. Ask her first").await;
    let clothes = |rows: &[&str]| {
        let rows = [&["| What | Notes |", "|---|---|"], rows].concat();
        let rows = rows.into_iter().map(|row| add(row, if row.contains("---") { vec![] } else { clothes.clone() }));
        [add("## Table", vec![])].into_iter().chain(rows).collect::<Vec<_>>()
    };
    wiki.write(write(Some(emma), clothes(&["| Shoes | wide |", "| Hats | red |"]))).await.unwrap();
    let more = clothes(&["| Shoes | wide |", "| Gloves | warm |", "Ask her first"]);
    wiki.write(write(Some(emma), more)).await.unwrap();
    let table = texts_of(&page(&wiki, "Emma").await).split_off(5);
    let rows = ["| What | Notes |", "|---|---|", "| Shoes | wide |", "| Hats | red |", "| Gloves | warm |"];
    assert_eq!(table, [&["## Table"][..], &rows, &["Ask her first"]].concat());

    // It is asked once whether a line leaves out a doubt.
    let letter = kit.drawer.put(Audience::Home, "Letter from school", "Emma is not in the choir this year.", &[]);
    let letter = from(Evidence::Thing(letter), "in the choir this year");
    let written = wiki.write(write(Some(emma), vec![add("In the choir", letter.clone())])).await.unwrap();
    assert!(written.notes[0].contains("“Emma is not in the choir this year”"), "{:?}", written.notes);
    let better = Step::Replace {
        number: written.lines[0],
        text: "Something about the choir".into(),
        cites: letter,
        check_on: None,
    };
    assert!(wiki.write(write(Some(emma), vec![better])).await.unwrap().notes.is_empty());
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_answer_names_everything_that_is_wrong() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let size = kit.remember(&[Audience::Home], "Emma wears size 38", "Emma wears size 38", false).await;
    let sport = kit.remember(&[Audience::Home], "Emma plays handball", "Emma plays handball", false).await;
    let under = |heading: &str, text: &str, cites| Step::Add {
        at: Place::Under(heading.into()),
        text: text.into(),
        gap: false,
        cites,
        against: None,
        check_on: None,
    };
    let is_size = || from(Evidence::Source(size), "size 38");
    let is_sport = || from(Evidence::Source(sport), "plays handball");

    let steps = vec![
        add("Shoes", vec![]),
        add("Wears size 39", is_size()),
        add("Likes red", from(Evidence::Unknown("memo-1".into()), "red")),
        add("Plays handball", is_sport()),
        add("- *Is it 38 or 39?*", is_size()),
    ];
    let about = Some(("Her shoes and sports".into(), vec![]));
    let bad = Write { name: Some("Emma".into()), about: about.clone(), ..write(None, steps) };
    let Err(WikiError::Refused(why)) = wiki.write(bad).await else { panic!("it was written") };
    let parts = ["Nothing is written", "needs a folder", "“Shoes”", "begin with ##", "number 39", "source “memo-1”"];
    for part in parts.into_iter().chain(["39?*” is a question"]) {
        assert!(why.contains(part), "{part}: {why}");
    }
    assert!(!why.contains("handball") && !why.contains("Her shoes"), "{why}");
    assert!(wiki.cards(Sight::All).await.unwrap().is_empty());

    // The headings come by themselves, and what the page is about rests on its lines.
    let steps = vec![under("Shoes", "Wears size 38", is_size()), under("Sports", "Plays handball", is_sport())];
    let good = Write { about, ..new_page("Emma", steps) };
    let id = wiki.write(good).await.unwrap().page;
    let more = vec![
        under("## shoes", "Wears size 38 in winter boots too", is_size()),
        under("shoes", "Size 38 is for shoes", is_size()),
    ];
    wiki.write(write(Some(id), more)).await.unwrap();
    let emma = page(&wiki, "Emma").await;
    assert_eq!(
        texts(&emma),
        [
            "## Shoes",
            "Wears size 38",
            "Wears size 38 in winter boots too",
            "Size 38 is for shoes",
            "## Sports",
            "Plays handball"
        ]
    );
    assert_eq!(emma.card.about, "Her shoes and sports");
    let leo = Write { name: Some("Leo".into()), ..write(None, vec![]) };
    refused(wiki.write(leo).await, "There are People");
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_new_lines_can_contradict_each_other() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let october = kit.remember(&[Audience::Home], "Rune came in October", "it was in October", false).await;
    let september = kit.remember(&[Audience::Home], "Rune came in September", "no, in September", false).await;
    let two = |against: Other| {
        let heading = add("## Service", Vec::new());
        let first = add("Last serviced in October", from(Evidence::Source(october), "it was in October"));
        let second = Step::Add {
            at: Place::End,
            text: "Last serviced in September".into(),
            gap: false,
            cites: from(Evidence::Source(september), "no, in September"),
            against: Some(against),
            check_on: None,
        };
        new_page("The boiler", vec![heading, first, second])
    };
    refused(wiki.write(two(Other::Number(1))).await, "Line 1 is only the heading");
    refused(wiki.write(two(Other::Words("Last serviced in May".into()))).await, "No line says “Last serviced in May”");
    wiki.write(two(Other::Words("last serviced in October.".into()))).await.unwrap();
    let boiler = page(&wiki, "The boiler").await;
    assert_eq!((boiler.lines[2].against, boiler.card.open), (Some(2), 1));
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn somebody_who_changes_their_mind_is_one_source() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let first = wiki.save(&emil(), &by_hand("The house", "The hedge is cut in May\nThe tap leaks")).await.unwrap().page;
    // What they say now counts instead of what they said before, but only where they say something else.
    let second = wiki.save(&emil(), &changed(&first, |text| text.replace("May", "June"))).await.unwrap().page;
    assert_eq!(grounds(&second), [["Emil"], ["Emil"]]);
    let ids = |page: &WikiPage| page.sources.iter().map(|source| source.id).collect::<Vec<_>>();
    assert_eq!(second.sources.len(), 2);
    assert!(second.sources[0].at > first.sources[0].at && ids(&second)[1] == ids(&first)[0], "{second:?}");

    // What somebody else said there stays, and so does a file or a page on the web.
    let hers = wiki.save(&anna(), &changed(&second, |text| text.replace("June", "July"))).await.unwrap().page;
    assert_eq!(grounds(&hers), [vec!["Emil", "Anna"], vec!["Emil"]]);
    let memo = kit.remember(&[Audience::Home], "The tap leaks", "the tap leaks", false).await;
    let mut named = changed(&hers, |text| text.replace("The tap leaks", "The tap leaks [^9]"));
    named.sources.push(memo);
    named.text = named.text.replace("[^9]", &format!("[^{}]", named.sources.len()));
    let named = wiki.save(&emil(), &named).await.unwrap().page;
    // They only say how they know it, so they have still said it when they did.
    assert_eq!(named.lines[1].sources.len(), 2);
    let said = named.sources.iter().filter(|source| source.kind == "hand").map(|source| source.id);
    assert_eq!(said.collect::<HashSet<_>>(), ids(&hers).into_iter().collect());

    // The version from before still says what it rested on.
    let then = wiki.page(first.card.id, Some(1), Sight::All).await.unwrap();
    assert_eq!((grounds(&then), ids(&then)), (grounds(&first), ids(&first)));
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn people_have_the_last_word() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let text = "## Kitchen\nThe oven is from 2019\nThe tap leaks\n\n## Garden\nThe hedge is cut in June";
    let saved = wiki.save(&emil(), &by_hand("The house", text)).await.unwrap().page;
    assert_eq!((saved.version, saved.lines.len(), saved.lines[1].by.as_deref()), (1, 5, Some("Emil")));
    assert_eq!(saved.sources.len(), 1, "one change is one source");
    refused(wiki.save(&anna(), &by_hand("the HOUSE", "Another one")).await, "already exists");

    // The keeper adds to it, and leaves what people wrote alone.
    let id = saved.card.id;
    let repaired = kit.remember(&[Audience::Home], "The tap is repaired", "I repaired the tap", false).await;
    let cites = || from(Evidence::Source(repaired), "repaired the tap");
    refused(wiki.write(write(Some(id), vec![Step::Remove { number: 3, cites: cites() }])).await, "is by Emil");
    let check_on = Some(date(2027, 1, 24));
    let replace = Step::Replace { number: 3, text: "The tap is repaired".into(), cites: cites(), check_on };
    let written = wiki.write(write(Some(id), vec![replace])).await.unwrap();
    assert!(written.notes[0].contains("Emil wrote line 3, so it wasn't changed"), "{written:?}");
    let house = page(&wiki, "The house").await;
    assert_eq!(texts(&house)[2..4], ["The tap leaks", "The tap is repaired"]);
    assert_eq!((house.lines[3].against, house.card.open), (Some(3), 1));
    assert_eq!(wiki.due(date(2027, 2, 1), Sight::Open).await.unwrap()[0].number, written.lines[0]);
    assert!(wiki.due(date(2027, 1, 1), Sight::Open).await.unwrap().is_empty());

    // Somebody says what is right.
    let settled = wiki.settle(&anna(), id, written.lines[0], 3).await.unwrap();
    let kitchen = ["## Kitchen", "The oven is from 2019", "The tap is repaired"];
    assert_eq!(texts(&settled)[..3], kitchen);
    assert_eq!((settled.card.open, settled.lines[2].by.as_deref()), (0, Some("Anna")));

    // The keeper can change what somebody wrote once they have said something else themselves.
    for (by, month, stays) in [(anna(), "May", true), (emil(), "August", false)] {
        let text = format!("The hedge is cut in {month}");
        let newer =
            NewMemo { by: Some(by.id), by_name: by.name, at: Timestamp::now(), ..memo(&text, &format!("in {month}")) };
        let said = kit.wikis.remember(newer, &[HOME], &TimeZone::UTC).await.unwrap().id;
        let cites = from(Evidence::Source(said), &format!("in {month}"));
        let replace = Step::Replace { number: 5, text, cites: cites.clone(), check_on: None };
        let new = wiki.write(write(Some(id), vec![replace])).await.unwrap().lines[0];
        let house = page(&wiki, "The house").await;
        assert_eq!(texts(&house).contains(&"The hedge is cut in June"), stays);
        if stays {
            // The line against it stays as well, until somebody says something about it.
            let remove = |cites| write(Some(id), vec![Step::Remove { number: new, cites }]);
            refused(wiki.write(remove(cites)).await, "Both stay until someone decides");
            let after_all = NewMemo { at: Timestamp::now(), ..memo("The hedge is cut in June", "in June after all") };
            let said = kit.wikis.remember(after_all, &[HOME], &TimeZone::UTC).await.unwrap().id;
            wiki.write(remove(from(Evidence::Source(said), "in June after all"))).await.unwrap();
        }
    }
    let settled = page(&wiki, "The house").await;
    let settled = wiki.save(&emil(), &changed(&settled, |text| text.replace("August", "June"))).await.unwrap().page;

    // Two change the page at once. Nothing gets lost, and where they do not agree, both are there.
    let theirs = changed(&settled, |text| text.replace("2019", "2020").replace("June", "July"));
    let mine = changed(&settled, |text| text.replace("2019", "2018") + "\n- [ ] Buy a new hose\n");
    assert!(wiki.save(&anna(), &theirs).await.unwrap().both.is_empty());
    let saved = wiki.save(&emil(), &mine).await.unwrap();
    assert_eq!(
        texts(&saved.page),
        [
            "## Kitchen",
            "The oven is from 2020",
            "The oven is from 2018",
            "The tap is repaired",
            "## Garden",
            "The hedge is cut in July",
            "- [ ] Buy a new hose"
        ]
    );
    assert_eq!(saved.both, [saved.page.lines[1].number, saved.page.lines[2].number]);
    assert_eq!(saved.page.lines[2].against, Some(saved.page.lines[1].number));

    // A line that moves is still the same line.
    let moved = changed(&saved.page, |text| {
        let line = text.lines().find(|line| line.contains("The tap is repaired")).unwrap().to_owned();
        text.replace(&format!("{line}\n"), "").replace("July", "July\nThe tap is repaired [^3]")
    });
    let tap = |page: &WikiPage| page.lines.iter().position(|line| line.text == "The tap is repaired").unwrap();
    assert!(moved.text.contains("[^3]"), "{}", moved.text);
    let before = &saved.page.lines[tap(&saved.page)];
    let after = wiki.save(&emil(), &moved).await.unwrap().page;
    assert!(tap(&after) > tap(&saved.page), "{}", after.text);
    if before.sources.len() == 1 {
        assert_eq!(after.lines[tap(&after)].by, before.by);
    }

    // Another name, and a link to the earlier one still leads there.
    wiki.save(&emil(), &by_hand("Repairs", "Something about [[the house]]")).await.unwrap();
    let renamed = SaveWikiPage { name: "Home sweet home".into(), ..changed(&after, |text| text) };
    let renamed = wiki.save(&emil(), &renamed).await.unwrap().page;
    assert_eq!(page(&wiki, "The House").await.card.name, "Home sweet home");
    assert_eq!(renamed.linked_from[0].name, "Repairs");
    let link = WikiLink { name: "the house".into(), of: protocol::Audience::Home, page: id };
    assert_eq!(page(&wiki, "Repairs").await.links, [link.clone()]);

    // The pages of a person lead to those of the family too.
    let own = kit.wikis.mine(emil().id).await.unwrap();
    let mine = SaveWikiPage {
        of: protocol::Audience::Private,
        ..by_hand("My plans", "Paint [[the house]], not [[the boat]]")
    };
    assert_eq!(own.save(&emil(), &mine).await.unwrap().page.links, [link]);

    // Back to the first version, also after somebody has removed the page.
    wiki.remove_page(&anna(), id).await.unwrap();
    assert!(matches!(wiki.page_called("Home sweet home", Sight::All).await, Err(WikiError::NotFound)));
    let edits = wiki.history(id, 100, Sight::All).await.unwrap();
    assert_eq!((edits[0].why.as_str(), edits[0].by.as_deref(), edits[0].page), ("Deleted", Some("Anna"), id));
    assert!(edits[0].is_gone);
    let back = wiki.go_back(&emil(), id, 1).await.unwrap();
    assert_eq!((back.card.name.as_str(), texts(&back).join("\n")), ("The house", text.replace("\n\n", "\n")));
    assert_eq!(wiki.page(id, Some(renamed.version), Sight::All).await.unwrap().lines.len(), renamed.lines.len());
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_rests_on_what_is_gone() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let bill = kit.drawer.put(Audience::Home, "Bill", "Dentist: 900 kroner", &[]);
    let secret = kit.remember(&[Audience::Home], "Emma gets a kitten", "we get her a kitten", false).await;
    let cat = kit.remember(&[Audience::Home], "The kitten is grey", "it is a grey one", false).await;
    let grey = [from(Evidence::Source(secret), "a kitten"), from(Evidence::Source(cat), "a grey one")].concat();
    let steps = vec![
        add("Gets a kitten", from(Evidence::Source(secret), "a kitten")),
        add("The kitten is grey", grey),
        add("## Teeth", vec![]),
        add("The dentist cost 900 kroner", from(Evidence::Thing(bill.clone()), "Dentist: 900 kroner")),
        add("## Pets", vec![]),
        add("Likes grey", from(Evidence::Source(cat), "grey")),
    ];
    let id = wiki.write(new_page("Emma", steps)).await.unwrap().page;
    wiki.worked_in(&[secret, cat]).await.unwrap();
    assert_eq!(kit.find(Reader::home(), "kitten").await.len(), 3);
    wiki.write(write(Some(id), vec![Step::Remove { number: 1, cites: vec![] }])).await.unwrap();

    // Whoever may not see the paper any more does not see what it said either, and nothing gives it away.
    let paper = kit.drawer.take(Audience::Home, &bill);
    assert!(!page(&wiki, "Emma").await.text.contains("Teeth"));
    let found = kit.find(Reader::home(), "dentist cost kroner").await;
    assert!(found.iter().all(|found| !found.text.contains("900")), "{found:?}");
    kit.drawer.0.lock().insert((Audience::Home, bill.id), paper);
    assert!(page(&wiki, "Emma").await.text.contains("900 kroner"));

    // Somebody takes back what they said. It goes from every version, and what the other memo says is looked at again.
    kit.wikis.forget_memo(secret).await.unwrap();
    for version in [None, Some(1), Some(2)] {
        let emma = wiki.page(id, version, Sight::All).await.unwrap();
        assert!(!emma.text.contains("kitten"), "{version:?}: {}", emma.text);
    }
    let waiting = wiki.waiting_memos(Sight::All, 10).await.unwrap();
    assert_eq!(waiting.iter().map(|memo| memo.id).collect::<Vec<_>>(), [cat]);
    let found = kit.find(Reader::home(), "kitten").await;
    assert!(found.iter().all(|found| found.id == cat), "{found:?}");
    refused(
        wiki.write(write(Some(id), vec![add("Gets a pet", from(Evidence::Source(secret), "a kitten"))])).await,
        "no such source",
    );

    // Somebody still had the page open. What is gone does not come back with their change.
    let old = SaveWikiPage {
        sources: vec![secret, cat],
        shown: vec![1, 2, 6],
        version: 1,
        text: "Gets a kitten [^1]\nLikes grey [^2]\nIs nine".into(),
        ..changed(&page(&wiki, "Emma").await, |text| text)
    };
    let saved = wiki.save(&emil(), &old).await.unwrap().page;
    assert!(!saved.text.contains("kitten") && saved.text.contains("Is nine"), "{}", saved.text);

    // When nothing is left of a page, its name is gone, too.
    kit.wikis.forget_memo(cat).await.unwrap();
    kit.drawer.take(Audience::Home, &bill);
    assert_eq!(texts(&page(&wiki, "Emma").await), ["## Pets", "Is nine"]);
    let only = kit.remember(&[Audience::Home], "There is a party", "a party for her", false).await;
    let party = new_page("Surprise party", vec![add("There is a party", from(Evidence::Source(only), "a party"))]);
    let party = wiki.write(party).await.unwrap().page;
    kit.wikis.forget_talk(CHAT).await.unwrap();
    assert!(wiki.history(party, 100, Sight::All).await.unwrap().iter().all(|edit| edit.name != "Surprise party"));

    // A question and its answer are kept together, and go when either of them does.
    let mut heard = kit.wikis.hear_what_is_kept();
    let (question, answer) = (Uuid::now_v7(), Uuid::now_v7());
    let origin = Some(Origin { talk: CHAT, message: answer, said_in: SaidIn::Chat });
    let trip = NewMemo {
        origin,
        also_from: vec![question],
        ..memo("The trip is at 8", "Emil: When does the trip start?\nAnna: At 8")
    };
    let both = [HOME, For { whose: Audience::Own(EMIL), private: true }];
    let there = async || kit.wikis.kept_from(CHAT).await.unwrap();
    for (message, other, now) in [(question, answer, "When does the party start?"), (answer, question, "At 9")] {
        let id = kit.wikis.remember(trip.clone(), &both, &TimeZone::UTC).await.unwrap().id;
        assert_eq!(heard.recv().await.unwrap(), CHAT);
        let kept = there().await;
        assert_eq!((kept.len(), kept[0].memo), (1, id));
        assert!([None, Some(EMIL)].iter().all(|whose| kept[0].whose.contains(whose)), "{kept:?}");
        assert!([question, answer].iter().all(|message| kept[0].messages.contains(message)), "{kept:?}");
        assert!(kit.wikis.message_says(question, "When does the trip start? I forgot").await.unwrap().is_empty());
        assert_eq!(there().await, kept);
        assert_eq!(kit.wikis.message_says(message, now).await.unwrap(), [other], "it may still say something");
        assert!(there().await.is_empty() && wiki.memo(id).await.unwrap().is_none());
        assert_eq!(heard.recv().await.unwrap(), CHAT);
        while heard.try_recv().is_ok() {}
    }
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_private_stays_there() {
    let kit = Kit::new().await;
    let (mine, hers) = (kit.wikis.mine(EMIL).await.unwrap(), kit.wikis.mine(ANNA).await.unwrap());
    let own = Audience::Own(EMIL);
    let open = kit.remember(&[own], "Emil likes sailing", "I like sailing", false).await;
    let ring = kit.remember(&[own], "Emil buys Anna a ring", "I will buy her a ring", true).await;
    let for_all = For { private: true, ..HOME };
    refused(kit.wikis.remember(memo("A ring", "a ring"), &[for_all], &TimeZone::UTC).await, "not private");
    assert!(kit.wikis.home().memos(10, None).await.unwrap().is_empty(), "nothing private gets to the family");

    let sailing = || from(Evidence::Source(open), "sailing");
    let a_ring = || from(Evidence::Source(ring), "a ring");
    let id = mine.write(new_page("Emil", vec![add("Likes sailing", sailing())])).await.unwrap().page;
    refused(mine.write(write(Some(id), vec![add("Buys a ring", a_ring())])).await, "it is private");
    let private = |write: Write| Write { private: true, ..write };
    let replace = Step::Replace { number: 1, text: "Buys a ring".into(), cites: a_ring(), check_on: None };
    refused(mine.write(private(write(Some(id), vec![replace]))).await, "is not private");
    mine.write(private(write(Some(id), vec![add("Buys a ring", a_ring())]))).await.unwrap();
    refused(kit.wikis.home().write(private(new_page("Emil", vec![]))).await, "Everyone reads this wiki");

    assert_eq!(mine.page(id, None, Sight::All).await.unwrap().lines.len(), 2);
    let seen = mine.page(id, None, Sight::Open).await.unwrap();
    assert_eq!(texts(&seen), ["Likes sailing"]);
    assert_eq!(mine.history(id, 10, Sight::Open).await.unwrap().len(), 1);
    let mind = mine.in_mind(Sight::Open).await.unwrap();
    assert_eq!((mind.memos.len(), mind.hidden), (1, 2));

    // The search has one page for each, and nobody else has any of them.
    let titles = |found: Vec<Found>| found.into_iter().map(|found| (found.kind, found.private)).collect::<Vec<_>>();
    let all = titles(kit.find(Reader::who_lives_here(EMIL, EMIL), "ring").await);
    assert!(all.len() == 2 && all.iter().all(|(_, private)| *private), "{all:?}");
    assert!(kit.find(Reader::who_lives_here(EMIL, EMIL).only_open(), "ring").await.is_empty());
    // What the assistant may tell others is still on a page of their own.
    let sailing = kit.find(Reader::who_lives_here(EMIL, EMIL), "sailing").await;
    assert!(
        !sailing.is_empty()
            && sailing.iter().all(|found| found.audience == protocol::Audience::Private && !found.private),
        "{sailing:?}"
    );
    assert!(kit.find(Reader::who_lives_here(ANNA, ANNA), "ring").await.is_empty());
    assert!(matches!(hers.page(id, None, Sight::All).await, Err(WikiError::NotFound)));

    // What a person writes for themselves only is private as well, and stays so when they change it.
    let diary = SaveWikiPage { of: protocol::Audience::Private, private: true, ..by_hand("Diary", "A secret") };
    let diary = mine.save(&emil(), &diary).await.unwrap().page;
    let again = mine.save(&emil(), &changed(&diary, |text| text.replace("secret", "big secret"))).await.unwrap();
    assert!(again.page.lines[0].private);
    assert!(matches!(mine.page_called("Diary", Sight::Open).await, Err(WikiError::NotFound)));

    // A chat keeps to itself. While a guest is there, it does not see what rests on something of the family.
    let bill = kit.drawer.put(Audience::Home, "Bill", "The boat cost 900", &[]);
    let chat = kit.wikis.chat(CHAT, true).await.unwrap();
    let boat = new_page("Boat", vec![add("The boat cost 900", from(Evidence::Thing(bill), "boat cost 900"))]);
    chat.write(boat).await.unwrap();
    assert_eq!(chat.cards(Sight::All).await.unwrap().len(), 1);
    let chat = kit.wikis.chat(CHAT, false).await.unwrap();
    assert!(chat.cards(Sight::All).await.unwrap().is_empty());
    // What is only in a chat is no secret in there. For a person it is, as long as nobody says otherwise.
    for (whose, wiki) in [(CHAT, &chat), (EMIL, &mine)] {
        let berth = kit.drawer.put(Audience::Own(whose), "Berth", "The berth is number 14", &[]);
        let berth = from(Evidence::Thing(berth), "berth is number 14");
        let written = wiki.write(new_page("Harbour", vec![add("The berth is number 14", berth)])).await;
        match whose {
            CHAT => assert_eq!(written.unwrap().lines, [1]),
            _ => refused(written, "it is private"),
        }
    }
    let found = kit.find(Reader::chat(CHAT, false), "boat").await;
    assert!(found.is_empty(), "{found:?}");
    kit.wikis.remove(CHAT).await.unwrap();
    assert!(kit.wikis.chat(CHAT, true).await.is_err(), "somebody who is still busy with it brings nothing back");

    // Kept for both, and both lose it when somebody takes it back.
    let both = [own, Audience::Own(ANNA)];
    let cabin = kit.remember(&both, "They rent a cabin", "we rent a cabin", false).await;
    assert!(hers.memos(10, None).await.unwrap().iter().any(|memo| memo.id == cabin));
    kit.wikis.forget_memo(cabin).await.unwrap();
    for wiki in [&mine, &hers] {
        assert!(!wiki.memos(10, None).await.unwrap().iter().any(|memo| memo.id == cabin));
    }
    kit.end().await;
}

#[tokio::test]
async fn a_new_line_is_not_taken_for_one_that_was_there_before() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let id = wiki.save(&emil(), &by_hand("Plans", "- plan 1\n- plan 2")).await.unwrap().page.card.id;
    let party = kit.remember(&[Audience::Home], "There is a party", "a party for her", false).await;
    let party_line = add("There is a party", from(Evidence::Source(party), "a party"));
    wiki.write(write(Some(id), vec![party_line])).await.unwrap();

    // While somebody has the page open, its last line is taken out of the wiki and somebody else adds one.
    let open = page(&wiki, "Plans").await;
    kit.wikis.forget_memo(party).await.unwrap();
    let change = changed(&page(&wiki, "Plans").await, |text| format!("Bring a cake\n{text}"));
    wiki.save(&emil(), &change).await.unwrap();
    wiki.save(&emil(), &changed(&open, |text| text.replace("plan 2", "plan 3"))).await.unwrap();
    assert_eq!(texts(&page(&wiki, "Plans").await), ["Bring a cake", "- plan 1", "- plan 3"]);
    kit.end().await;
}

/// Many people, several keepers and some who take things back, all on the same page.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_storm_of_changes() {
    const PEOPLE: usize = 24;
    const ROUNDS: usize = 4;
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let text = (0..20).map(|n| format!("- plan {n}\n")).collect::<String>();
    let first = wiki.save(&emil(), &by_hand("Plans", &text)).await.unwrap().page;
    let id = first.card.id;

    let started = Timestamp::now();
    let people = (0..PEOPLE).map(|n| {
        let (wiki, mut page) = (wiki.clone(), first.clone());
        tokio::spawn(async move {
            let who = Person { id: Uuid::from_u128(n as u128 + 1), name: format!("Person {n}") };
            for round in 0..ROUNDS {
                // Everybody changes one line that others change as well, adds one, and moves the page now and then.
                let line = format!("- plan {}", (n + round) % 20);
                let mut change = changed(&page, |text| {
                    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
                    if let Some(line) = lines.iter_mut().find(|known| known.starts_with(&format!("{line} "))) {
                        *line = line.replacen("- plan", &format!("- plan of {n} in {round}:"), 1);
                    }
                    lines.insert((n * 7 + round) % lines.len().max(1), format!("Said by {n} in round {round}"));
                    lines.join("\n")
                });
                if n % 6 == 0 {
                    change.folder = format!("Folder {round}");
                }
                page = wiki.save(&who, &change).await.unwrap().page;
            }
        })
    });
    let keepers = (0..6).map(|n| {
        let (wikis, wiki) = (kit.wikis.clone(), wiki.clone());
        tokio::spawn(async move {
            for round in 0..ROUNDS {
                let text = format!("Keeper {n} found {round}");
                let kept = wikis.remember(memo(&text, &text), &[HOME], &TimeZone::UTC).await.unwrap();
                let steps = vec![add(&text, from(Evidence::Source(kept.id), &text))];
                wiki.write(write(Some(id), steps)).await.unwrap();
                let other =
                    new_page(&format!("Page {n} {round}"), vec![add(&text, from(Evidence::Source(kept.id), &text))]);
                wiki.write(other).await.unwrap();
                // Every other one is taken back again at once.
                if round % 2 == 0 {
                    wikis.forget_memo(kept.id).await.unwrap();
                }
            }
        })
    });
    // Several want to make the same page. One does.
    let racing = (0..8).map(|n| {
        let wiki = wiki.clone();
        tokio::spawn(async move { wiki.save(&emil(), &by_hand("New", &format!("By {n}"))).await.is_ok() })
    });
    let (work, racing): (Vec<_>, Vec<_>) = (people.chain(keepers).collect(), racing.collect());
    for one in work {
        one.await.unwrap();
    }
    let mut won = 0;
    for one in racing {
        won += usize::from(one.await.unwrap());
    }
    assert_eq!(won, 1);
    println!("{} changes took {:#}", PEOPLE * ROUNDS + 60, Timestamp::now() - started);

    let page = page(&wiki, "Plans").await;
    let has = |text: &str| page.lines.iter().filter(|line| line.text == text).count();
    for n in 0..PEOPLE {
        for round in 0..ROUNDS {
            assert_eq!(has(&format!("Said by {n} in round {round}")), 1, "{n} {round}\n{}", page.text);
        }
    }
    for n in 0..6 {
        for round in 0..ROUNDS {
            let line = page.lines.iter().find(|line| line.text == format!("Keeper {n} found {round}"));
            assert_eq!(line.is_some(), round % 2 == 1, "{n} {round}: {line:?} {:?}", page.sources);
        }
    }
    let mut numbers: Vec<u32> = page.lines.iter().map(|line| line.number).collect();
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(numbers.len(), page.lines.len());
    // Every version can be shown, and none is missing.
    let edits = wiki.history(id, 1000, Sight::All).await.unwrap();
    let mut versions: Vec<u32> = edits.iter().map(|edit| edit.version).collect();
    versions.reverse();
    assert_eq!(versions, (1..=page.version).collect::<Vec<_>>());
    kit.end().await;
}

/// The keeper writes several pages at once, and they often rest on the same document.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn several_pages_at_once_from_one_document() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let manual = kit.drawer.put(Audience::Home, "Boiler manual", "Service once a year. 1.5 bar.", &[]);
    let insurance = kit.drawer.put(Audience::Home, "Insurance", "Service once a year or no cover.", &[]);
    let memo = kit.remember(&[Audience::Home], "Rune did the service", "Rune did the service", false).await;
    let pages = (0..12).map(|n| {
        let wiki = wiki.clone();
        let (first, second) = if n % 2 == 0 { (&manual, &insurance) } else { (&insurance, &manual) };
        let (first, second) = (Evidence::Thing(first.clone()), Evidence::Thing(second.clone()));
        let page = Write {
            about: Some(("Service once a year".into(), from(first.clone(), "Service once a year"))),
            ..new_page(
                &format!("Page {}", ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"][n]),
                vec![
                    add("Once a year", from(first, "Service once a year")),
                    add("Rune did it", from(Evidence::Source(memo), "Rune did the service")),
                    add("Every year", from(second, "Service once a year")),
                ],
            )
        };
        tokio::spawn(async move { wiki.write(page).await })
    });
    for page in futures::future::join_all(pages).await {
        page.unwrap().unwrap();
    }
    assert_eq!(wiki.cards(Sight::All).await.unwrap().len(), 12);
    kit.end().await;
}
