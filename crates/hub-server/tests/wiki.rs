//! The wiki the way the apps see it.

mod common;

use common::{TestHub, family, hears};
use futures::StreamExt;
use hub_client::{
    Session,
    protocol::{Audience, Changed, search::Find, wiki::*},
};

fn new_page(of: Audience, name: &str, text: &str) -> SaveWikiPage {
    SaveWikiPage {
        of,
        id: None,
        folder: "House".into(),
        name: name.into(),
        about: "What we know about it".into(),
        always: false,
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
    assert_eq!(anna.wiki_history().await.unwrap().len(), 5);
    hub.running.stop().await.unwrap();
}
