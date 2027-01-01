//! Pictures in the text of a page.

use hub_protocol::{
    Audience::Private,
    Bytes,
    wiki::{SaveWithPictures, WikiFileCopy},
};

use super::*;

fn with(page: SaveWikiPage, pictures: &[(&str, &str)]) -> SaveWithPictures {
    let copy = |(path, content): &(&str, &str)| WikiFileCopy {
        path: (*path).into(),
        content: Bytes(content.as_bytes().to_vec()),
    };
    SaveWithPictures { page, pictures: pictures.iter().map(copy).collect() }
}

fn paths(page: &WikiPage) -> Vec<&str> {
    page.files.iter().map(|file| file.path.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_goes_with_its_line_and_comes_back_with_it() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let text = "Made in 2009.\n![Boiler](boiler-1.jpg)\n![Pump](pump-1.jpg)";
    let new = with(by_hand("Boiler", text), &[("boiler-1.jpg", "b"), ("pump-1.jpg", "p"), ("other-1.jpg", "o")]);
    let page = wiki.save_with_pictures(&anna(), new).await.unwrap().page;
    // Nobody would ever find one that the text doesn't show.
    assert_eq!(paths(&page), ["boiler-1.jpg", "pump-1.jpg"]);
    let id = page.card.id;

    let without = changed(&page, |text| text.replace("![Pump](pump-1.jpg)", "The pump is new."));
    let after = wiki.save(&emil(), &without).await.unwrap().page;
    assert_eq!(paths(&after), ["boiler-1.jpg"]);
    assert!(matches!(wiki.file(id, "pump-1.jpg", None, Sight::All).await, Err(WikiError::NotFound)));
    // It is still there for whoever looks at the earlier version.
    assert_eq!(paths(&wiki.page(id, Some(1), Sight::All).await.unwrap()), ["boiler-1.jpg", "pump-1.jpg"]);
    assert_eq!(wiki.file(id, "pump-1.jpg", Some(1), Sight::All).await.unwrap().bytes, b"p");

    // Undo writes the earlier text again if somebody has changed the page since.
    let back = changed(&after, |text| text.replace("The pump is new.", "![Pump](pump-1.jpg)"));
    let back = wiki.save(&anna(), &back).await.unwrap().page;
    assert_eq!(paths(&back), ["boiler-1.jpg", "pump-1.jpg"]);
    assert_eq!(wiki.file(id, "pump-1.jpg", None, Sight::All).await.unwrap().bytes, b"p");

    // A line that is there already doesn't get another picture behind its back, and nothing else gets in this way.
    let twice = with(changed(&back, |text| text + "\n![New](boiler-1.jpg)"), &[("boiler-1.jpg", "x")]);
    refused(wiki.save_with_pictures(&anna(), twice).await, "two files called");
    let program = with(changed(&back, |text| text + "\n![New](new.exe)"), &[("new.exe", "x")]);
    refused(wiki.save_with_pictures(&anna(), program).await, "isn't a picture");
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_learns_of_the_picture_in_a_line_that_they_do_not_see() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.mine(EMIL).await.unwrap();
    let open = SaveWikiPage { of: Private, ..by_hand("Presents", "Anna likes books.\n![Books](books-1.jpg)") };
    let page = wiki.save_with_pictures(&emil(), with(open, &[("books-1.jpg", "b")])).await.unwrap().page;
    let secret = changed(&page, |text| text + "\n![Ring](ring-1.jpg)");
    let secret = SaveWikiPage { private: true, ..secret };
    let page = wiki.save_with_pictures(&emil(), with(secret, &[("ring-1.jpg", "r")])).await.unwrap().page;
    assert_eq!(paths(&page), ["books-1.jpg", "ring-1.jpg"]);
    let id = page.card.id;
    assert_eq!(paths(&wiki.page(id, None, Sight::Open).await.unwrap()), ["books-1.jpg"]);
    assert_eq!(wiki.files(id, Sight::Open).await.unwrap().len(), 1);
    assert!(matches!(wiki.file(id, "ring-1.jpg", None, Sight::Open).await, Err(WikiError::NotFound)));
    assert!(wiki.file(id, "ring-1.jpg", None, Sight::All).await.is_ok());
    kit.end().await;
}
