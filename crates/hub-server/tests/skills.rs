//! Skills and instructions that others wrote, from a file to a page of a wiki.

mod common;

use common::{TestHub, family, refusal};
use hub_client::{
    Session,
    protocol::{
        Audience, ProblemCode,
        skills::{AddSkills, AddedSkill, Adding, INCLUDED, Package},
        wiki::{AppliesTo, SaveWikiPage, WikiPage},
    },
};
use uuid::Uuid;

const LETTERS: &str = "---\nname: write-letters\ndescription: How to write a letter\nlicense: MIT\n---\n1. Begin with the date.\n2. Sum up with `=SUM(A1:A3)`.";

async fn add(session: &Session, package: &Package, audience: Audience) -> Vec<AddedSkill> {
    let skills = package.skills.iter().map(|one| one.path.clone());
    let paths = skills.chain(package.instructions.iter().map(|one| one.path.clone())).collect();
    session.add_skills(package.id, &AddSkills { paths, audience }).await.unwrap()
}

async fn open(session: &Session, name: &str, text: &str) -> Package {
    session.open_package(name, text.as_bytes().to_vec()).await.unwrap()
}

fn texts(page: &WikiPage) -> Vec<&str> {
    page.lines.iter().map(|line| line.text.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_becomes_a_page_and_stays_up_to_date() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let first = open(&emil, "letters.md", LETTERS).await;
    let [added] = add(&emil, &first, Audience::Private).await.try_into().unwrap();
    assert_eq!((added.name.as_str(), added.how), ("Write letters", Adding::New));
    let page = emil.wiki_page(Audience::Private, added.page).await.unwrap();
    assert_eq!(texts(&page), ["1. Begin with the date.", "2. Sum up with ``=SUM(A1:A3)``."]);
    assert_eq!(
        (page.card.applies_to.clone(), &*page.card.about),
        (Some(AppliesTo::WhenItFits), "How to write a letter")
    );
    let origin = page.origin.unwrap();
    assert_eq!((&*origin.from, origin.license.as_deref()), ("letters.md", Some("MIT")));

    // Once more is not twice, and what is new comes to the same page.
    let [same] = add(&emil, &first, Audience::Private).await.try_into().unwrap();
    assert_eq!((same.page, same.how), (added.page, Adding::Same));
    let newer = open(&emil, "letters.md", &format!("{LETTERS}\n3. Sign it.")).await;
    let [updated] = add(&emil, &newer, Audience::Private).await.try_into().unwrap();
    assert_eq!((updated.page, updated.how), (added.page, Adding::Updated));
    let page = emil.wiki_page(Audience::Private, added.page).await.unwrap();
    assert_eq!((page.lines.len(), texts(&page)[2]), (3, "3. Sign it."));

    // What comes with the hub is offered first, and becomes a page like the others.
    let lead = emil.look_for_skills("").await.unwrap().leads.remove(0);
    assert_eq!((&*lead.name, lead.link.starts_with(INCLUDED), lead.is_added), ("Orchestrator", true, false));
    for how in [Adding::New, Adding::Same] {
        let package = emil.look_for_skills(&lead.link).await.unwrap().package.unwrap();
        let [added] = add(&emil, &package, Audience::Home).await.try_into().unwrap();
        assert_eq!(added.how, how);
        let page = anna.wiki_page(Audience::Home, added.page).await.unwrap();
        assert_eq!((&page.card.about, page.origin.unwrap().from), (&lead.about, lead.link.clone()));
    }
    assert!(anna.look_for_skills("").await.unwrap().leads[0].is_added);

    // Something else with the same name gets a page of its own. A CLAUDE.md always applies.
    let other = open(&emil, "other.md", &LETTERS.replace("the date", "your name")).await;
    let [other] = add(&emil, &other, Audience::Private).await.try_into().unwrap();
    assert_eq!((&*other.name, other.how), ("Write letters 2", Adding::New));
    let rules = open(&emil, "CLAUDE.md", "Be brief.").await;
    let [rules] = add(&emil, &rules, Audience::Home).await.try_into().unwrap();
    let page = anna.wiki_page(Audience::Home, rules.page).await.unwrap();
    assert_eq!((page.card.applies_to.clone(), texts(&page)), (Some(AppliesTo::Everything), vec!["Be brief."]));

    // Anna gets neither at what Emil looks at nor at the private page.
    let picked = AddSkills { paths: vec![first.skills[0].path.clone()], audience: Audience::Private };
    let nobody = anna.add_skills(Uuid::now_v7(), &picked).await.unwrap_err().to_string();
    assert_eq!(anna.add_skills(first.id, &picked).await.unwrap_err().to_string(), nobody);
    assert!(anna.wiki_page(Audience::Private, added.page).await.is_err());
    // And nobody adds something for a group that they are not in.
    let annas = open(&anna, "letters.md", LETTERS).await;
    let elsewhere = AddSkills { audience: Audience::Circle(Uuid::now_v7()), ..picked };
    assert_eq!(refusal(anna.add_skills(annas.id, &elsewhere).await.unwrap_err()), ProblemCode::NotFound);
    let [own] = add(&anna, &annas, Audience::Private).await.try_into().unwrap();
    assert_eq!((own.how, own.page == added.page), (Adding::New, false));
    hub.running.stop().await.unwrap();
}

/// All that a `SKILL.md` can say, and what the hub has signs of its own for.
const MENU: &str = r#"---
name: weekly-menu
description: "Plans the meals of a week. Use it when someone asks \"What's for dinner?\""
disable-model-invocation: true
license: "MIT"
compatibility: "Needs Python 3"
metadata:
  author: "someone"
  version: "1.10"
allowed-tools: "Read Bash(git:*)"
argument-hint: "[days]"
---

# Weekly menu

Sum up with `=SUM(A1:A3)`, and [read more](references/more.md).

1. Look at the calendar:
   - who is at home
   - what is planned

   Then go on.
2. Run it:

   ```bash
   python scripts/plan.py --days 7
   ```

| Day | Meal |
| --- | --- |
| Monday | Fish |

> Ask before you buy something.
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_skill_leaves_as_it_came() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let menu = open(&emil, "menu.md", MENU).await;
    let [added] = add(&emil, &menu, Audience::Private).await.try_into().unwrap();
    let page = emil.wiki_page(Audience::Private, added.page).await.unwrap();
    assert_eq!(page.card.applies_to, Some(AppliesTo::WhenAsked), "it says so itself");
    assert_eq!(page.origin.as_ref().unwrap().needs(), Some("Needs Python 3"));

    let folder = emil.skill_folder(Audience::Private, added.page).await.unwrap();
    assert_eq!((&*folder.name, &*folder.files[0].path, folder.files.len()), ("weekly-menu", "SKILL.md", 1));
    assert_eq!(std::str::from_utf8(&folder.files[0].content.0).unwrap(), MENU);

    // The hub opens its own file again, and finds the same in there.
    let zip = emil.skill_zip(Audience::Private, added.page).await.unwrap();
    let again = emil.open_package("weekly-menu.zip", zip.clone()).await.unwrap();
    let [skill] = &again.skills[..] else { panic!("{again:#?}") };
    assert_eq!((&*skill.path, &skill.head), ("SKILL.md", &menu.skills[0].head));
    let [second] = add(&emil, &again, Audience::Private).await.try_into().unwrap();
    assert_eq!((&*second.name, second.how), ("Weekly menu 2", Adding::New));
    let second = emil.skill_folder(Audience::Private, second.page).await.unwrap();
    assert_eq!(second.name, "weekly-menu-2");

    // Whoever turns it off has decided that, also for a newer one.
    let off = SaveWikiPage { applies_to: Some(AppliesTo::Never), ..page.unchanged() };
    emil.save_wiki_page(&off).await.unwrap();
    let newer = open(&emil, "menu.md", &MENU.replace("disable-model-invocation: true\n", "")).await;
    let [newer] = add(&emil, &newer, Audience::Private).await.try_into().unwrap();
    assert_eq!((newer.page, newer.how), (added.page, Adding::Updated));
    let page = emil.wiki_page(Audience::Private, added.page).await.unwrap();
    assert_eq!(page.card.applies_to, Some(AppliesTo::Never));

    // Only a skill is a folder, and only for whoever sees it.
    let refused = [
        anna.skill_folder(Audience::Private, added.page).await.unwrap_err(),
        anna.skill_zip(Audience::Private, added.page).await.unwrap_err(),
    ];
    assert_eq!(refused.map(refusal), [ProblemCode::NotFound; 2]);
    let known = SaveWikiPage { applies_to: None, ..page.unchanged() };
    emil.save_wiki_page(&known).await.unwrap();
    let nothing = emil.skill_folder(Audience::Private, added.page).await.unwrap_err();
    assert_eq!(refusal(nothing), ProblemCode::NotFound);
    hub.running.stop().await.unwrap();
}
