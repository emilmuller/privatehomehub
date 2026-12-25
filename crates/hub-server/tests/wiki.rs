//! The wiki the way the apps see it.

mod common;

use common::{TestHub, family, friends::until, hears};
use futures::StreamExt;
use hub_client::{
    Session,
    protocol::{Audience, Changed, homes::WIKI, search::Find, wiki::*},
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
    assert!(anna.wiki_history().await.unwrap().is_empty());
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
