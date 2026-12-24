//! Measures how fast the models are here, and how much memory they take.
//!
//! `cargo run --release -p hub-meaning --example speed <folder for the models> [small|strong] [threads]`

use std::{error::Error, fs, path::Path, time::Instant};

use hub_meaning::{Local, SMALL, STRONG};
use hub_search::Model;
use serde::Deserialize;
use sysinfo::{ProcessesToUpdate, System};

#[derive(Deserialize)]
struct Home {
    texts: Vec<Text>,
    questions: Vec<Question>,
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

#[derive(Deserialize)]
struct Question {
    words: String,
}

fn memory() -> Result<u64, Box<dyn Error>> {
    let this = sysinfo::get_current_pid()?;
    let mut system = System::new()?;
    system.refresh_processes(ProcessesToUpdate::Some(&[this]), true);
    Ok(system.process(this).map_or(0, |process| process.memory()) / 1_000_000)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut words = std::env::args().skip(1);
    let folder = words.next().ok_or("where are the models?")?;
    let which = words.next();
    let threads: Vec<usize> = words.next().map_or(Ok(vec![4, 16]), |n| n.parse().map(|n| vec![n]))?;
    let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hub-eval/lookups/practice.json");
    let home: Home = serde_json::from_slice(&fs::read(home)?)?;
    let all: Vec<&str> = home.texts.iter().flat_map(|text| text.text.split_whitespace()).collect();
    let texts: Vec<String> =
        (0..256).map(|n| (0..100).map(|m| all[(n * 37 + m) % all.len()]).collect::<Vec<_>>().join(" ")).collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();

    for kind in [&SMALL, &STRONG] {
        if which.as_ref().is_some_and(|which| (which == "small") != std::ptr::eq(kind, &SMALL)) {
            continue;
        }
        for &threads in &threads {
            let before = memory()?;
            let start = Instant::now();
            let model = Local::open_with(kind, Path::new(&folder), threads).await?;
            let (opened, light) = (start.elapsed(), memory()?.saturating_sub(before));
            let start = Instant::now();
            model.expect().await?;
            let loaded = start.elapsed();
            model.read(&texts[..threads.min(16)], false)?;
            let start = Instant::now();
            // As many at once as the search gives it.
            for some in texts.chunks(16) {
                model.read(some, false)?;
            }
            let by_16 = texts.len() as f32 / start.elapsed().as_secs_f32();
            let start = Instant::now();
            model.read(&texts, false)?;
            let at_once = texts.len() as f32 / start.elapsed().as_secs_f32();
            let start = Instant::now();
            for question in &home.questions {
                model.read(&[&question.words], true)?;
            }
            let question = start.elapsed().as_secs_f32() * 1000.0 / home.questions.len() as f32;
            println!(
                "{} with {threads} threads: {at_once:.1} texts/s ({by_16:.1} in groups of 16), {question:.1} ms for a question, \
                 opened in {opened:.2?} ({light} MB), loaded in {loaded:.2?}, {} MB",
                kind.name,
                memory()?.saturating_sub(before)
            );
        }
    }
    Ok(())
}
