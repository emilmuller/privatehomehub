//! What the family wants to be remembered, and the pages that the pretend keeper of the wiki makes of it and of their
//! documents.

use std::time::{Duration, Instant};

use anyhow::ensure;
use hub_client::{
    Session,
    protocol::{
        Audience,
        search::Find,
        wiki::{AppliesTo, NewInstruction, NewWikiMemo, SaveWikiPage, Topic, WikiPage},
    },
};
use serde_json::{Value, json};

use crate::{
    family::Family,
    pretend_ai::{self, Say},
};

const SERVICE: &str = "Rune from Oslo Varme serviced the boiler on 14 October 2026 and wrote it into the record";
const PENICILLIN: &str = "Emma is allergic to penicillin";
const NUTS: &str = "Emma cannot eat nuts, she is allergic to them";
const SIZE: &str = "Emma wears size 38 in shoes";
const LARGER_SIZE: &str = "Emma needs size 39 in shoes now, her winter boots are too small";
const JONAS: &str = "Leo's best friend is Jonas from his class, and his parents are called Siri and Omar";
const SUNDAYS: &str = "I come for dinner on Sundays, and I have a key to the house";
const CABIN: &str = "The cabin in Geilo has eight beds and no dishwasher, and Kari has the key";
const STRAWBERRIES: &str = "Mia cannot have strawberries, she gets a rash";
const COURSE: &str = "Alice has wished for a ceramics course since the summer";

/// A program on the page about the boiler, which shows the newest reading.
const GAUGE: &str = include_str!("programs/gauge.js");

/// What Bob adds to the same page. The assistant has made the tables before.
const BOILER_DATA: &str = "\
The valve behind the white panel squeaks when it is cold. That is harmless.

The next service is due on `= (max(day) + interval '1 year')::date from boiler_services where work = 'Service'`. \
All of them together have cost NOK `= sum(cost) from boiler_services`.

```live
select day, work, done_by, cost from boiler_services order by day desc
```

## Pressure this winter

```live line
select day, bar from boiler_pressure order by day
```";

const BOILER_MANUAL: &str = "Boiler manual.pdf";
const INSURANCE: &str = "Insurance 2026.pdf";
const PAINT: &str = "Paint colours.md";

/// How long the hub may take to read the documents, and the keeper to write the pages.
const LONGEST: Duration = Duration::from_secs(60);

/// A line of a page, the memo or the document that says so, and its words there. Headings have neither.
type Line = (&'static str, &'static str, &'static str);

struct Page {
    of: Audience,
    folder: &'static str,
    name: &'static str,
    about: Line,
    lines: &'static [Line],
    question: Option<&'static str>,
}

const PAGES: &[Page] = &[
    Page {
        of: Audience::Home,
        folder: "House",
        name: "Boiler",
        about: ("The heating boiler: pressure, error codes and service", BOILER_MANUAL, "Varmebo VK 24 heating boiler"),
        lines: &[
            ("- **Model:** Varmebo VK 24", BOILER_MANUAL, "Varmebo VK 24 heating boiler"),
            ("- **Serial number:** VK24-118-60233", BOILER_MANUAL, "Serial number: VK24-118-60233"),
            ("## Pressure", "", ""),
            (
                "- Between 1.2 and 1.8 bar when the heating is cold.",
                BOILER_MANUAL,
                "between 1.2 and 1.8 bar when the heating is cold",
            ),
            (
                "- To fill up, open the blue tap under the boiler slowly until the needle shows 1.5 bar, then close it.",
                BOILER_MANUAL,
                "until the needle shows 1.5 bar, then close it again",
            ),
            ("## Error codes", "", ""),
            ("| Code | What it means | What to do |", BOILER_MANUAL, "What to do"),
            ("|---|---|---|", "", ""),
            ("| E04 | Too little water | Fill up to 1.5 bar |", BOILER_MANUAL, "Fill up to 1.5 bar"),
            ("| E13 | Flue gas sensor | Turn it off and call the service |", BOILER_MANUAL, "Flue gas sensor"),
            ("## Service", "", ""),
            (
                "- Once a year. The warranty of six years on the heat exchanger depends on it.",
                BOILER_MANUAL,
                "Have the boiler serviced once a year",
            ),
            (
                "- Last serviced on 14 October 2026 by Rune from Oslo Varme.",
                SERVICE,
                "serviced the boiler on 14 October 2026",
            ),
            ("- Damage from burst pipes is covered by the [[Home insurance]].", INSURANCE, "water from burst pipes"),
        ],
        question: None,
    },
    Page {
        of: Audience::Home,
        folder: "House",
        name: "Home insurance",
        about: ("What the insurance of the house covers and how to report damage", INSURANCE, "Home insurance 2026"),
        lines: &[
            ("Fjordtrygg Forsikring, from 1 January to 31 December 2026.", INSURANCE, "1 January to 31 December 2026"),
            ("- The excess is NOK 6 000 for each claim.", INSURANCE, "NOK 6 000 for each claim"),
            ("- Bicycles are covered up to NOK 15 000 each if they were locked.", INSURANCE, "if they were locked"),
            ("- Report damage within 14 days.", INSURANCE, "Report damage within 14 days"),
            ("- **Burst pipes, day and night:** 800 00 417", INSURANCE, "800 00 417"),
        ],
        question: None,
    },
    Page {
        of: Audience::Home,
        folder: "House",
        name: "Paint",
        about: ("Which colors the rooms and the outside are painted in", PAINT, "Paint colours"),
        lines: &[
            ("- Living room: Fjellro 1622, matt.", PAINT, "Living room: walls Fjellro 1622, matt"),
            ("- Kitchen: cupboards NCS S 7502-B, half gloss.", PAINT, "cupboards NCS S 7502-B, half gloss"),
            ("- [[Emma]]'s room: Morning Mist 4618.", PAINT, "Emma's room: Morning Mist 4618"),
            (
                "- Outside: Barn Red 2008, two coats in June 2023. To be painted again around 2031.",
                PAINT,
                "Paint again around 2031",
            ),
            ("The leftover paint is in the shed.", PAINT, "What is left stands in the shed"),
        ],
        question: None,
    },
    Page {
        of: Audience::Home,
        folder: "People",
        name: "Emma",
        about: ("Emma's health, sizes and room", PENICILLIN, PENICILLIN),
        lines: &[
            ("## Health", "", ""),
            ("- Allergic to penicillin.", PENICILLIN, "allergic to penicillin"),
            ("- Allergic to nuts.", NUTS, "cannot eat nuts"),
            ("## Sizes", "", ""),
            ("- Shoes: 38.", SIZE, "size 38 in shoes"),
            ("- Shoes: 39.", LARGER_SIZE, "size 39 in shoes"),
            ("## Room", "", ""),
            ("- Painted in Morning Mist, which she chose. See [[Paint]].", PAINT, "She chose it herself"),
        ],
        question: Some("Which shoe size does Emma have, 38 or 39?"),
    },
    Page {
        of: Audience::Home,
        folder: "People",
        name: "Leo",
        about: ("Leo's friends", JONAS, "Leo's best friend"),
        lines: &[(
            "His best friend is Jonas from his class. The parents of Jonas are Siri and Omar.",
            JONAS,
            "best friend is Jonas from his class",
        )],
        question: Some("What is the phone number of the parents of Jonas?"),
    },
    Page {
        of: Audience::Home,
        folder: "People",
        name: "Mia",
        about: ("What Mia cannot eat", STRAWBERRIES, "Mia cannot have strawberries"),
        lines: &[("- No strawberries. She gets a rash.", STRAWBERRIES, "cannot have strawberries")],
        question: None,
    },
    Page {
        of: Audience::Home,
        folder: "People",
        name: "Rose",
        about: ("When Rose visits", SUNDAYS, "I come for dinner on Sundays"),
        lines: &[
            ("- Comes for dinner on Sundays.", SUNDAYS, "I come for dinner on Sundays"),
            ("- Has a key to the house.", SUNDAYS, "I have a key to the house"),
        ],
        question: None,
    },
    Page {
        of: Audience::Home,
        folder: "Trips",
        name: "Cabin in Geilo",
        about: ("The cabin for the winter break", CABIN, "The cabin in Geilo"),
        lines: &[
            ("- Eight beds, no dishwasher.", CABIN, "eight beds and no dishwasher"),
            ("- Kari has the key.", CABIN, "Kari has the key"),
        ],
        question: None,
    },
    Page {
        of: Audience::Private,
        folder: "Presents",
        name: "Alice",
        about: ("What Alice would like", COURSE, "Alice has wished for a ceramics course"),
        lines: &[("- A ceramics course, since the summer.", COURSE, "a ceramics course since the summer")],
        question: None,
    },
];

/// Everybody adds what they know, the keeper makes pages of it, and Bob and Alice change some of them.
pub async fn fill(family: &Family) -> anyhow::Result<()> {
    for (who, of, text) in [
        (&family.bob, Audience::Home, SERVICE),
        (&family.alice, Audience::Home, PENICILLIN),
        (&family.alice, Audience::Home, NUTS),
        (&family.alice, Audience::Home, SIZE),
        (&family.rose, Audience::Home, LARGER_SIZE),
        (&family.alice, Audience::Home, JONAS),
        (&family.rose, Audience::Home, SUNDAYS),
        (&family.bob, Audience::Home, CABIN),
        (&family.bob, Audience::Private, COURSE),
    ] {
        who.add_wiki_memo(&NewWikiMemo { of, text: text.into() }).await?;
    }
    // The keeper can only rest a line on what the hub has read.
    let written =
        [(BOILER_MANUAL, "blue tap under the boiler"), (INSURANCE, "Fjordtrygg Forsikring"), (PAINT, "Morning Mist")];
    until_none_is_missing(async || {
        let mut missing = Vec::new();
        for (document, words) in written {
            // With an embedding model, the search always finds something.
            let find = Find { text: words.into(), most: 10, is_long: true, ..Find::default() };
            let finds = family.bob.find(&find).await?.finds;
            if !finds.iter().any(|found| found.title == document && found.text.contains(words)) {
                missing.push(document);
            }
        }
        Ok(missing)
    })
    .await?;
    family.bob.ai().tidy().await?;
    until_none_is_missing(async || {
        let cards = family.bob.wiki().await?;
        let is_there = |page: &Page| cards.iter().any(|card| card.of == page.of && card.name == page.name);
        // Mia is only there if somebody spoke about her in a chat of the whole family.
        Ok(PAGES.iter().filter(|page| page.name != "Mia" && !is_there(page)).map(|page| page.name).collect())
    })
    .await?;

    pretend_ai::ask(&family.bob, "Please keep track of the boiler: every service, and the pressure each week").await?;
    let boiler = page(&family.bob, "Boiler").await?;
    let text = format!("{}\n\n{BOILER_DATA}\n\n```live\n{GAUGE}```", boiler.text);
    save(&family.bob, &boiler, text).await?;
    let cabin = page(&family.alice, "Cabin in Geilo").await?;
    let text = format!("{}\n- Bring slippers, the floor in the bathroom is cold.", cabin.text);
    save(&family.alice, &cabin, text).await?;
    for_the_parents(family).await?;
    for (applies_to, text) in [
        (AppliesTo::Everything, "Keep answers short, and use bullet points for lists."),
        (AppliesTo::Everything, "I'm vegetarian. Suggest recipes without meat."),
        (AppliesTo::Everything, "Every Sunday at six, help me plan the week's dinners."),
        (Topic::mail().into(), "Put bills into the calendar on the day they are due."),
        (Topic::mail().into(), "Don't notify me about parcels, the app of the carrier does that."),
    ] {
        family.bob.instruct(&NewInstruction { of: Audience::Private, applies_to, text: text.into() }).await?;
    }
    let text = "Always write down the technician, so that we can ask for the same one.".into();
    let applies_to = Topic::table("boiler_services").into();
    family.alice.instruct(&NewInstruction { of: Audience::Home, applies_to, text }).await?;
    Ok(())
}

/// There is a page about Leo for everyone already. This one has what only his parents need to know.
async fn for_the_parents(family: &Family) -> anyhow::Result<()> {
    let circles = family.bob.circles().await?;
    let parents = circles.iter().find(|circle| circle.name.as_deref() == Some("Parents"));
    let Some(parents) = parents.map(|parents| Audience::Circle(parents.id)) else { return Ok(()) };
    let page = SaveWikiPage {
        of: parents,
        id: None,
        folder: "Family".into(),
        name: "Leo Berg".into(),
        about: "Health and school, for us only".into(),
        always: false,
        applies_to: None,
        private: false,
        text: "## Health\n- Two puffs of the blue inhaler before judo.\n- Next check of his asthma in March 2027.\n\n\
               ## School\n- Talks to the school nurse on Thursdays. Ask him about it, he likes to tell."
            .into(),
        version: 0,
        shown: vec![],
        sources: vec![],
    };
    family.alice.save_wiki_page(&page).await?;
    Ok(())
}

async fn until_none_is_missing(missing: impl AsyncFn() -> anyhow::Result<Vec<&'static str>>) -> anyhow::Result<()> {
    let began = Instant::now();
    loop {
        let missing = missing().await?;
        if missing.is_empty() {
            return Ok(());
        }
        ensure!(began.elapsed() < LONGEST, "Waited too long for {}", missing.join(", "));
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn page(who: &Session, name: &str) -> anyhow::Result<WikiPage> {
    let cards = who.wiki().await?;
    let card = cards.iter().find(|card| card.name == name && card.of == Audience::Home);
    ensure!(card.is_some(), "The wiki has no page “{name}”");
    Ok(who.wiki_page(Audience::Home, card.map(|card| card.id).unwrap_or_default()).await?)
}

async fn save(who: &Session, page: &WikiPage, text: String) -> anyhow::Result<()> {
    let WikiPage { card, version, lines, sources, .. } = page;
    let change = SaveWikiPage {
        of: card.of,
        id: Some(card.id),
        folder: card.folder.clone(),
        name: card.name.clone(),
        about: card.about.clone(),
        always: card.always,
        applies_to: card.applies_to.clone(),
        private: false,
        text,
        version: *version,
        shown: lines.iter().map(|line| line.number).collect(),
        sources: sources.iter().map(|source| source.id).collect(),
    };
    who.save_wiki_page(&change).await?;
    Ok(())
}

/// The id at the end of a line of a list.
fn id_in(line: &str) -> Option<String> {
    line.rsplit_once("id ").map(|(_, id)| id.trim_end_matches([')', ' ']).to_owned())
}

/// What the keeper does: whose wiki it looks after, what is new, what the tools said, and how often it was asked since.
pub fn keep(of: Audience, new: &str, results: &str, turn: usize) -> Say {
    if new.contains("no line of the wiki rests on these yet") {
        let ids = new.lines().filter(|line| line.starts_with("- ")).filter_map(id_in);
        let input = json!({ "ids": ids.collect::<Vec<_>>(), "reason": "passing" });
        return match turn {
            0 => Say { calls: vec![("leave_out", input)], ..Say::default() },
            _ => Say { text: "The other ones don't belong on a page.", ..Say::default() },
        };
    }
    let is_missing =
        |page: &&Page| page.of == of && !new.contains(&format!("- {}/{}: ", page.folder, page.name).to_lowercase());
    let missing: Vec<&Page> = PAGES.iter().filter(is_missing).collect();
    if turn > 1 {
        tracing::debug!("What the wiki says about the pages of its keeper: {results}");
    }
    if turn == 0 && of == Audience::Home && !missing.is_empty() {
        let look = |name: &str| ("search", json!({ "query": name }));
        return Say { calls: [BOILER_MANUAL, INSURANCE, PAINT].map(look).into(), ..Say::default() };
    }
    let id = |source: &str| -> Option<String> {
        // Memos are listed with what is new, and documents were searched for.
        new.lines()
            .find(|line| line.starts_with(&format!("- “{}”", source.to_lowercase())))
            .or_else(|| results.lines().find(|line| line.contains(&format!("“{source}”"))))
            .and_then(id_in)
    };
    let sources = |(_, source, quote): &Line| -> Option<Value> {
        match *source {
            "" => Some(json!([])),
            source => Some(json!([{ "id": id(source)?, "quote": quote }])),
        }
    };
    let write = |page: &&Page| {
        let mut size = None;
        let step = |(at, line): (usize, &Line)| {
            let mut step = json!({
                "do": "add",
                "text": line.0,
                "space_before": line.0.starts_with("## "),
                "sources": sources(line)?,
            });
            match line.1 {
                // The lines of a new page are numbered from 1.
                SIZE => size = Some(at + 1),
                LARGER_SIZE => step["against"] = json!(size),
                _ => {}
            }
            Some(step)
        };
        let steps: Vec<Value> = page.lines.iter().enumerate().filter_map(step).collect();
        let input = json!({
            "name": page.name,
            "folder": page.folder,
            "about": { "text": page.about.0, "sources": sources(&page.about)? },
            "steps": steps,
            "questions": page.question.as_slice(),
            "why": format!("Added what is known about “{}”", page.name),
        });
        Some(("write_page", input))
    };
    let calls: Vec<_> = if turn <= 1 { missing.iter().filter_map(write).collect() } else { Vec::new() };
    match calls.is_empty() {
        true => Say { text: "The wiki is up to date.", ..Say::default() },
        false => Say { calls, ..Say::default() },
    }
}
