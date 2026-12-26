//! The name of a page leads there, wherever it stands.

use std::collections::BTreeSet;

use super::*;

/// What leads somewhere in the lines of a page, and where, without what somebody made a link.
fn mentioned(page: &WikiPage) -> Vec<(&str, protocol::Audience, Uuid)> {
    let in_line = |line: &'_ hub_protocol::wiki::WikiLine| {
        line.mentions.iter().map(|to| (to.at.clone(), to.of, to.page)).collect::<Vec<_>>()
    };
    let lines =
        page.lines.iter().flat_map(|line| in_line(line).into_iter().map(|(at, of, id)| (&line.text[at], of, id)));
    lines.collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_name_of_a_page_leads_there() {
    use protocol::Audience::{Home, Private};
    let kit = Kit::new().await;
    let (home, mine) = (kit.wikis.home(), kit.wikis.mine(EMIL).await.unwrap());
    let new = async |wiki: &Wiki, page: SaveWikiPage| wiki.save(&emil(), &page).await.unwrap().page.card.id;
    let emma = new(&home, by_hand("Emma", "Plays football")).await;
    let cabin = new(&home, by_hand("The cabin", "Has a red door")).await;
    let present = new(&mine, SaveWikiPage { of: Private, ..by_hand("Birthday", "Emma gets a bike") }).await;
    let summer = by_hand("Summer", "Emma sleeps at the cabin\nEmma's birthday: Birthday\nSee [[the cabin]] and Summer");
    let summer = new(&home, summer).await;

    // Only the first time, not where a link leads there as well, and never to what others may not know of.
    assert_eq!(mentioned(&page(&home, "Summer").await), [("Emma", Home, emma)]);
    assert_eq!(mentioned(&page(&mine, "Birthday").await), [("Emma", Home, emma)]);
    let from =
        async |name: &str| page(&home, name).await.linked_from.into_iter().map(|card| card.id).collect::<Vec<_>>();
    assert_eq!(from("Emma").await, [summer]);
    assert_eq!(from("The cabin").await, [summer]);
    assert!(from("Summer").await.is_empty());

    // It still leads there when the page has got another name, and does not count as one that nobody links to.
    let then = page(&home, "Emma").await;
    let renamed = SaveWikiPage { name: "Emma Berg".into(), ..changed(&then, |text| text) };
    home.save(&anna(), &renamed).await.unwrap();
    assert_eq!(mentioned(&page(&home, "Summer").await), [("Emma", Home, emma)]);
    for n in 0..5 {
        new(&home, by_hand(&format!("Page {n}"), "Something else")).await;
    }
    let faults = home.faults(Sight::All, &BTreeSet::new()).await.unwrap();
    let is_alone = |name: &str| faults.contains(&format!("No page links to “{name}”"));
    assert!(is_alone("Page 1") && is_alone("Summer") && !is_alone("Emma Berg") && !is_alone("The cabin"), "{faults:?}");
    assert_ne!(cabin, present);
    kit.end().await;
}
