//! Skills: pages about how to do something, which can come from elsewhere and have files.

use hub_protocol::{
    Audience::{Home, Private},
    skills::INCLUDED,
    wiki::{AppliesTo, WikiLine, WikiOrigin},
};
use hub_wiki::{Brought, PageFile};

use super::*;

const MENU: &str = "# Steps\n\n1. Look at the calendar.\n2. Run scripts/plan.py.\n3. Ask who is at home.";

fn file(path: &str, text: &str) -> PageFile {
    PageFile { path: path.into(), bytes: text.as_bytes().to_vec() }
}

fn origin(version: &str) -> Option<WikiOrigin> {
    let from = "https://example.org/skills/menu".into();
    let digest = format!("sha of {version}");
    Some(WikiOrigin { from, version: version.into(), digest, license: Some("MIT".into()), head: Default::default() })
}

fn menu(page: Option<Uuid>, version: &str, text: &str, files: Vec<PageFile>) -> Brought {
    Brought {
        page,
        name: "Weekly menu".into(),
        about: "How to plan the meals of a week".into(),
        text: text.into(),
        applies_to: AppliesTo::WhenItFits,
        files,
        origin: origin(version),
    }
}

fn how_to(page: Option<Uuid>, text: &str) -> Write {
    Write {
        name: page.is_none().then(|| "Tax return".into()),
        needs_folder: false,
        applies_to: page.is_none().then_some(AppliesTo::WhenItFits),
        text: Some(text.into()),
        ..write(page, vec![])
    }
}

fn texts(page: &WikiPage) -> Vec<&str> {
    page.lines.iter().map(|line| line.text.as_str()).collect()
}

fn paths(page: &WikiPage) -> Vec<&str> {
    page.files.iter().map(|file| file.path.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_keeps_what_was_changed_here() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let first = vec![file("scripts/plan.py", "print(1)"), file("Notes.md", "Fish on Friday")];
    let id = wiki.bring(&anna(), menu(None, "1", MENU, first)).await.unwrap();
    let page = wiki.page(id, None, Sight::Open).await.unwrap();
    assert_eq!((page.card.applies_to.clone(), page.origin.clone()), (Some(AppliesTo::WhenItFits), origin("1")));
    assert_eq!(paths(&page), ["Notes.md", "scripts/plan.py"]);
    assert_eq!((page.files[1].size, page.lines[0].by.as_deref()), (8, Some("Anna")));
    assert_eq!(wiki.file(id, "scripts/plan.py", None, Sight::Open).await.unwrap().bytes, b"print(1)");
    assert!(matches!(wiki.file(id, "scripts", None, Sight::Open).await, Err(WikiError::NotFound)));

    // Emil and the AI change it, and then a newer version comes that says something else in one of the same places.
    let ours = |text: String| text.replace("Look at the calendar.", "Look at the calendar of the children.");
    wiki.save(&emil(), &changed(&page, |text| format!("{}\n4. No nuts for Emma.", ours(text)))).await.unwrap();
    assert_eq!(wiki.text_as_brought(id).await.unwrap().trim(), MENU);
    let newer = MENU.replace("Ask who is at home.", "Ask who eats at home.").replace("Look at", "Open");
    let newer = menu(Some(id), "2", &newer, vec![file("scripts/plan.py", "print(2)")]);
    assert_eq!(wiki.bring(&anna(), newer).await.unwrap(), id);
    let page = wiki.page(id, None, Sight::Open).await.unwrap();
    let now = texts(&page);
    for line in ["1. Look at the calendar of the children.", "1. Open the calendar.", "3. Ask who eats at home."] {
        assert!(now.contains(&line), "{line} is not in {now:?}");
    }
    assert!(now.contains(&"4. No nuts for Emma.") && !now.contains(&"3. Ask who is at home."), "{now:?}");
    assert_eq!((page.origin.clone(), paths(&page)), (origin("2"), vec!["scripts/plan.py"]));
    assert_eq!(wiki.file(id, "scripts/plan.py", None, Sight::Open).await.unwrap().bytes, b"print(2)");

    // Every version has the files that it had, also when it is restored, and also after the page was gone.
    let history = wiki.history(id, 10, Sight::Open).await.unwrap();
    let why: Vec<&str> = history.iter().map(|edit| edit.why.as_str()).collect();
    assert_eq!(why[0], "Updated from https://example.org/skills/menu");
    assert_eq!(*why.last().unwrap(), "Added from https://example.org/skills/menu");
    let then = wiki.page(id, Some(1), Sight::Open).await.unwrap();
    assert_eq!((paths(&then).len(), then.origin), (2, origin("1")));
    wiki.remove_page(&anna(), id).await.unwrap();
    assert!(matches!(wiki.files(id, Sight::Open).await, Err(WikiError::NotFound)));
    let back = wiki.go_back(&anna(), id, 1).await.unwrap();
    assert_eq!((paths(&back), back.origin.clone()), (vec!["Notes.md", "scripts/plan.py"], origin("1")));
    assert_eq!(wiki.file(id, "scripts/plan.py", None, Sight::Open).await.unwrap().bytes, b"print(1)");

    // Nothing leads out of the page.
    let wrong = menu(None, "1", MENU, vec![file("../plan.py", "print(1)")]);
    refused(wiki.bring(&anna(), Brought { name: "Other".into(), ..wrong }).await, "can't be the path");
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_others_wrote_asks_nothing_here() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    // The number would be a source of the page, and the wiki takes it out of the text.
    let theirs = "Sum with `=SUM(A1:A3)`.\n\n```live\nselect name from people\n```\n\nAlso `[^1]= name from people`.";
    let id = wiki.bring(&anna(), menu(None, "1", theirs, vec![])).await.unwrap();
    let page = wiki.page(id, None, Sight::Open).await.unwrap();
    let inert = ["Sum with ``=SUM(A1:A3)``.", "```text\nselect name from people\n```", "Also ``= name from people``."];
    assert_eq!((texts(&page), page.values.len()), (inert.to_vec(), 0));

    // It is the same text when it comes again, so there is nothing to work in.
    let more = format!("{theirs}\nThat is all.");
    wiki.bring(&anna(), menu(Some(id), "2", &more, vec![])).await.unwrap();
    let page = wiki.page(id, None, Sight::Open).await.unwrap();
    assert_eq!(texts(&page), [&inert[..], &["That is all."]].concat());
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_history_says_when_a_skill_is_used() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let included = WikiOrigin { from: format!("{INCLUDED}menu"), ..origin("1").unwrap() };
    let id = wiki.bring(&anna(), Brought { origin: Some(included), ..menu(None, "1", MENU, vec![]) }).await.unwrap();
    let page = wiki.page(id, None, Sight::All).await.unwrap();
    let off = SaveWikiPage { applies_to: Some(AppliesTo::Never), ..changed(&page, |text| text) };
    let page = wiki.save(&anna(), &off).await.unwrap().page;
    // Whoever sees no footnotes sends none, and that takes none away.
    let more = format!("{MENU}\n4. No nuts for Emma.");
    let more = SaveWikiPage { sources: Vec::new(), ..changed(&page, |_| more) };
    let page = wiki.save(&emil(), &more).await.unwrap().page;
    let by: Vec<_> = page.lines.iter().filter_map(|line| line.by.as_deref()).collect();
    assert_eq!(by, ["Anna", "Anna", "Anna", "Anna", "Emil"]);
    let is_noted = |line: &WikiLine| line.text.starts_with('#') || line.sources.len() == 1;
    assert!(page.lines.iter().all(is_noted), "{:?}", page.lines);
    let history = wiki.history(id, 10, Sight::All).await.unwrap();
    let used: Vec<_> = history.iter().map(|edit| edit.new_use.clone()).collect();
    assert_eq!(used, [None, Some(AppliesTo::Never), None]);
    assert_eq!(history[2].why, "Added from the skills included with your hub");
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn any_number_of_skills_can_be_off() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    for (use_it, names) in [(AppliesTo::WhenAsked, ["Menu", "Letters"]), (AppliesTo::Never, ["Taxes", "Trips"])] {
        for name in names {
            let skill = Brought { name: name.into(), applies_to: use_it.clone(), ..menu(None, "1", MENU, vec![]) };
            wiki.bring(&anna(), skill).await.unwrap();
        }
    }
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_is_found_by_where_it_is_from() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    let id = wiki.bring(&anna(), menu(None, "1", MENU, vec![])).await.unwrap();
    let known = wiki.brought().await.unwrap();
    assert_eq!((known.len(), known[0].page, known[0].origin.clone()), (1, id, origin("1").unwrap()));
    assert_eq!(wiki.free_name("weekly  Menu").await.unwrap(), "weekly  Menu 2");
    assert_eq!(wiki.free_name("Menu").await.unwrap(), "Menu");

    // What it is called here stays, also if the newer one has another name.
    let renamed = Brought { name: "Meals".into(), ..menu(Some(id), "2", MENU, vec![]) };
    wiki.bring(&anna(), renamed).await.unwrap();
    let known = wiki.brought().await.unwrap();
    assert_eq!((known[0].name.as_str(), known[0].origin.version.as_str()), ("Weekly menu", "2"));

    // New instructions get a page of their own and not this one.
    let always = Brought { name: "Rules".into(), applies_to: AppliesTo::Everything, ..menu(None, "1", MENU, vec![]) };
    let rules = wiki.bring(&anna(), always).await.unwrap();
    let new = wiki.instruct(&anna(), &AppliesTo::Everything, "Answer in Norwegian.").await.unwrap();
    assert_ne!(new.page, rules);
    let told = wiki.instructions(&[AppliesTo::Everything], Sight::Open).await.unwrap();
    assert_eq!(told.len(), 2, "the AI follows both");
    wiki.remove_page(&anna(), id).await.unwrap();
    assert_eq!(wiki.brought().await.unwrap().len(), 1);
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn files_go_with_their_page() {
    let kit = Kit::new().await;
    let mine = kit.wikis.of(Private, EMIL, EMIL).await.unwrap();
    let id = mine.bring(&emil(), menu(None, "1", MENU, vec![file("scripts/plan.py", "print(1)")])).await.unwrap();
    let annas = kit.wikis.of(Private, ANNA, ANNA).await.unwrap();
    assert!(matches!(annas.file(id, "scripts/plan.py", None, Sight::All).await, Err(WikiError::NotFound)));
    kit.wikis.show_to(&emil(), EMIL, id, Home).await.unwrap();
    let home = kit.wikis.home();
    let page = home.page(id, None, Sight::Open).await.unwrap();
    assert_eq!((paths(&page), page.origin.clone()), (vec!["scripts/plan.py"], origin("1")));
    assert_eq!(home.file(id, "scripts/plan.py", None, Sight::Open).await.unwrap().bytes, b"print(1)");
    assert!(matches!(mine.file(id, "scripts/plan.py", None, Sight::All).await, Err(WikiError::NotFound)));
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ai_rewrites_only_its_own_notes() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.of(Private, EMIL, EMIL).await.unwrap();
    let first = "1. Sign in.\n2. Press Next three times.\n3. Download the receipt.";
    let id = wiki.write(how_to(None, first)).await.unwrap().page;
    let page = wiki.page(id, None, Sight::Open).await.unwrap();
    assert_eq!((texts(&page).join("\n"), page.card.folder.as_str()), (first.into(), hub_wiki::INSTRUCTIONS));
    wiki.save(&emil(), &changed(&page, |text| format!("{text}\n\nNever send it without asking me."))).await.unwrap();

    // Only what is different gets a new line.
    let better = first.replace("Press Next three times", "Press Go to the end");
    let written = wiki.write(how_to(Some(id), &better)).await.unwrap();
    assert!(written.has_changed && written.notes.iter().any(|note| note.contains("they stay as they are")));
    let after = wiki.page(id, None, Sight::Open).await.unwrap();
    assert_eq!(texts(&after), ["1. Sign in.", "2. Press Go to the end.", "3. Download the receipt.", LAST]);
    assert_eq!((after.lines[0].number, after.lines[2].number), (page.lines[0].number, page.lines[2].number));

    // Emil decides when it applies by now, and the AI hears apart what he wants.
    let always = Write { applies_to: Some(AppliesTo::Everything), ..how_to(Some(id), &better) };
    refused(wiki.write(always).await, "only they decide when it applies");
    let told = wiki.instructions(&[AppliesTo::WhenItFits], Sight::Open).await.unwrap();
    assert_eq!(told[0].asked.trim(), LAST);
    assert!(told[0].noted.contains("Press Go to the end") && !told[0].noted.contains("Never send it"));

    // What it learned from something private is not there for anyone else, and facts are not written like this.
    let secret = how_to(Some(id), &better.replace("Sign in.", "Sign in as the owner of the company."));
    wiki.write(Write { private: true, ..secret }).await.unwrap();
    let open = wiki.page(id, None, Sight::Open).await.unwrap();
    assert!(!texts(&open).iter().any(|text| text.contains("company")), "{open:?}");
    let fact = Write { applies_to: None, name: Some("Emma".into()), ..how_to(None, "Emma is seven.") };
    refused(wiki.write(fact).await, "Everything else needs steps");
    kit.end().await;
}

const LAST: &str = "Never send it without asking me.";
