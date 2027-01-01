//! How much space the history takes, and how long a graph does.
//!
//!     cargo run --release -p hub-history --example measure

use std::time::Instant;

use hub_history::{History, Kind, Reading, Series};
use jiff::Timestamp;

const DAY: i64 = 86_400_000;
const DAYS: i64 = 60;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::temp_dir().join("history-measure");
    let _ = std::fs::remove_file(&path);
    let begin = Timestamp::now().as_millisecond() - DAYS * DAY;
    let mut state = 7_u64;
    let mut below = |most: u64| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) % most) as i64
    };
    let kinds: [(&str, i64); 4] =
        [("Voltage every second", 1000), ("Power every 10 s", 10_000), ("Temperature", 240_000), ("Motion", 900_000)];
    println!("{:22} {:>9} {:>7}  {:>9} {:>9} {:>9}", "", "values", "bytes", "all days", "one day", "at a time");
    for (name, every) in kinds {
        let history = History::open(&path)?;
        let before = history.size()?;
        let series = Series { device: "device".into(), name: name.into(), unit: None, kind: Kind::Holds };
        let (mut at, mut count, mut degrees) = (begin, 0, 2100);
        while at < begin + DAYS * DAY {
            at += if every < 60_000 { every - 5 + below(10) } else { below(every as u64 * 2) };
            degrees += below(41) - 20;
            let reading = match name {
                "Motion" => Reading::YesOrNo(count % 2 == 0),
                "Temperature" => Reading::Number(degrees as f64 / 100.0),
                "Power every 10 s" => {
                    Reading::Number(below(9000) as f64 / 1000.0 + if at / DAY % 2 == 0 { 1000.0 } else { 0.4 })
                }
                _ => Reading::Number((230_000 + below(1800)) as f64 / 1000.0),
            };
            history.record(&series, Timestamp::from_millisecond(at)?, reading);
            count += 1;
        }
        drop(history);
        let history = History::open(&path)?;
        let bytes = (history.size()? - before) as f64 / f64::from(count);
        let time = |days: i64| -> Result<f64, Box<dyn std::error::Error>> {
            let (from, to) = (Timestamp::from_millisecond(begin)?, Timestamp::from_millisecond(begin + days * DAY)?);
            let start = Instant::now();
            history.graph(&series, from, to, 1000)?;
            Ok(start.elapsed().as_secs_f64() * 1000.0)
        };
        let (all, day) = (time(DAYS)?, time(1)?);
        let start = Instant::now();
        history.at(&series, Timestamp::from_millisecond(begin + DAYS * DAY / 2)?)?;
        let once = start.elapsed().as_secs_f64() * 1000.0;
        println!("{name:22} {count:>9} {bytes:>7.2}  {all:>6.2} ms {day:>6.2} ms {once:>6.2} ms");
    }
    println!("The file has {} KiB", std::fs::metadata(&path)?.len() / 1024);
    Ok(())
}
