//! What the pages say was done to them.

use hub_protocol::wiki::{WikiChange, WikiEdit};

use super::*;

/// As `before > after`, with nothing on the side where there was nothing.
fn changes(edit: &WikiEdit) -> Vec<String> {
    let words = |WikiChange { before, after }: &WikiChange| {
        format!("{} > {}", before.as_deref().unwrap_or_default(), after.as_deref().unwrap_or_default())
    };
    edit.changes.iter().map(words).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn it_says_what_is_different_and_nothing_that_is_hidden() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let bill = kit.drawer.put(Audience::Home, "Bill", "Dentist: 900 kroner", &[]);
    let steps = vec![
        add("## Teeth", vec![]),
        add("- The dentist cost **900 kroner**", from(Evidence::Thing(bill.clone()), "Dentist: 900 kroner")),
    ];
    let id = wiki.write(new_page("Emma", steps)).await.unwrap().page;
    let last = async || wiki.history(Some(id), 1, Sight::All).await.unwrap().remove(0);
    let first = last().await;
    assert_eq!((first.version, changes(&first)), (1, vec![" > The dentist cost 900 kroner".to_owned()]));

    // Two new lines, then another text for one of them, then only another order.
    let more = |text: &str| text.replacen("## Teeth", "- Shoes: 38\n- Likes [[Grey|grey]]\n\n## Teeth", 1);
    let now = page(&wiki, "Emma").await;
    wiki.save(&emil(), &changed(&now, |text| more(&text))).await.unwrap();
    assert_eq!(changes(&last().await), [" > Shoes: 38", " > Likes grey"]);
    let now = page(&wiki, "Emma").await;
    wiki.save(&anna(), &changed(&now, |text| text.replace("38", "39"))).await.unwrap();
    assert_eq!(changes(&last().await), ["Shoes: 38 > Shoes: 39"]);
    let now = page(&wiki, "Emma").await;
    let turned = |text: String| {
        let mut lines: Vec<&str> = text.lines().collect();
        let at = |words: &str| lines.iter().position(|line| line.contains(words)).unwrap();
        let (shoes, likes) = (at("Shoes"), at("Likes"));
        lines.swap(shoes, likes);
        lines.join("\n")
    };
    let other = SaveWikiPage { name: "Emma Hansen".into(), folder: "Family".into(), ..changed(&now, turned) };
    wiki.save(&emil(), &other).await.unwrap();
    let edit = last().await;
    assert_eq!(changes(&edit), Vec::<String>::new());
    assert_eq!((edit.former_name.as_deref(), edit.former_folder.as_deref()), (Some("Emma"), Some("People")));

    // Nobody learns from here what a document said that they may not see any more.
    kit.drawer.take(Audience::Home, &bill);
    let edits = wiki.history(Some(id), 10, Sight::All).await.unwrap();
    assert_eq!(edits.len(), 4);
    assert!(edits.iter().all(|edit| !format!("{edit:?}").contains("900")), "{edits:?}");
    kit.end().await;
}
