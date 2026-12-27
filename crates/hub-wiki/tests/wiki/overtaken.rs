//! A fact that is changed on one page is found on the others.

use hub_wiki::Overtaken;

use super::*;

/// What stands on other pages of a home, so that some words are in many lines and others are not.
const MORE: &str = "The house is from 1987\nThe roof is from 2011\nThe car is a Volvo and it is red\nLeo starts football at 17\n\
                    The cat is called Milo\nThe boat is at the marina\nThe school is at the end of the road\nGrandma likes \
                    tea and cake\nThe bike is in the garage\nLeo is allergic to cats";

/// A line on one page, what it becomes, and a line on another page.
type Case = (&'static str, &'static str, &'static str, &'static str, &'static str);

const STILL_SAY_IT: &[Case] = &[
    ("School", "Emma starts at 8", "Emma starts at 8:30", "Emma", "School starts at 8"),
    ("Boiler", "The pressure should be 1.5 bar", "The pressure should be 1.8 bar", "House", "The boiler needs 1.5 bar"),
    ("Emma", "Emma bruker sko i størrelse 38", "Emma bruker sko i størrelse 39", "Gaver", "Emma har skostørrelse 38"),
    ("Emma", "Allergic to nuts", "Allergic to nuts and eggs", "Parties", "Emma is allergic to nuts"),
    ("The garage", "The door is green", "The door is red", "Paint", "The garage has a green door"),
    (
        "Dentist",
        "The next appointment is on 3 March",
        "The next appointment is on 10 April",
        "Leo",
        "Dentist on 3 March",
    ),
    ("Wi-Fi", "The guest network is called Berg", "The guest network is called Fjell", "Guests", "Guest network: Berg"),
    (
        "Car",
        "The next service is in May 2027",
        "The next service is in June 2027",
        "Costs",
        "Car service in May 2027: 5000",
    ),
    ("Nora", "Has the spare key", "Gave the spare key back to us", "Keys", "Nora has the spare key"),
];

const SAY_SOMETHING_ELSE: &[Case] = &[
    // The same about somebody else.
    ("Emma", "Shoe size: 38", "Shoe size: 39", "Leo", "Shoe size: 38"),
    // Something else about her.
    ("School", "Emma starts at 8", "Emma starts at 8:30", "Football", "Emma starts at 17"),
    ("Emma", "Plays football on Tuesdays", "Plays football on Mondays", "Music", "Emma has a piano lesson on Tuesdays"),
    // It is right already.
    ("School", "Emma starts at 8", "Emma starts at 8:30", "Emma", "School starts at 8:30"),
    // Only the wording is different.
    ("Boiler", "The pressure should be 1.5 bar", "The pressure has to be 1.5 bar", "House", "The boiler needs 1.5 bar"),
];

async fn found(wiki: &Wiki, case: &Case) -> Vec<Overtaken> {
    let (page, before, after, other, line) = *case;
    let first = wiki.save(&emil(), &by_hand(page, before)).await.unwrap().page;
    let second = wiki.save(&emil(), &by_hand(other, line)).await.unwrap().page;
    let since = Timestamp::now();
    assert_eq!(wiki.overtaken(since, Sight::All).await.unwrap(), []);
    wiki.save(&anna(), &changed(&first, |text| text.replace(before, after))).await.unwrap();
    let found = wiki.overtaken(since, Sight::All).await.unwrap();
    assert_eq!(wiki.overtaken(Timestamp::now(), Sight::All).await.unwrap(), []);
    for page in [first, second] {
        wiki.remove_page(&emil(), page.card.id).await.unwrap();
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn what_changes_on_one_page_is_found_on_the_others() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    wiki.save(&emil(), &by_hand("More", MORE)).await.unwrap();
    let mut wrong = Vec::new();
    for case in STILL_SAY_IT {
        let found = found(&wiki, case).await;
        let is_right = found.iter().any(|found| {
            let source = found.by.source.as_ref().map(|(_, quote)| quote.as_str());
            (found.name.as_str(), found.text.as_str()) == (case.3, case.4)
                && (found.by.before.as_str(), found.by.after.as_str(), source) == (case.1, case.2, Some(case.2))
        });
        if !is_right || found.len() != 1 {
            wrong.push((case, found));
        }
    }
    for case in SAY_SOMETHING_ELSE {
        let found = found(&wiki, case).await;
        if !found.is_empty() {
            wrong.push((case, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_keeper_hears_of_it_at_once() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    wiki.save(&emil(), &by_hand("More", MORE)).await.unwrap();
    let said = async |text: &str| {
        let memo = kit.remember(&[Audience::Home], text, text, false).await;
        from(Evidence::Source(memo), text)
    };
    let letter = said("The insurance costs 4200 a year").await;
    let house = wiki.write(new_page("House", vec![add("Forsikringen koster 4200", letter.clone())])).await.unwrap();
    // It has other words and names nothing, but it was known from the same ones.
    let costs = wiki.write(new_page("Costs", vec![add("Insurance: 4200 a year", letter.clone())])).await.unwrap();
    let new = said("The insurance costs 4900 a year now").await;
    let replace =
        |number, text: &str| vec![Step::Replace { number, text: text.into(), cites: new.clone(), check_on: None }];
    let now = replace(house.lines[0], "Forsikringen koster 4900");
    let written = wiki.write(write(Some(house.page), now)).await.unwrap();
    let note = written.notes.iter().find(|note| note.contains("still says")).expect("it hears of the other line");
    assert!(note.contains("“Costs”") && note.contains("Insurance: 4200 a year"), "{note}");

    // Once it is changed as well, there is nothing left to say.
    let written = wiki.write(write(Some(costs.page), replace(costs.lines[0], "Insurance: 4900 a year"))).await.unwrap();
    assert!(!written.notes.iter().any(|note| note.contains("still says")), "{:?}", written.notes);
    assert_eq!(wiki.overtaken(Timestamp::UNIX_EPOCH, Sight::All).await.unwrap(), []);
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_somebody_decided_against_is_found_too() {
    let kit = Kit::new().await;
    let wiki = kit.wikis.home();
    wiki.save(&emil(), &by_hand("More", MORE)).await.unwrap();
    let school = wiki.save(&emil(), &by_hand("School", "Emma starts at 8")).await.unwrap().page;
    wiki.save(&emil(), &by_hand("Emma", "School starts at 8")).await.unwrap();
    let new = kit.remember(&[Audience::Home], "Emma starts at 9", "she starts at 9 now", false).await;
    let against = Step::Add {
        at: Place::End,
        text: "Emma starts at 9".into(),
        gap: false,
        cites: from(Evidence::Source(new), "she starts at 9 now"),
        against: Some(Other::Number(school.lines[0].number)),
        check_on: None,
    };
    let written = wiki.write(write(Some(school.card.id), vec![against])).await.unwrap();
    assert_eq!(wiki.overtaken(Timestamp::UNIX_EPOCH, Sight::All).await.unwrap(), []);
    wiki.settle(&anna(), school.card.id, written.lines[0], school.lines[0].number).await.unwrap();
    let found = wiki.overtaken(Timestamp::UNIX_EPOCH, Sight::All).await.unwrap();
    assert_eq!(found.iter().map(|found| found.text.as_str()).collect::<Vec<_>>(), ["School starts at 8"]);
    kit.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_of_ones_own_follows_the_family() {
    let kit = Kit::new().await;
    let (home, mine) = (kit.wikis.home(), kit.wikis.mine(EMIL).await.unwrap());
    let school = home.save(&anna(), &by_hand("School", "Emma starts at 8")).await.unwrap().page;
    let own = |name: &str, text: &str, private| SaveWikiPage {
        of: protocol::Audience::Private,
        private,
        ..by_hand(name, text)
    };
    mine.save(&emil(), &own("My mornings", "I take Emma to school at 8, it starts at 8", true)).await.unwrap();
    home.save(&anna(), &changed(&school, |text| text.replace("at 8", "at 9"))).await.unwrap();
    let names = |found: Vec<Overtaken>| found.into_iter().map(|found| found.name).collect::<Vec<_>>();
    assert_eq!(names(mine.overtaken(Timestamp::UNIX_EPOCH, Sight::All).await.unwrap()), ["My mornings"]);
    // Whoever may not see the line does not hear of it, and the family never does.
    assert!(mine.overtaken(Timestamp::UNIX_EPOCH, Sight::Open).await.unwrap().is_empty());
    assert!(home.overtaken(Timestamp::UNIX_EPOCH, Sight::All).await.unwrap().is_empty());
    kit.end().await;
}
