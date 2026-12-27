//! Memos that somebody deletes and wants back.

use hub_changes::{Trash, Viewer};
use hub_home::Asking;
use hub_postgres::trash::{Thrown, Which, thrown};
use hub_protocol::Role;

use super::*;

/// What this person finds in Activity, in any database that they can open.
async fn trash(kit: &Kit, viewer: Viewer) -> Vec<Thrown> {
    let mut all = Vec::new();
    for database in kit.wikis.databases(viewer).await.unwrap() {
        let newest = Which::Newest { before: None, most: 10 };
        all.extend(thrown(&database, viewer.person, &[Uuid::nil()], newest).await.unwrap());
    }
    all
}

fn viewer(id: Uuid) -> Viewer {
    Viewer { user: id, person: id, role: Role::Member }
}

fn asking(id: Uuid) -> Asking {
    Asking { user: id, person: id }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_memo_can_be_restored() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let own = kit.wikis.of(protocol::Audience::Private, ANNA, ANNA).await.unwrap();
    let both = [Audience::Home, Audience::Own(ANNA)];
    let boiler = kit.remember(&both, "The boiler is a Vaillant", "it is a Vaillant", false).await;
    let plumber = kit.remember(&[Audience::Home], "The plumber is Rolf", "he is called Rolf", false).await;
    let about = |memo, words: &str| from(Evidence::Source(memo), words);
    let steps = vec![
        add("The boiler is a Vaillant", about(boiler, "a Vaillant")),
        add("Rolf repairs the Vaillant", [about(boiler, "a Vaillant"), about(plumber, "Rolf")].concat()),
        add("The plumber is Rolf", about(plumber, "Rolf")),
    ];
    let heating = wiki.write(new_page("Heating", steps)).await.unwrap().page;
    own.write(new_page("Boiler", vec![add("A Vaillant", about(boiler, "a Vaillant"))])).await.unwrap();
    wiki.worked_in(&[boiler, plumber]).await.unwrap();
    let before = page(&wiki, "Heating").await;
    let kept = kit.wikis.memos_of_talk(asking(ANNA), CHAT).await.unwrap();
    let pages: Vec<(Uuid, Vec<&str>)> =
        kept.iter().map(|memo| (memo.id, memo.pages.iter().map(String::as_str).collect())).collect();
    assert_eq!(pages, [(boiler, vec!["Heating", "Boiler"]), (plumber, vec!["Heating"])]);

    // It is gone everywhere, and nothing says that it was there. What the other memo says is looked at again.
    kit.wikis.delete_everywhere(asking(ANNA), boiler).await.unwrap();
    assert_eq!(texts(&page(&wiki, "Heating").await), ["The plumber is Rolf"]);
    assert!(matches!(own.page_called("Boiler", Sight::All).await, Err(WikiError::NotFound)));
    assert!(wiki.memo(boiler).await.unwrap().is_none() && own.memos(10, None).await.unwrap().is_empty());
    assert_eq!(
        wiki.waiting_memos(Sight::All, 10).await.unwrap().iter().map(|memo| memo.id).collect::<Vec<_>>(),
        [plumber]
    );
    assert!(kit.find(Reader::who_lives_here(ANNA, ANNA), "Vaillant").await.is_empty());
    assert!(wiki.history(heating, 10, Sight::All).await.unwrap()[0].why.is_empty(), "the reason could say it");
    refused(
        wiki.write(write(Some(heating), vec![add("A Vaillant", about(boiler, "Vaillant"))])).await,
        "no such source",
    );
    let again = kit.wikis.delete_everywhere(asking(ANNA), boiler).await;
    assert!(matches!(again, Err(WikiError::NotFound)));

    // Only Anna can restore it. Saying the same again is a memo of its own.
    assert!(trash(&kit, viewer(EMIL)).await.is_empty());
    let gone = trash(&kit, viewer(ANNA)).await.pop().unwrap();
    assert_eq!((gone.id, gone.name.as_str()), (boiler, "The boiler is a Vaillant"));
    let said_again = kit.remember(&[Audience::Home], "The boiler is a Vaillant", "it is a Vaillant", false).await;
    assert_ne!(said_again, boiler);
    kit.wikis.forget_memo(said_again).await.unwrap();
    assert!(kit.wikis.restore(viewer(ANNA), gone.clone()).await.unwrap());
    assert_eq!(texts(&page(&wiki, "Heating").await), texts(&before));
    assert_eq!(texts(&page(&own, "Boiler").await), ["A Vaillant"]);
    assert_eq!(kit.wikis.memos_of_talk(asking(ANNA), CHAT).await.unwrap(), kept);
    assert!(!kit.find(Reader::who_lives_here(ANNA, ANNA), "Vaillant").await.is_empty());
    let there = trash(&kit, viewer(ANNA)).await.pop().unwrap();
    assert!(there.restored_at.is_some());

    // Once more, and everybody can see that somebody deleted what another one has said.
    assert!(kit.wikis.delete(viewer(ANNA), there).await.unwrap());
    assert_eq!(texts(&page(&wiki, "Heating").await), ["The plumber is Rolf"]);
    kit.wikis.delete_here(asking(EMIL), &wiki, plumber).await.unwrap();
    assert!(matches!(wiki.page_called("Heating", Sight::All).await, Err(WikiError::NotFound)));
    for who in [EMIL, ANNA] {
        assert!(trash(&kit, viewer(who)).await.iter().any(|gone| gone.id == plumber));
    }

    // If the message goes in the meantime, nobody can restore what it said.
    let gone = trash(&kit, viewer(ANNA)).await.into_iter().find(|gone| gone.id == boiler).unwrap();
    kit.wikis.forget_memo(boiler).await.unwrap();
    assert!(!kit.wikis.restore(viewer(ANNA), gone).await.unwrap());
    assert!(trash(&kit, viewer(ANNA)).await.iter().all(|gone| gone.id != boiler));

    // All that was kept from a chat goes at once.
    kit.remember(&both, "The filter is new", "a new filter", false).await;
    kit.wikis.delete_talk(asking(ANNA), CHAT).await.unwrap();
    assert!(kit.wikis.kept_from(CHAT).await.unwrap().is_empty());
    assert!(wiki.memos(10, None).await.unwrap().is_empty());
    kit.end().await;
}
