//! Showing pages and memories to other people, and taking them back.

use hub_protocol::{
    Audience::{Circle, Home, Private},
    Chosen,
};
use hub_wiki::KeptFrom;
use sqlx::{PgPool, Row};

use super::*;

const LEO: Uuid = Uuid::from_u128(0x1e0);

impl Kit {
    async fn of(&self, of: protocol::Audience, whose: Uuid) -> Wiki {
        self.wikis.of(of, whose, whose).await.unwrap()
    }

    /// Something that Emil said to their own AI.
    async fn said(&self, text: &str, quote: &str, private: bool) -> Uuid {
        let memo = NewMemo { by: Some(EMIL), by_name: "Emil".into(), ..memo(text, quote) };
        let whose = [For { whose: Audience::Own(EMIL), private }];
        self.wikis.remember(memo, &whose, &TimeZone::UTC).await.unwrap().id
    }

    async fn show(&self, who: Person, page: Uuid, to: protocol::Audience) -> hub_wiki::Result<()> {
        self.wikis.show_to(&who, who.id, page, to).await
    }

    /// The databases in which these words are anywhere at all.
    async fn who_has(&self, words: &str) -> Vec<String> {
        let admin = self.engine.admin();
        let all = PgPool::connect_with(admin.clone()).await.unwrap();
        let names: Vec<String> = sqlx::query_scalar("select datname from pg_database where not datistemplate")
            .fetch_all(&all)
            .await
            .unwrap();
        let mut found = Vec::new();
        for name in names {
            let there = PgPool::connect_with(admin.clone().database(&name)).await.unwrap();
            let tables =
                "select format('select count(*) from %I.%I t where t::text like $1', table_schema, table_name) q
                          from information_schema.tables
                          where table_type = 'BASE TABLE' and table_schema not in ('pg_catalog', 'information_schema')";
            let mut count = 0;
            for table in sqlx::query(tables).fetch_all(&there).await.unwrap() {
                let query = sqlx::AssertSqlSafe(table.get::<String, _>("q"));
                count +=
                    sqlx::query_scalar::<_, i64>(query).bind(format!("%{words}%")).fetch_one(&there).await.unwrap();
            }
            if count > 0 {
                found.push(name);
            }
            there.close().await;
        }
        all.close().await;
        found.sort();
        found
    }
}

/// What each line of a page is known from.
fn known_from(page: &WikiPage) -> Vec<Vec<&str>> {
    let source = |number: u32| page.sources[number as usize - 1].kind.as_str();
    page.lines.iter().map(|line| line.sources.iter().map(|cite| source(cite.source)).collect()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_goes_to_those_who_may_see_it_and_back() {
    let kit = Kit::new().await;
    let group = Circle(kit.circles.with(EMIL, &Chosen::people([ANNA])).await.unwrap().id);
    let mine = kit.of(Private, EMIL).await;

    let signed = kit.said("Nordlys has signed", "Nordlys has signed, but they pay badly", false).await;
    let secret = kit.said("The budget is 900", "between us, the budget is 900", true).await;
    let contract = kit.drawer.put(Audience::Own(EMIL), "Contract of employment", "Nordlys gets support by phone", &[]);
    let bill = kit.drawer.put(Audience::Home, "Bill", "The boat of Nordlys cost 900", &[]);
    let web = Evidence::Web {
        address: "https://nordlys.example/".into(),
        title: "Nordlys".into(),
        text: "Nordlys builds boats. Your balance is 17".into(),
    };
    let steps = vec![
        add("# Nordlys", vec![]),
        add("Has signed", from(Evidence::Source(signed), "Nordlys has signed")),
        add("The budget is 900", from(Evidence::Source(secret), "the budget is 900")),
        add("Gets support by phone", from(Evidence::Thing(contract.clone()), "support by phone")),
        add("Their boat cost 900", from(Evidence::Thing(bill), "cost 900")),
        add("Builds boats", from(web, "builds boats")),
    ];
    let about = Some(("Who buys from Emil".into(), from(Evidence::Source(signed), "Nordlys has signed")));
    let write = Write { private: true, about, ..new_page("Customers", steps) };
    let id = mine.write(write).await.unwrap().page;
    let first = page(&mine, "Customers").await;
    let by_emil = |text: String| format!("{text}\nThey like coffee");
    let first = mine.save(&emil(), &changed(&first, by_emil)).await.unwrap().page;
    let as_first = |page: &WikiPage| {
        assert_eq!((texts(page), known_from(page)), (texts(&first), known_from(&first)));
        assert_eq!(page.card.about, "Who buys from Emil");
    };
    let elsewhere = SaveWikiPage { of: Private, ..by_hand("Work", "See [[Customers]]") };
    mine.save(&emil(), &elsewhere).await.unwrap();

    // Nobody else can show it to anybody, or learn that it is there.
    assert!(matches!(kit.show(anna(), id, Home).await, Err(WikiError::NotFound)));
    let only_emil = kit.who_has("pay badly").await;
    assert_eq!(only_emil.len(), 1);

    kit.show(emil(), id, group).await.unwrap();
    let hers = kit.of(group, ANNA).await;
    let seen = page(&hers, "Customers").await;
    as_first_texts(&seen, &first);
    assert_eq!(
        known_from(&seen),
        [vec![], vec!["shared"], vec!["shared"], vec!["shared"], vec!["file"], vec!["web"], vec!["hand"]]
    );
    let shared = seen.sources.iter().find(|source| source.kind == "shared").unwrap();
    assert_eq!((shared.by.as_deref(), shared.text.as_str(), shared.thing), (Some("Emil"), "", None));
    assert!(seen.lines.iter().all(|line| !line.private));
    assert_eq!(hers.history(id, 10, Sight::All).await.unwrap().len(), 1, "not how it was before");
    for words in ["pay badly", "between us", "Contract of employment", "Your balance"] {
        assert_eq!(kit.who_has(words).await, only_emil, "{words}");
    }
    assert!(matches!(kit.wikis.of(group, LEO, LEO).await, Err(WikiError::NotFound)));
    assert!(kit.of(Home, LEO).await.cards(Sight::All).await.unwrap().is_empty());

    // It is in one place, and everything that pointed to it finds it there.
    let there = |cards: Vec<protocol::wiki::WikiCard>| cards.iter().any(|card| card.id == id);
    assert!(!there(mine.cards(Sight::All).await.unwrap()));
    assert_eq!(page(&mine, "Work").await.links, [WikiLink { name: "Customers".into(), of: group, page: id }]);
    let before = mine.history(id, 10, Sight::All).await.unwrap();
    assert!(before.len() == 2 && before.iter().all(|edit| edit.of == group && !edit.is_gone), "{before:?}");
    assert!(matches!(mine.go_back(&emil(), id, 1).await, Err(WikiError::NotFound)));

    // Whoever sees it can show it to more people, but not take it from them.
    kit.show(anna(), id, Home).await.unwrap();
    let home = kit.of(Home, LEO).await;
    as_first_texts(&page(&home, "Customers").await, &first);
    refused(kit.show(anna(), id, Private).await, "Only the person who added or shared “Customers”");
    let more = |text: String| format!("{text}\nThey have a dog");
    let with_dog = home.save(&anna(), &changed(&page(&home, "Customers").await, more)).await.unwrap().page;
    refused(kit.show(emil(), id, Private).await, "Someone else added lines");
    home.save(&anna(), &changed(&with_dog, |text| text.replace("\nThey have a dog", ""))).await.unwrap();

    // Then nobody else finds any of it, and here it rests on what it rested on before.
    kit.show(emil(), id, Private).await.unwrap();
    as_first(&page(&mine, "Customers").await);
    for wiki in [&home, &hers] {
        assert!(!there(wiki.cards(Sight::All).await.unwrap()));
        assert!(wiki.history(id, 10, Sight::All).await.unwrap().is_empty());
    }
    for words in ["Their boat cost", "a dog", "They like coffee"] {
        let found = kit.who_has(words).await;
        assert!(found.iter().all(|name| *name == only_emil[0]), "{words} is in {found:?}");
    }

    // What is gone in the meantime does not come back.
    kit.show(emil(), id, group).await.unwrap();
    kit.wikis.forget_memo(signed).await.unwrap();
    kit.drawer.take(Audience::Own(EMIL), &contract);
    kit.show(emil(), id, Private).await.unwrap();
    let back = page(&mine, "Customers").await;
    assert!(back.lines.iter().any(|line| line.text == "Has signed"), "Emil said so to the others: {back:#?}");
    kit.end().await;
}

fn as_first_texts(page: &WikiPage, first: &WikiPage) {
    assert_eq!(texts(page), texts(first));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_keeper_of_the_family_wrote_is_theirs() {
    let kit = Kit::new().await;
    let group = Circle(kit.circles.with(EMIL, &Chosen::people([ANNA])).await.unwrap().id);
    let home = kit.wikis.home();
    let nuts = kit.remember(&[Audience::Home], "Leo is allergic to nuts", "Leo can't eat nuts", false).await;
    let page_of_leo = new_page("Leo", vec![add("Allergic to nuts", from(Evidence::Source(nuts), "nuts"))]);
    let leo = home.write(page_of_leo).await.unwrap().page;
    refused(kit.show(emil(), leo, group).await, "Only the person who added or shared “Leo”");

    // Two pages with the same name in one wiki would leave open where a link leads.
    let own = SaveWikiPage { of: Private, ..by_hand("Leo", "Gets a bike") };
    let own = kit.of(Private, EMIL).await.save(&emil(), &own).await.unwrap().page.card.id;
    refused(kit.show(emil(), own, Home).await, "already have a page called “Leo”");
    assert_eq!(texts(&page(&home, "Leo").await), ["Allergic to nuts"]);
    // With a group there is room for it.
    kit.show(emil(), own, group).await.unwrap();
    assert_eq!(texts(&page(&kit.of(group, ANNA).await, "Leo").await), ["Gets a bike"]);

    // Two at once, and it is still only there once.
    let both = futures::future::join(kit.show(emil(), own, Private), kit.show(emil(), own, Private)).await;
    assert!(both.0.is_ok() || both.1.is_ok(), "{both:?}");
    let mine = kit.of(Private, EMIL).await;
    assert_eq!(texts(&page(&mine, "Leo").await), ["Gets a bike"]);
    assert!(kit.of(group, ANNA).await.cards(Sight::All).await.unwrap().is_empty());
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_said_something_can_take_it_back_from_the_others() {
    let kit = Kit::new().await;
    let group = Circle(kit.circles.with(EMIL, &Chosen::people([ANNA])).await.unwrap().id);
    let (home, hers) = (kit.wikis.home(), kit.of(Private, ANNA).await);
    // Anna said it, and somehow everybody got to know.
    let raise = kit.remember(&[Audience::Home], "Anna gets a raise", "I'm getting a raise in May", false).await;
    let page_of_anna = new_page(
        "Anna",
        vec![
            add("Gets a raise", from(Evidence::Source(raise), "a raise")),
            add(
                "Has a boat",
                from(Evidence::Thing(kit.drawer.put(Audience::Home, "Boat", "Anna has a boat", &[])), "has a boat"),
            ),
        ],
    );
    home.write(page_of_anna).await.unwrap();
    let all = async |whose: Uuid| {
        let memos = kit.wikis.memos((whose, whose), false, 10, None).await.unwrap();
        memos.into_iter().map(|memo| (memo.id, memo.of, memo.said_by)).collect::<Vec<_>>()
    };
    assert_eq!(all(LEO).await, [(raise, Home, Some(ANNA))]);
    refused(kit.show(emil(), raise, Private).await, "Only the person who said this");

    kit.show(anna(), raise, Private).await.unwrap();
    assert_eq!((all(ANNA).await, all(LEO).await), (vec![(raise, Private, Some(ANNA))], vec![]));
    assert_eq!(texts(&page(&home, "Anna").await), ["Has a boat"]);
    assert_eq!(kit.who_has("getting a raise").await.len(), 1, "only with Anna");
    let whose = async || {
        let kept: Vec<KeptFrom> = kit.wikis.kept_from(CHAT).await.unwrap();
        kept.into_iter().flat_map(|kept| kept.whose).collect::<Vec<_>>()
    };
    assert_eq!(whose().await, [Some(ANNA)], "and the chat knows where it is");

    // A page of her own rests on it, so that it stays there as well when others may know it.
    let note = new_page("Money", vec![add("A raise in May", from(Evidence::Source(raise), "raise in May"))]);
    hers.write(Write { private: true, ..note }).await.unwrap();
    kit.show(anna(), raise, group).await.unwrap();
    assert_eq!((all(EMIL).await, all(LEO).await), (vec![(raise, group, Some(ANNA))], vec![]));
    assert_eq!(all(ANNA).await, [(raise, group, Some(ANNA))], "once, although it is in two places");
    let shared = async |whose| kit.wikis.memos((whose, whose), true, 10, None).await.unwrap().len();
    assert_eq!((shared(ANNA).await, shared(EMIL).await), (1, 0), "only Anna said it");
    assert_eq!(texts(&page(&hers, "Money").await), ["A raise in May"]);
    kit.show(anna(), raise, Home).await.unwrap();
    assert_eq!(all(LEO).await, [(raise, Home, Some(ANNA))]);
    kit.show(anna(), raise, Private).await.unwrap();
    assert_eq!((all(EMIL).await, all(LEO).await), (vec![], vec![]));
    assert_eq!(texts(&page(&hers, "Money").await), ["A raise in May"]);

    // It still goes with the message that it came from.
    kit.wikis.forget_talk(CHAT).await.unwrap();
    assert_eq!((all(ANNA).await, kit.who_has("getting a raise").await), (vec![], vec![]));
    kit.end().await;
}
