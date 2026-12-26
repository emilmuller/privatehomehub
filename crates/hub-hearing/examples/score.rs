//! Measures how well the models write down what is said, with sets such as FLEURS by Google (CC BY 4.0):
//! `score <folder for the models> <country> <how many> <set>...`
//!
//! A set is a folder with `test.tsv`, which has the name of a recording in the second column and what is said in the third,
//! and the recordings in `audio/test`. The score is the share of words that are wrong, missing or too many. Every line that
//! a model wrote comes with how sure it was, to find out when to trust it.

use std::{collections::HashSet, fs::File, io::BufReader, path::Path, time::Instant};

use hub_hearing::{EUROPEAN, Hearing, Kind, Sound, Whole};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, country, count, sets @ ..] = &args[..] else {
        return Err("score <folder> <country> <how many> <set>...".into());
    };
    let home = Kind::spoken_in(Some(country));
    let mut ways = vec![(EUROPEAN.name, Hearing::only(folder, &EUROPEAN))];
    if home.name != EUROPEAN.name {
        ways.push((home.name, Hearing::only(folder, home)));
        ways.push(("both", Hearing::new(folder, home)));
    }
    for (way, hearing) in ways {
        for set in sets {
            let table = std::fs::read_to_string(Path::new(set).join("test.tsv"))?;
            // Several people read the same sentence.
            let mut seen = HashSet::new();
            let lines = table.lines().filter_map(|line| {
                let mut columns = line.split('\t');
                Some((columns.next()?, columns.next()?, columns.next()?))
            });
            let sounds = Path::new(set).join("audio/test");
            let is_new = |(sentence, file, _): &(&str, &str, &str)| {
                // Of a large set, only a part may be here.
                sounds.join(file).exists() && seen.insert(sentence.to_string())
            };
            let some = lines.filter(is_new).take(count.parse()?);
            let (mut wrong, mut words, mut seconds, start) = (0, 0, 0., Instant::now());
            for (_, file, said) in some {
                let whole = File::open(sounds.join(file))?;
                let len = whole.metadata()?.len();
                let sound = Sound::open(Whole(BufReader::new(whole), len), file).ok_or("no sound")?;
                seconds += sound.seconds().unwrap_or(0.);
                let heard = hearing.listen(sound, f32::MAX).await?.words;
                let text = heard.iter().map(|word| word.text.as_str()).collect::<Vec<_>>().join(" ");
                let (is, should) = (plain(&text), plain(said));
                let mistakes = distance(&is, &should);
                let sure = heard.iter().map(|word| word.sure).sum::<f32>() / heard.len().max(1) as f32;
                println!("{mistakes}/{}\t{sure:.2}\t{text}", should.len());
                wrong += mistakes;
                words += should.len();
            }
            let share = 100. * wrong as f32 / words.max(1) as f32;
            let speed = 60. * start.elapsed().as_secs_f32() / seconds.max(1.);
            println!("== {way}, {set}: {share:.1}% of {words} words are wrong, {speed:.1} s for a minute\n");
        }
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
