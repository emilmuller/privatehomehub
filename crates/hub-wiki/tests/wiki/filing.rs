//! Folders for the pages that nobody has put into one.

use std::collections::BTreeMap;

use super::*;

fn loose(name: &str, folder: &str) -> SaveWikiPage {
    SaveWikiPage { folder: folder.into(), ..by_hand(name, "Something about it") }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_is_put_into_a_folder_until_a_person_moves_it() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let known = async || {
        let folders = wiki.unfiled(Sight::Open).await.unwrap();
        (folders.all, folders.unfiled.into_iter().map(|page| page.name).collect::<Vec<_>>())
    };
    let people = |names: &[&str]| -> BTreeMap<String, Vec<String>> {
        [("People".to_owned(), names.iter().map(|&name| name.to_owned()).collect())].into()
    };
    wiki.save(&anna(), &loose("Leo", "People")).await.unwrap();
    assert_eq!(known().await, (BTreeMap::new(), vec![]), "there is nothing to do, so nobody has to know more");
    let mut changes = wiki.hear_changes();
    let mia = wiki.save(&anna(), &loose("Mia", "")).await.unwrap().page.card.id;
    tokio::time::timeout(Duration::from_secs(5), changes.next()).await.unwrap();
    assert_eq!(known().await, (people(&["Leo"]), vec!["Mia".to_owned()]));
    assert_eq!(wiki.unfiled(Sight::Open).await.unwrap().unfiled[0].lines, ["Something about it"]);

    assert!(wiki.put_into(mia, "People", false).await.unwrap());
    assert!(!wiki.put_into(mia, "House", false).await.unwrap(), "it is in one now");
    assert_eq!(page(&wiki, "Mia").await.card.folder, "People");
    let last = &wiki.history(mia, 1, Sight::All).await.unwrap()[0];
    assert_eq!((last.why.as_str(), last.by.as_deref()), ("Put into the folder “People”", None));

    // Anna wants it outside, or somewhere else. The keeper leaves it there, and does the rest.
    let source =
        from(Evidence::Source(kit.remember(&[Audience::Home], "Mia is 9", "Mia is 9", false).await), "Mia is 9");
    for folder in ["", "Friends"] {
        let shown = page(&wiki, "Mia").await;
        let moved = SaveWikiPage { folder: folder.into(), ..changed(&shown, |text| text) };
        wiki.save(&anna(), &moved).await.unwrap();
        assert_eq!(known().await.1, Vec::<String>::new());
        assert!(!wiki.put_into(mia, "People", false).await.unwrap());
        let steps = vec![add(&format!("Mia is 9 {folder}"), source.clone())];
        let written = wiki.write(Write { folder: Some("People".into()), ..write(Some(mia), steps) }).await.unwrap();
        assert!(written.notes.iter().any(|note| note.contains("someone put it there")), "{:?}", written.notes);
        assert_eq!(page(&wiki, "Mia").await.card.folder, folder);
    }

    // A folder that only repeats the name of its page is none.
    let wishes = wiki.save(&anna(), &loose("Wishes", "")).await.unwrap().page.card.id;
    assert!(wiki.put_into(wishes, "Family/wishes", false).await.unwrap());
    let (all, unfiled) = known().await;
    assert_eq!(unfiled, ["Wishes"]);
    assert!(!all.contains_key("Family/wishes"), "{all:?}");
    wiki.save(&anna(), &loose("Skis", "Family/Wishes")).await.unwrap();
    assert_eq!(known().await.1, Vec::<String>::new());
    let own = Write { folder: Some("Car".into()), ..new_page("Car", vec![add("Mia is 9", source.clone())]) };
    refused(wiki.write(own).await, "called like the page");

    // What is always in mind stands above the rest.
    wiki.save(&anna(), &SaveWikiPage { always: true, ..loose("Our home", "") }).await.unwrap();
    assert_eq!(known().await.1, Vec::<String>::new());
    kit.end().await;
}
