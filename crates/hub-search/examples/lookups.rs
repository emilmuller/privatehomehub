//! Asks the questions of `hub-eval/lookups` and counts how often the search finds the right thing. See the README there.
//!
//! `cargo run --release -p hub-search --example lookups` shows both files. Add `show` to see what went wrong with the ones
//! to practise on. What went wrong with the others stays unsaid, because knowing it would spoil them.

use std::{collections::BTreeMap, error::Error, fs, path::Path};

use hub_search::{Key, Question, Shelf, Thing, search};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
struct Home {
    viewers: BTreeMap<String, Vec<String>>,
    texts: Vec<Text>,
    questions: Vec<Asked>,
}

#[derive(Deserialize)]
struct Text {
    id: String,
    audience: String,
    kind: String,
    title: String,
    text: String,
}

#[derive(Deserialize)]
struct Asked {
    who: String,
    tests: String,
    words: String,
    find: Vec<String>,
}

#[derive(Default)]
struct Count {
    asked: u32,
    first: u32,
    among_five: u32,
    /// For questions without an answer.
    hits: usize,
    /// Something of their own that marks a conversation as private, although the answer is known to everybody.
    needlessly_private: u32,
}

fn main() -> Result<(), Box<dyn Error>> {
    let show = std::env::args().any(|word| word == "show");
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hub-eval/lookups");
    for (name, show) in [("practice", show), ("held_out", false)] {
        let home: Home = serde_json::from_slice(&fs::read(folder.join(name).with_extension("json"))?)?;
        let place = tempfile::tempdir()?;
        let mut shelves = BTreeMap::new();
        for audience in home.viewers.values().flatten() {
            if !shelves.contains_key(audience) {
                shelves.insert(audience.clone(), Shelf::open(&place.path().join(audience.replace(':', "-")))?);
            }
        }
        for (n, text) in home.texts.iter().enumerate() {
            let thing = Thing {
                key: Key::new("lookups", Uuid::from_u128(n as u128)),
                version: 1,
                kind: text.kind.clone().into(),
                title: text.title.clone(),
                within: String::new(),
                parts: vec![text.text.clone().into()],
                at: None,
                labels: Vec::new(),
            };
            shelves[&text.audience].change(&[thing], &[])?;
        }

        let mut counts: BTreeMap<&str, Count> = BTreeMap::new();
        for asked in &home.questions {
            let own: Vec<_> = home.viewers[&asked.who].iter().map(|audience| &shelves[audience]).collect();
            let question = Question { text: &asked.words, most: 8, ..Question::default() };
            let hits = search(&own, &question, &[])?.hits;
            let found: Vec<&Text> = hits.iter().map(|hit| &home.texts[hit.key.id.as_u128() as usize]).collect();
            for text in &found {
                assert!(home.viewers[&asked.who].contains(&text.audience), "{} must not see {}", asked.who, text.id);
            }
            let is_right = |text: &&Text| asked.find.contains(&text.id);
            let place = found.iter().position(is_right);
            let count = counts.entry(&asked.tests).or_default();
            count.asked += 1;
            count.first += u32::from(place == Some(0));
            count.among_five += u32::from(place.is_some_and(|place| place < 5));
            if asked.find.is_empty() {
                count.hits += found.len();
            } else {
                let mut answers = home.texts.iter().filter(is_right);
                let is_open = answers.all(|text| text.audience == "home");
                count.needlessly_private += u32::from(is_open && found.iter().any(|text| text.audience != "home"));
            }
            if show && (place != Some(0) && !asked.find.is_empty() || asked.find.is_empty() && !found.is_empty()) {
                println!("{}: “{}” wants {:?}", asked.tests, asked.words, asked.find);
                for (hit, text) in hits.iter().zip(&found).take(4) {
                    println!("    {:.2} (words {:.2}, meaning {:.2}) {}", hit.score, hit.words, hit.meaning, text.id);
                }
            }
        }

        println!("\n{name}: {} texts, {} questions", home.texts.len(), home.questions.len());
        println!("{:10} {:>5} {:>7} {:>7} {:>6} {:>8}", "", "asked", "first", "five", "hits", "private");
        let mut all = Count::default();
        for (tests, count) in counts {
            let Count { asked, first, among_five, hits, needlessly_private } = count;
            if ["none", "elses"].contains(&tests) {
                println!("{tests:10} {asked:5} {:>7} {:>7} {:6.1}", "", "", hits as f32 / asked as f32);
                continue;
            }
            let share = |count: u32| 100.0 * count as f32 / asked as f32;
            println!(
                "{tests:10} {asked:5} {:6.0}% {:6.0}% {:>6} {needlessly_private:8}",
                share(first),
                share(among_five),
                ""
            );
            all.asked += asked;
            all.first += first;
            all.among_five += among_five;
            all.needlessly_private += needlessly_private;
        }
        let share = |count: u32| 100.0 * count as f32 / all.asked as f32;
        let (first, five) = (share(all.first), share(all.among_five));
        println!("{:10} {:5} {first:6.0}% {five:6.0}% {:>6} {:8}", "all", all.asked, "", all.needlessly_private);
    }
    Ok(())
}
