//! What people name as a source themselves.

use axum::{Router, response::Html, routing::get};
use hub_protocol::wiki::NewWikiSource;

use super::*;

fn thing(key: &Key) -> NewWikiSource {
    NewWikiSource::Thing { source: key.source.to_string(), id: key.id }
}

fn web(address: impl Into<String>) -> NewWikiSource {
    NewWikiSource::Web { address: address.into() }
}

/// A page with one line that rests on the first of these sources.
fn resting_on(of: protocol::Audience, name: &str, text: &str, sources: Vec<Uuid>) -> SaveWikiPage {
    SaveWikiPage { of, sources, ..by_hand(name, &format!("{text} [^1]")) }
}

#[tokio::test(flavor = "multi_thread")]
async fn people_name_what_the_hub_keeps() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let manual = kit.drawer.put(Audience::Home, "Oven manual", "Clean it with steam.", &[]);
    let source = wiki.add_source(&thing(&manual)).await.unwrap();
    assert_eq!(
        (source.title.as_str(), source.thing, source.part.as_deref()),
        ("Oven manual", Some(manual.id), Some("papers"))
    );
    assert_eq!(wiki.add_source(&thing(&manual)).await.unwrap().id, source.id, "the same thing is one source");

    let page = resting_on(protocol::Audience::Home, "Oven", "Steam it once a month", vec![source.id]);
    let page = wiki.save(&emil(), &page).await.unwrap().page;
    assert_eq!(texts(&page), ["Steam it once a month"]);
    let kinds: Vec<&str> = page.sources.iter().map(|source| source.kind.as_str()).collect();
    assert_eq!(kinds, ["file", "hand"], "the line rests on the manual, and on Emil who says so");

    // A memo is a source already, and stays the same one.
    let memo = kit.remember(&[Audience::Home], "The oven is from 2021", "ovnen er fra 2021", false).await;
    let named = wiki.add_source(&thing(&Key::new(hub_wiki::MEMOS, memo))).await.unwrap();
    assert_eq!((named.id, named.kind.as_str()), (memo, "memo"));

    // A page is linked to, and no source.
    refused(wiki.add_source(&thing(&Key::new(hub_wiki::PAGES, page.card.id))).await, "can't be sources");
    refused(wiki.add_source(&thing(&Key::new("papers", Uuid::now_v7()))).await, "Not everyone");

    // It goes with what it rests on.
    kit.drawer.take(Audience::Home, &manual);
    assert!(matches!(wiki.page(page.card.id, None, Sight::All).await, Err(WikiError::NotFound)));
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_names_what_others_on_the_page_cannot_see() {
    let kit = Kit::new().await;
    let (emils, annas) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let parents = kit.circles.add(emils, "Parents", [emils, annas], false).await.unwrap().id;
    let contract = kit.drawer.put(Audience::Own(EMIL), "Contract", "The salary is 900 000.", &[]);
    let loan = kit.drawer.put(Audience::Own(parents), "Loan", "The rate is 4 percent.", &[]);

    let of = async |of| kit.wikis.of(of, EMIL, emils).await.unwrap();
    let (home, own) = (kit.wikis.home(), of(protocol::Audience::Private).await);
    let group = of(protocol::Audience::Circle(parents)).await;
    for (wiki, paper) in [(&home, &contract), (&home, &loan), (&group, &contract)] {
        refused(wiki.add_source(&thing(paper)).await, "Not everyone who can see this page");
    }
    group.add_source(&thing(&loan)).await.unwrap();

    // What rests on something private is private, also if the person does not think of it.
    let source = own.add_source(&thing(&contract)).await.unwrap();
    let page = resting_on(protocol::Audience::Private, "Work", "900 000 a year", vec![source.id]);
    let page = own.save(&emil(), &page).await.unwrap().page;
    assert!(page.lines.iter().all(|line| line.private));
    assert!(own.cards(Sight::Open).await.unwrap().is_empty());
    assert!(kit.find(Reader::who_lives_here(EMIL, emils).only_open(), "900 000 a year").await.is_empty());

    // A page of their own can rest on what their group has, for as long as they are in it.
    let source = own.add_source(&thing(&loan)).await.unwrap();
    let page = resting_on(protocol::Audience::Private, "Money", "Ask for less than 4 percent", vec![source.id]);
    let page = own.save(&emil(), &page).await.unwrap().page;
    assert!(page.lines[0].private);
    kit.circles.change(emils, parents, "Parents", [annas]).await.unwrap();
    assert!(matches!(own.page(page.card.id, None, Sight::All).await, Err(WikiError::NotFound)));
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_on_the_web_is_kept_as_it_was() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let says = "<html><head><title>Opening hours</title></head><body><p>Open until 8 PM.</p></body></html>";
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/pool", listener.local_addr().unwrap());
    let site = Router::new().route("/pool", get(async move || Html(says)));
    tokio::spawn(async move { axum::serve(listener, site).await });

    let source = wiki.add_source(&web(&address)).await.unwrap();
    assert_eq!((source.kind.as_str(), source.title.as_str()), ("web", "Opening hours"));
    assert!(source.text.contains("Open until 8 PM.") && source.outside);
    assert_eq!(source.address.as_deref(), Some(address.as_str()));

    // People can open what the hub cannot read.
    let closed = wiki.add_source(&web(address.replace("/pool", "/members"))).await.unwrap();
    assert!(closed.title.ends_with("/members") && closed.text.is_empty(), "{closed:?}");
    refused(wiki.add_source(&web("the pool")).await, "not a web address");
    kit.end().await;
}
