//! Pages that show what is in the databases.

use std::collections::BTreeSet;

use futures::future::{BoxFuture, join_all};
use hub_home::Origin;
use hub_protocol::{
    Audience::{Home, Private},
    screens::{Look, Touch},
    tables::{TableCard, TableChange, TableChanged, TableRows, TableView},
    wiki::{SavedWikiPage, Topic, WikiValueNow},
    wiki_data::LiveBlock,
};
use hub_web::ApiError;
use hub_wiki::{Data, Viewing, Visit, Wrong};

use super::*;

/// Tables, by whose they are. Whoever asks for one gets its name back.
#[derive(Default)]
struct Tables(BTreeSet<(Option<Uuid>, &'static str)>);

impl Tables {
    fn read(&self, viewing: &Viewing, asks: &str) -> Result<String, Wrong> {
        let name = asks.split_whitespace().last().unwrap_or_default();
        let is_there = [viewing.owner, None].into_iter().any(|owner| self.0.contains(&(owner, name)));
        if is_there { Ok(format!("all {name}")) } else { Err(Wrong::Broken(format!("There is no table {name}"))) }
    }
}

impl Data for Tables {
    fn look<'a>(
        &'a self,
        viewing: &'a Viewing,
        _: Visit,
        _: &'a str,
        block: LiveBlock<'a>,
        _: Touch,
    ) -> BoxFuture<'a, Result<Look, ApiError>> {
        Box::pin(async move {
            let read = self.read(viewing, block.code);
            read.map(|says| Look { say: Some(says), ..Look::default() }).map_err(|_| ApiError::bad_request("Broken"))
        })
    }

    fn tell<'a>(&'a self, viewing: &'a Viewing, block: LiveBlock<'a>, _: bool) -> BoxFuture<'a, Result<String, Wrong>> {
        Box::pin(async move { self.read(viewing, block.code) })
    }

    fn values<'a>(&'a self, viewing: &'a Viewing, asks: Vec<&'a str>) -> BoxFuture<'a, Vec<Result<String, Wrong>>> {
        Box::pin(join_all(asks.into_iter().map(async |asks| self.read(viewing, asks))))
    }

    fn tables<'a>(&'a self, viewing: &'a Viewing) -> BoxFuture<'a, Result<Vec<TableCard>, ApiError>> {
        let own = self.0.iter().filter(|(owner, _)| *owner == viewing.owner);
        let cards = own.map(|(_, name)| TableCard {
            of: viewing.of,
            name: (*name).into(),
            title: (*name).into(),
            about: String::new(),
            rows: 0,
            is_from_hub: false,
            page: None,
        });
        let cards = cards.collect();
        Box::pin(async move { Ok(cards) })
    }

    fn table<'a>(&'a self, _: &'a Viewing, _: &'a str, _: &'a TableView) -> BoxFuture<'a, Result<TableRows, ApiError>> {
        Box::pin(async { Err(ApiError::not_found()) })
    }

    fn change_table<'a>(
        &'a self,
        _: &'a Viewing,
        _: &'a str,
        _: &'a TableChange,
    ) -> BoxFuture<'a, Result<TableChanged, ApiError>> {
        Box::pin(async { Err(ApiError::not_found()) })
    }

    fn origins<'a>(
        &'a self,
        _: &'a Viewing,
        _: &'a str,
        _: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<(Origin, bool)>, ApiError>> {
        Box::pin(async { Err(ApiError::not_found()) })
    }

    fn database<'a>(&'a self, _: &'a Viewing) -> BoxFuture<'a, Result<hub_home::Home, ApiError>> {
        Box::pin(async { Err(ApiError::not_found()) })
    }
}

impl Kit {
    async fn save(&self, who: Person, change: SaveWikiPage) -> hub_wiki::Result<SavedWikiPage> {
        self.wikis.of(change.of, who.id, who.id).await?.save(&who, &change).await
    }
}

async fn kit() -> Kit {
    let kit = Kit::new().await;
    kit.wikis.show_data(Arc::new(Tables([(None, "services"), (Some(EMIL), "presents")].into())));
    kit
}

const SERVICES: &str = "```live\nselect day, work\nfrom services\n```";

#[tokio::test(flavor = "multi_thread")]
async fn a_page_shows_what_the_databases_say() {
    let kit = kit().await;
    let wiki = kit.wikis.home();
    // What the keeper writes has to work, and needs no source where the value itself is one.
    let steps = vec![add("Serviced on `= max(day) from services`", vec![]), add(SERVICES, vec![])];
    wiki.write(new_page("Boiler", steps)).await.unwrap();
    refused(
        wiki.write(new_page("Oven", vec![add("Has 3 plates, `= x from services`", vec![])])).await,
        "The number beside",
    );
    for (block, why) in [
        ("```live\nselect * from repairs\n```", "no table repairs"),
        ("`= max(day) from repairs`", "no table repairs"),
        ("```live\nreturn sql`select * from services`\n```", "a single query"),
    ] {
        refused(wiki.write(new_page("Oven", vec![add(block, vec![])])).await, why);
    }

    let boiler = page(&wiki, "Boiler").await;
    assert_eq!(texts(&boiler), ["Serviced on `= max(day) from services`", SERVICES]);
    let shown = wiki.with_values(boiler.clone(), Some(EMIL), None).await;
    assert_eq!(shown.values.len(), 1);
    assert_eq!(shown.values[0].is, WikiValueNow::Text("all services".into()));
    assert_eq!(shown.in_words(&shown.lines[0].text), "Serviced on all services");
    let block = shown.lines[1].number;
    let anna = Visit { page: boiler.card.id, user: ANNA, person: ANNA };
    let look = wiki.look(anna, block, Touch::default()).await.unwrap();
    assert_eq!(look.say.as_deref(), Some("all services"));
    assert!(wiki.look(anna, shown.lines[0].number, Touch::default()).await.is_err());
    let on_pages = wiki.on_pages().await.unwrap();
    assert_eq!(on_pages.iter().map(|one| one.page.as_str()).collect::<Vec<_>>(), ["Boiler", "Boiler"]);

    // Somebody writes around it, and it stays the same block.
    let save = changed(&boiler, |text| text.replace("Serviced", "Last serviced") + "\n\n```sh\necho 1\n\necho 2\n```");
    let saved = kit.save(emil(), save).await.unwrap().page;
    assert_eq!((saved.lines[1].number, saved.lines[1].text.as_str()), (block, SERVICES));
    assert_eq!(saved.lines[2].text, "```sh\necho 1\n\necho 2\n```");
    let broken = changed(&saved, |text| text.replace("from services\n", "from repairs\n"));
    refused(kit.save(emil(), broken).await, "no table repairs");

    // It is found by what stands around it, and not by how it is asked for.
    assert_eq!(kit.find(Reader::home(), "last serviced").await[0].title, "Boiler");
    assert!(kit.find(Reader::home(), "max day").await.is_empty());
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_sees_more_on_a_page_than_they_may() {
    let kit = kit().await;
    let private = |text: &str| SaveWikiPage { of: Private, private: true, ..by_hand("Presents", text) };
    let presents = "```live list\nselect name from presents\n```";
    // A page for everyone cannot show what only one person has.
    refused(kit.save(emil(), by_hand("Presents", presents)).await, "no table presents");
    refused(kit.save(anna(), private(presents)).await, "no table presents");
    let page = kit.save(emil(), private(presents)).await.unwrap().page;
    refused(kit.wikis.show_to(&emil(), EMIL, page.card.id, Home).await, "these people can't see");
    let mine = kit.wikis.of(Private, EMIL, EMIL).await.unwrap();
    assert_eq!(mine.on_pages().await.unwrap().len(), 1);

    let save = changed(&page, |text| text.replace("presents", "services"));
    kit.save(emil(), save).await.unwrap();
    kit.wikis.show_to(&emil(), EMIL, page.card.id, Home).await.unwrap();
    let home = kit.wikis.home();
    assert_eq!(home.on_pages().await.unwrap()[0].page, "Presents");
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_table_knows_the_page_that_says_how_to_use_it() {
    let kit = kit().await;
    let wiki = kit.wikis.home();
    let page = wiki.instruct(&anna(), &Topic::table("services").into(), "One row for each visit").await.unwrap().page;
    let table = wiki.tables().await.unwrap().remove(0);
    assert_eq!((table.name.as_str(), table.page), ("services", Some(page)));
    let mine = kit.wikis.of(Private, EMIL, EMIL).await.unwrap().tables().await.unwrap();
    assert_eq!(mine.iter().map(|table| (table.name.as_str(), table.page)).collect::<Vec<_>>(), [("presents", None)]);
}
