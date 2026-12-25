//! Fills a shelf with as many made-up mails as somebody gets in many years, and measures what that costs.
//!
//! `cargo run --release -p hub-search --example many -- 300000`

use std::{
    collections::BTreeMap,
    error::Error,
    fs,
    path::Path,
    time::{Duration, Instant},
};

use hub_search::{Key, Model, Question, Shelf, Thing, search};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

type Result<T, E = Box<dyn Error>> = std::result::Result<T, E>;

/// As many as the hub takes in at once.
const AT_ONCE: usize = 100;
/// How many different words there are, without numbers and names of files.
const WORDS: f64 = 60_000.0;
const MAILBOXES: usize = 3;

/// Numbers that look like chance and are the same every time.
struct Dice(u64);

impl Dice {
    fn throw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn part(&mut self) -> f64 {
        self.throw() as f64 / u64::MAX as f64
    }

    /// A few words are everywhere, and most are rare, as in every language.
    fn word(&mut self) -> String {
        word((WORDS.powf(self.part())) as u64)
    }

    fn text(&mut self, words: usize) -> String {
        let mut text = String::new();
        for n in 0..words {
            if n > 0 {
                text += if n % 11 == 0 { ".\n" } else { " " };
            }
            match self.throw() % 60 {
                0 => text += &format!("{}", self.throw() % 10_000_000),
                1 => text += &format!("{:x}", self.throw() >> 24),
                _ => text += &self.word(),
            }
        }
        text
    }
}

fn word(rank: u64) -> String {
    let mut dice = Dice(rank);
    let mut word = String::new();
    // Words that are used a lot are short.
    for _ in 0..1 + rank.max(1).ilog(12).min(4) {
        let pick = |from: &str, by: u64| from.chars().nth((by % from.len() as u64) as usize).unwrap_or('e');
        word.push(pick("bdfghjklmnprstv", dice.throw()));
        word.push(pick("aeiouy", dice.throw()));
        if dice.throw().is_multiple_of(3) {
            word.push(pick("klmnrst", dice.throw()));
        }
    }
    word
}

fn mail(n: usize, count: usize) -> Thing {
    let mut dice = Dice(n as u64 ^ 0x5eed);
    let subject = 3 + dice.throw() as usize % 5;
    // Most are short, and some newsletters are long.
    let length = 30 + (800.0 * dice.part().powi(3)) as usize;
    let years = 10.0 * (count - n) as f64 / count as f64;
    Thing {
        key: Key::new("mail", id(n)),
        version: 1,
        kind: "mail".into(),
        title: dice.text(subject),
        within: format!("From {} {} to Emil", word(dice.throw() % 3000), word(dice.throw() % 3000)),
        parts: vec![dice.text(length).into()],
        at: Some(Timestamp::now() - SignedDuration::from_secs_f64(years * 31_557_600.0)),
        labels: Vec::new(),
        with: vec![Uuid::from_u128((n % MAILBOXES) as u128 + 1)],
    }
}

fn id(n: usize) -> Uuid {
    Uuid::from_u64_pair(7, n as u64 + 100)
}

/// Says something else about every text, as fast as it can.
struct Made;

impl Model for Made {
    fn name(&self) -> &str {
        "made"
    }

    fn read(&self, texts: &[&str], _: bool) -> hub_search::Result<Vec<Vec<f32>>> {
        let read = |text: &&str| {
            let mut dice = Dice(text.bytes().fold(7, |all, byte| all * 31 % 1_000_003 + u64::from(byte)));
            (0..384).map(|_| dice.part() as f32 - 0.5).collect()
        };
        Ok(texts.iter().map(read).collect())
    }

    fn range(&self) -> (f32, f32) {
        (0.1, 0.9)
    }
}

fn main() -> Result<()> {
    let count: usize = std::env::args().nth(1).map_or(Ok(100_000), |count| count.parse())?;
    let folder = tempfile::tempdir()?;
    let shelf = Shelf::open(folder.path())?;

    let begin = Instant::now();
    let mut slowest = Duration::ZERO;
    for from in (0..count).step_by(AT_ONCE) {
        let mails: Vec<Thing> = (from..count.min(from + AT_ONCE)).map(|n| mail(n, count)).collect();
        let one = Instant::now();
        shelf.change(&mails, &[])?;
        slowest = slowest.max(one.elapsed());
    }
    let (_, pieces) = shelf.progress("made")?;
    println!("{count} mails in {pieces} pieces: {:.0?}, at most {slowest:.0?} for {AT_ONCE}", begin.elapsed());
    println!("on the disk: {}", size(folder.path())?);

    let begin = Instant::now();
    while shelf.read_some(&Made)? > 0 {}
    println!("what they mean, without the time that a real model takes: {:.0?}", begin.elapsed());
    println!("on the disk: {}", size(folder.path())?);

    shelf.rest();
    println!("memory at rest: {}", memory()?);
    drop(shelf);
    let begin = Instant::now();
    let shelf = Shelf::open(folder.path())?;
    println!("opens in {:.0?}", begin.elapsed());
    let begin = Instant::now();
    let question = Question { text: "first", most: 8, ..Question::default() };
    search(&[&shelf], &question, &[&Made])?;
    println!("first question: {:.0?}", begin.elapsed());

    ask(&shelf)?;
    println!("memory after them: {}", memory()?);

    let begin = Instant::now();
    shelf.change(&[mail(count / 2, count)], &[])?;
    println!("one mail is different: {:.1?}", begin.elapsed());
    let begin = Instant::now();
    let gone: Vec<Key> = (0..AT_ONCE).map(|n| Key::new("mail", id(n * 7))).collect();
    shelf.change(&[], &gone)?;
    println!("{AT_ONCE} are deleted: {:.1?}", begin.elapsed());
    let begin = Instant::now();
    shelf.tidy()?;
    println!("tidied: {:.1?}", begin.elapsed());
    println!("on the disk: {}", size(folder.path())?);
    println!("memory at the end: {}", memory()?);
    Ok(())
}

/// Asks many questions of each kind, and prints how long the middle one and the slowest took.
fn ask(shelf: &Shelf) -> Result<()> {
    let mailbox = [vec![Uuid::from_u128(2)]];
    let year = Timestamp::now() - SignedDuration::from_hours(365 * 24);
    let mut times: BTreeMap<&str, Vec<Duration>> = BTreeMap::new();
    let mut dice = Dice(99);
    for _ in 0..40 {
        let (rare, common) = (word(5_000 + dice.throw() % 50_000), word(10 + dice.throw() % 100));
        let sentence = format!("{common} {rare} {} {}", dice.word(), dice.word());
        let beginning: String = rare.chars().take(3).collect();
        let usual = Question { most: 8, ..Question::default() };
        let questions = [
            ("typing three letters", Question { text: &beginning, is_typing: true, ..usual }),
            ("typing a word", Question { text: &rare, is_typing: true, ..usual }),
            ("a rare word", Question { text: &rare, ..usual }),
            ("a common word", Question { text: &common, ..usual }),
            ("four words", Question { text: &sentence, ..usual }),
            ("four words, only mail", Question { text: &sentence, kinds: &["mail"], ..usual }),
            ("four words, one mailbox", Question { text: &sentence, with: &mailbox, ..usual }),
            ("four words, one year", Question { text: &sentence, from: Some(year), ..usual }),
            ("a common word, newest first", Question { text: &common, is_newest_first: true, ..usual }),
            ("the newest of a mailbox", Question { text: "", with: &mailbox, ..usual }),
        ];
        for (name, question) in questions {
            let begin = Instant::now();
            search(&[shelf], &question, &[&Made])?;
            times.entry(name).or_default().push(begin.elapsed());
        }
    }
    for (name, mut times) in times {
        times.sort();
        println!("{name:<30} {:>8.1?} {:>8.1?}", times[times.len() / 2], times[times.len() - 1]);
    }
    Ok(())
}

fn size(folder: &Path) -> Result<String> {
    fn of(folder: &Path) -> std::io::Result<u64> {
        let mut all = 0;
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            all += if entry.file_type()?.is_dir() { of(&entry.path())? } else { entry.metadata()?.len() };
        }
        Ok(all)
    }
    let book = fs::metadata(folder.join("book.redb"))?.len();
    let megabytes = |bytes: u64| bytes / 1_000_000;
    Ok(format!("{} MB of words, {} MB of meanings", megabytes(of(folder)? - book), megabytes(book)))
}

/// What the program itself needs. The files of the index are in memory as well, as long as nothing else wants it.
fn memory() -> Result<String> {
    let status = fs::read_to_string("/proc/self/status")?;
    let line = |name: &str| status.lines().find_map(|line| line.strip_prefix(name)).unwrap_or("?").trim().to_owned();
    Ok(format!("{} of its own, {} of files", line("RssAnon:"), line("RssFile:")))
}
