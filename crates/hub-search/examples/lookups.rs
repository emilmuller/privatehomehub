//! Asks the questions of `hub-eval/lookups` and counts how often the search finds the right thing. See the README there.
//!
//! - `cargo run --release -p hub-search --example lookups` searches by words only.
//! - `… lookups with bge-m3` also by meaning, with the numbers of that model from `vectors`.
//! - `show` says what went wrong with the ones to practise on. What went wrong with the others stays unsaid, because
//!   knowing it would spoil them.
//! - `tune` tries other weights on the ones to practise on, and says which are better. With several models, such as
//!   `with bge-m3,bekko-embedding-v1-a25m`, for all of them together.

#[path = "../tests/room/mod.rs"]
mod room;

use std::{
    collections::{BTreeMap, HashMap},
    error::Error,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use data_encoding::BASE64;
use hub_search::{Center, Centered, Hit, Key, Model, Part, Question, Shelf, Thing, Weights, search_with};
use room::Room;
use serde::Deserialize;
use uuid::Uuid;

type Result<T, E = Box<dyn Error>> = std::result::Result<T, E>;

#[derive(Deserialize)]
struct Home {
    viewers: BTreeMap<String, Vec<String>>,
    texts: Vec<Text>,
    questions: Vec<Asked>,
}

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../hub-eval/lookups")
}

impl Home {
    fn open(name: &str) -> Result<Self> {
        Ok(serde_json::from_slice(&fs::read(folder().join(name).with_extension("json"))?)?)
    }
}

#[derive(Deserialize)]
struct Text {
    id: String,
    audience: String,
    kind: String,
    title: String,
    #[serde(default)]
    within: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    only_words: bool,
    text: String,
}

#[derive(Deserialize)]
struct Asked {
    who: String,
    tests: String,
    words: String,
    find: Vec<String>,
}

/// What a model said about the texts and questions of a home, in the same order.
#[derive(Deserialize)]
struct Vectors {
    texts: Vec<String>,
    questions: Vec<String>,
}

/// Knows by heart what the real one said.
struct ByHeart {
    texts: HashMap<String, Vec<f32>>,
    questions: HashMap<String, Vec<f32>>,
}

impl ByHeart {
    fn open(model: &str, home: &str) -> Result<Self> {
        let vectors = fs::read(folder().join(format!("vectors/{model}.{home}.json")))?;
        Self::new(&Home::open(home)?, &serde_json::from_slice(&vectors)?)
    }

    fn new(home: &Home, vectors: &Vectors) -> Result<Self> {
        let numbers = |text: &String| -> Result<Vec<f32>> {
            Ok(BASE64.decode(text.as_bytes())?.into_iter().map(|byte| f32::from(byte.cast_signed())).collect())
        };
        // As `with_its_place` writes it.
        let written = |text: &Text| {
            let name = text.name.as_deref().unwrap_or_default();
            let lines = [text.title.trim(), text.within.trim(), name.trim(), text.text.trim()];
            lines.into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
        };
        let texts = home.texts.iter().zip(&vectors.texts).map(|(text, all)| Ok((written(text), numbers(all)?)));
        let questions = home.questions.iter().zip(&vectors.questions);
        let questions = questions.map(|(asked, all)| Ok((asked.words.clone(), numbers(all)?)));
        Ok(Self { texts: texts.collect::<Result<_>>()?, questions: questions.collect::<Result<_>>()? })
    }
}

impl Model for ByHeart {
    fn name(&self) -> &str {
        "by heart"
    }

    fn read(&self, texts: &[&str], is_question: bool) -> hub_search::Result<Vec<Vec<f32>>> {
        let known = if is_question { &self.questions } else { &self.texts };
        let read = |text: &&str| known.get(*text).unwrap_or_else(|| panic!("nobody read this: {text}")).clone();
        Ok(texts.iter().map(read).collect())
    }
}

/// One of the homes, with everything on its shelves.
struct Place {
    home: Home,
    shelves: BTreeMap<String, Shelf>,
    models: Vec<Arc<dyn Model>>,
}

#[derive(Default)]
struct Count {
    asked: u32,
    first: u32,
    among_five: u32,
    /// One divided by the place of the right answer.
    turned: f32,
    /// For questions without an answer.
    hits: usize,
    /// Something of their own that marks a conversation as private, although the answer is known to everybody.
    needlessly_private: u32,
}

impl Count {
    fn add(&mut self, other: &Self) {
        self.asked += other.asked;
        self.first += other.first;
        self.among_five += other.among_five;
        self.turned += other.turned;
        self.hits += other.hits;
        self.needlessly_private += other.needlessly_private;
    }

    fn share(&self, count: u32) -> f32 {
        100.0 * count as f32 / self.asked as f32
    }
}

const WITHOUT_ANSWER: [&str; 2] = ["none", "elses"];

impl Place {
    async fn open(room: &Room, name: &str, model: Option<&str>) -> Result<Self> {
        let home = Home::open(name)?;
        let database = format!("{name} {}", model.unwrap_or_default());
        let model = model.map(|model| {
            // The pairs come from this one.
            let center = Center::find(&ByHeart::open(model, "practice")?)?;
            let center = center.ok_or("this model does not know what belongs together")?;
            Ok::<_, Box<dyn Error>>(Arc::new(Centered::new(ByHeart::open(model, name)?, center)) as Arc<dyn Model>)
        });
        let models: Vec<Arc<dyn Model>> = model.transpose()?.into_iter().collect();
        let mut shelves = BTreeMap::new();
        for audience in home.viewers.values().flatten() {
            if !shelves.contains_key(audience) {
                shelves.insert(audience.clone(), room.shelf(&format!("{database} {audience}")).await);
            }
        }
        for (n, text) in home.texts.iter().enumerate() {
            let thing = Thing {
                key: Key::new("lookups", Uuid::from_u128(n as u128)),
                version: 1,
                kind: text.kind.clone().into(),
                title: text.title.clone(),
                within: text.within.clone(),
                parts: vec![Part {
                    name: text.name.clone(),
                    only_words: text.only_words,
                    text: text.text.clone(),
                    ..Part::default()
                }],
                at: None,
                labels: Vec::new(),
                with: Vec::new(),
            };
            shelves[&text.audience].change(&[thing], &[]).await?;
        }
        for model in &models {
            for shelf in shelves.values() {
                while shelf.read_some(model.clone()).await? {}
            }
        }
        Ok(Self { home, shelves, models })
    }

    fn text(&self, hit: &Hit) -> &Text {
        &self.home.texts[hit.key.id.as_u128() as usize]
    }

    async fn ask(&self, weights: &Weights, show: bool) -> Result<BTreeMap<&str, Count>> {
        let Self { home, shelves, models } = self;
        let mut counts: BTreeMap<&str, Count> = BTreeMap::new();
        for asked in &home.questions {
            let own: Vec<_> = home.viewers[&asked.who].iter().map(|audience| &shelves[audience]).collect();
            let question = Question { text: &asked.words, most: 8, ..Question::default() };
            let hits = search_with(weights, &own, &question, models).await?.hits;
            let found: Vec<&Text> = hits.iter().map(|hit| self.text(hit)).collect();
            for text in &found {
                assert!(home.viewers[&asked.who].contains(&text.audience), "{} must not see {}", asked.who, text.id);
            }
            let is_right = |text: &&Text| asked.find.contains(&text.id);
            let place = found.iter().position(is_right);
            let count = counts.entry(&asked.tests).or_default();
            count.asked += 1;
            count.first += u32::from(place == Some(0));
            count.among_five += u32::from(place.is_some_and(|place| place < 5));
            count.turned += place.map_or(0.0, |place| 1.0 / (place + 1) as f32);
            if asked.find.is_empty() {
                count.hits += found.len();
            } else {
                let mut answers = home.texts.iter().filter(is_right);
                let is_open = answers.all(|text| text.audience == "home");
                count.needlessly_private += u32::from(is_open && found.iter().any(|text| text.audience != "home"));
                count.hits += found.len();
            }
            if show && (place != Some(0) && !asked.find.is_empty() || asked.find.is_empty() && !found.is_empty()) {
                println!("{}: “{}” wants {:?}", asked.tests, asked.words, asked.find);
                for (hit, text) in hits.iter().zip(&found).take(4) {
                    println!("    {:.2} (words {:.2}, meaning {:.2}) {}", hit.score, hit.words, hit.meaning, text.id);
                }
            }
        }
        Ok(counts)
    }
}

fn show(name: &str, place: &Place, counts: BTreeMap<&str, Count>) {
    println!("\n{name}: {} texts, {} questions", place.home.texts.len(), place.home.questions.len());
    println!("{:10} {:>5} {:>7} {:>7} {:>6} {:>6} {:>8}", "", "asked", "first", "five", "mrr", "hits", "private");
    let mut all = Count::default();
    let line = |name: &str, count: &Count| {
        let (first, five) = (count.share(count.first), count.share(count.among_five));
        let (turned, hits) = (count.turned / count.asked as f32, count.hits as f32 / count.asked as f32);
        let Count { asked, needlessly_private, .. } = count;
        println!("{name:10} {asked:5} {first:6.0}% {five:6.0}% {turned:6.3} {hits:6.1} {needlessly_private:8}");
    };
    for (tests, count) in &counts {
        if WITHOUT_ANSWER.contains(tests) {
            let hits = count.hits as f32 / count.asked as f32;
            println!("{tests:10} {:5} {:>7} {:>7} {:>6} {hits:6.1}", count.asked, "", "", "");
            continue;
        }
        line(tests, count);
        all.add(count);
    }
    line("all", &all);
}

/// One number for how good an answer is. A right hit further down is worth less, and hits that are none cost something.
fn worth(counts: &BTreeMap<&str, Count>) -> f32 {
    let mut worth = 0.0;
    let mut asked = 0;
    for (tests, count) in counts {
        asked += count.asked;
        worth += if WITHOUT_ANSWER.contains(tests) {
            count.asked as f32 - 0.15 * count.hits as f32
        } else {
            count.turned - 0.01 * count.hits as f32 - 0.02 * count.needlessly_private as f32
        };
    }
    worth / asked as f32
}

/// The homes to practise on.
const PRACTICE: [&str; 3] = ["practice", "names", "lived_in"];

/// Changes one number at a time for as long as that helps.
async fn tune(places: &[Place]) -> Result<()> {
    let worth_of = async |weights: &Weights| -> Result<f32> {
        let mut sum = 0.0;
        for place in places {
            sum += worth(&place.ask(weights, false).await?) / places.len() as f32;
        }
        Ok(sum)
    };
    let mut best = Weights::default();
    let mut most = worth_of(&best).await?;
    println!("{most:.4} with {best:?}");
    let numbers: [fn(&mut Weights) -> &mut f32; 8] = [
        |weights| &mut weights.apart,
        |weights| &mut weights.close,
        |weights| &mut weights.title,
        |weights| &mut weights.whole_title,
        |weights| &mut weights.words,
        |weights| &mut weights.meaning,
        |weights| &mut weights.least,
        |weights| &mut weights.least_of_best,
    ];
    loop {
        let before = most;
        for number in &numbers {
            for step in [-0.2, -0.1, -0.05, -0.02, 0.02, 0.05, 0.1, 0.2] {
                let mut other = best;
                *number(&mut other) = (*number(&mut other) + step).clamp(0.0, 1.0);
                let worth = worth_of(&other).await?;
                if worth > most + 0.0005 {
                    (best, most) = (other, worth);
                }
            }
        }
        println!("{most:.4} with {best:?}");
        if most <= before {
            return Ok(());
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let has = |word: &str| words.iter().any(|known| known == word);
    let model = words.iter().position(|word| word == "with").and_then(|at| words.get(at + 1)).map(String::as_str);
    let room = Room::new().await;
    if has("tune") {
        let models: Vec<_> = model.map_or(vec![None], |models| models.split(',').map(Some).collect());
        let mut places = Vec::new();
        for (model, home) in models.iter().flat_map(|model| PRACTICE.map(|home| (*model, home))) {
            places.push(Place::open(&room, home, model).await?);
        }
        tune(&places).await?;
        room.end().await;
        return Ok(());
    }
    // Any weight can be tried out, such as `least=0.2`.
    let mut weights = Weights::default();
    for (name, value) in words.iter().filter_map(|word| word.split_once('=')) {
        let value = value.parse()?;
        match name {
            "words" => weights.words = value,
            "meaning" => weights.meaning = value,
            "whole_title" => weights.whole_title = value,
            "apart" => weights.apart = value,
            "close" => weights.close = value,
            "least" => weights.least = value,
            "least_of_best" => weights.least_of_best = value,
            other => return Err(format!("there is no weight {other}").into()),
        }
    }
    for name in PRACTICE.into_iter().chain(["held_out"]) {
        let place = Place::open(&room, name, model).await?;
        let counts = place.ask(&weights, has("show") && name != "held_out").await?;
        show(name, &place, counts);
    }
    room.end().await;
    Ok(())
}
