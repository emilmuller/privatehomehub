//! Measures how well the models write down what is said, with a set such as FLEURS by Google (CC BY 4.0):
//! `score <folder for the models> <country> <test.tsv> <folder with its sounds> <how many>`
//!
//! The third column of the table is what is said. The score is the share of words that are wrong, missing or too many.

use std::{fs::File, io::BufReader, path::Path, time::Instant};

use hub_hearing::{EUROPEAN, Hearing, Kind, Sound, Whole};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, country, table, sounds, count] = &args[..] else {
        return Err("score <folder> <country> <test.tsv> <sounds> <count>".into());
    };
    let table = std::fs::read_to_string(table)?;
    let lines = table.lines().filter_map(|line| {
        let mut columns = line.split('\t');
        Some((columns.nth(1)?, columns.next()?))
    });
    // The same sentence is there several times in a row, by different people.
    let all: Vec<_> = lines.step_by(3).take(count.parse()?).collect();
    let home = Kind::spoken_in(Some(country));
    let ways = [
        ("both", Hearing::new(folder, home)),
        (home.name, Hearing::only(folder, home)),
        (EUROPEAN.name, Hearing::only(folder, &EUROPEAN)),
    ];
    for (name, hearing) in ways {
        let (mut wrong, mut words, mut seconds, start) = (0, 0, 0., Instant::now());
        let (mut sure, mut examples) = (Vec::new(), Vec::new());
        for (file, said) in &all {
            let path = Path::new(sounds).join(file);
            let whole = File::open(&path)?;
            let len = whole.metadata()?.len();
            let sound = Sound::open(Whole(BufReader::new(whole), len), file).ok_or("no sound")?;
            seconds += sound.seconds().unwrap_or(0.);
            let heard = hearing.listen(sound, f32::MAX).await?;
            let text: Vec<_> = heard.words.iter().map(|word| word.text.as_str()).collect();
            let (is, should) = (plain(&text.join(" ")), plain(said));
            let mistakes = distance(&is, &should);
            wrong += mistakes;
            words += should.len();
            sure.push(heard.words.iter().map(|word| word.sure).sum::<f32>() / heard.words.len().max(1) as f32);
            examples.push((mistakes, format!("  said:  {said}\n  heard: {}", text.join(" "))));
        }
        sure.sort_by(f32::total_cmp);
        let at = |share: f32| sure.get((sure.len() as f32 * share) as usize).copied().unwrap_or_default();
        println!(
            "{name}: {:.1}% of {words} words are wrong. {:.1} s for a minute. Sure: {:.2} at 5%, {:.2} at 25%, {:.2} in the middle",
            100. * wrong as f32 / words.max(1) as f32,
            60. * start.elapsed().as_secs_f32() / seconds.max(1.),
            at(0.05),
            at(0.25),
            at(0.5),
        );
        examples.sort_by_key(|(mistakes, _)| std::cmp::Reverse(*mistakes));
        examples.iter().take(4).for_each(|(_, example)| println!("{example}"));
        hearing.release(std::time::Duration::ZERO);
    }
    Ok(())
}

/// Only the words, without how they are written.
fn plain(text: &str) -> Vec<String> {
    let text = text.to_lowercase().replace('-', " ");
    let words = text.split_whitespace().map(|word| word.chars().filter(|one| one.is_alphanumeric()).collect());
    words.filter(|word: &String| !word.is_empty()).collect()
}

/// How many words have to be changed, added or left out.
fn distance(is: &[String], should: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=should.len()).collect();
    for (at, word) in is.iter().enumerate() {
        let mut before = std::mem::replace(&mut row[0], at + 1);
        for (other, wanted) in should.iter().enumerate() {
            let changed = before + usize::from(word != wanted);
            before = row[other + 1];
            row[other + 1] = changed.min(before + 1).min(row[other] + 1);
        }
    }
    row[should.len()]
}
