//! The history against a simple list of everything that was said.

use hub_history::{Column, History, Kind, Moment, Numbers, Reading, Series};
use jiff::{SignedDuration, Timestamp};

const BEGIN: i64 = 1_780_000_000_000;

fn at(later: i64) -> Timestamp {
    Timestamp::from_millisecond(BEGIN + later).unwrap()
}

fn series(name: &str, kind: Kind) -> Series {
    Series { device: "device".into(), name: name.into(), unit: None, kind }
}

/// The same numbers each time, that look like chance.
struct Chance(u64);

impl Chance {
    fn below(&mut self, most: u64) -> i64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % most) as i64
    }
}

/// Temperatures at odd times, with gaps, and with words where they don't belong.
fn odd(count: usize) -> Vec<Moment> {
    let (mut chance, mut time, mut degrees) = (Chance(1), 0, 2100);
    let one = |_| {
        time += 1 + chance.below(60_000);
        degrees += chance.below(41) - 20;
        let reading = match chance.below(50) {
            0 => Reading::Silence,
            1 => Reading::Nothing,
            2 => Reading::Whole(chance.below(9)),
            3 => Reading::Text(format!("text {}", chance.below(3)).into()),
            4 => Reading::Parts("[1,2]".into()),
            5 => Reading::YesOrNo(chance.below(2) == 1),
            _ => Reading::Number(degrees as f64 / 100.0),
        };
        Moment { at: at(time), reading }
    };
    (0..count).map(one).collect()
}

/// What a graph should be, by looking at every value for every column.
fn slowly(all: &[Moment], from: i64, to: i64, columns: i64) -> Vec<Column> {
    let begin = |column: i64| (column * (to - from) + columns - 1) / columns + from;
    let time = |moment: &Moment| moment.at.as_millisecond() - BEGIN;
    let column = |column: i64| {
        let (from, to) = (begin(column), begin(column + 1));
        let (mut lowest, mut highest, mut area, mut known) = (f64::INFINITY, f64::NEG_INFINITY, 0.0, 0);
        for (which, moment) in all.iter().enumerate() {
            let until = all.get(which + 1).map_or(i64::MAX, time).min(to);
            let held = until - time(moment).max(from);
            if let Some(number) = moment.reading.as_number().filter(|_| held > 0) {
                (lowest, highest) = (lowest.min(number), highest.max(number));
                area += number * held as f64;
                known += held;
            }
        }
        Column {
            numbers: (known > 0).then(|| Numbers { lowest, highest, average: area / known as f64 }),
            known: known as f64 / (to - from) as f64,
            count: all.iter().filter(|moment| (from..to).contains(&time(moment))).count() as u32,
        }
    };
    (0..columns).map(column).collect()
}

fn same(graph: &[Column], expected: &[Column]) {
    assert_eq!(graph.len(), expected.len());
    for (which, (one, other)) in graph.iter().zip(expected).enumerate() {
        assert_eq!(one.count, other.count, "column {which}");
        assert!((one.known - other.known).abs() < 1e-9, "column {which}: {one:?} and {other:?}");
        match (one.numbers, other.numbers) {
            (None, None) => {}
            (Some(one), Some(other)) => {
                assert_eq!((one.lowest, one.highest), (other.lowest, other.highest), "column {which}");
                assert!((one.average - other.average).abs() < 1e-6, "column {which}");
            }
            _ => panic!("column {which}: {one:?} and {other:?}"),
        }
    }
}

fn check(history: &History, series: &Series, all: &[Moment]) {
    let last = all.last().unwrap().at.as_millisecond() - BEGIN;
    for (from, to, columns) in [(0, last + 5_000_000, 7), (last / 3, last / 2, 100), (last - 100_000, last, 10)] {
        same(&history.graph(series, at(from), at(to), columns).unwrap(), &slowly(all, from, to, columns as i64));
    }
    assert_eq!(history.moments(series, at(0), at(last + 1), usize::MAX).unwrap(), all);
    for later in [0, last / 7, last / 2, last + 9] {
        let expected = all.iter().rfind(|moment| moment.at <= at(later)).cloned();
        assert_eq!(history.at(series, at(later)).unwrap(), expected);
    }
}

#[test]
fn says_exactly_what_was_said() {
    let folder = tempfile::tempdir().unwrap();
    let (path, series, all) = (folder.path().join("history"), series("odd", Kind::Holds), odd(5000));
    let history = History::open(&path).unwrap();
    // Some of it comes late, which must not change anything.
    let (late, on_time): (Vec<_>, Vec<_>) = all.iter().enumerate().partition(|(which, _)| which % 7 == 3);
    for (_, moment) in on_time {
        history.record(&series, moment.at, moment.reading.clone());
    }
    for (_, moment) in &late[100..] {
        history.record(&series, moment.at, moment.reading.clone());
    }
    history.flush();
    drop(history);

    // Closing has packed it. The rest is new, and belongs in between.
    let history = History::open(&path).unwrap();
    assert!(history.size().unwrap() < 5000 * 8);
    for (_, moment) in &late[..100] {
        history.record(&series, moment.at, moment.reading.clone());
    }
    let is_there = |all: &mut Vec<Moment>, history: &History| {
        // The hub was off, so nobody knows. Everything else is long over, so this comes at the very end.
        all.retain(|moment| moment.at < at(1 << 40));
        let off = history.latest(&series).unwrap();
        assert_eq!(off.reading, Reading::Silence);
        off.at
    };
    let mut before_off = all.clone();
    let off = is_there(&mut before_off, &history);
    assert!(off.duration_since(Timestamp::now()).abs() < SignedDuration::from_secs(60));
    check(&history, &series, &before_off);
    drop(history);
    check(&History::open(&path).unwrap(), &series, &before_off);
}

#[test]
fn nobody_knows_what_was_while_it_was_gone() {
    let history = History::in_memory().unwrap();
    let (state, press) = (series("state", Kind::Holds), series("press", Kind::Happens));
    for time in 0..10 {
        history.record(&state, at(time * 1000), Reading::YesOrNo(true));
        history.record(&press, at(time * 1000), Reading::Whole(1));
    }
    let count = |series| history.moments(series, at(0), at(100_000), usize::MAX).unwrap().len();
    assert_eq!((count(&state), count(&press)), (10, 10));

    // It is gone for a while, and comes back as it was.
    history.silent("device", at(20_000));
    history.silent("device", at(25_000));
    let last = history.last_known(&state).unwrap().unwrap();
    assert_eq!((last.at, last.reading), (at(9000), Reading::YesOrNo(true)));
    history.record(&state, at(40_000), Reading::YesOrNo(true));
    assert_eq!((count(&state), count(&press)), (12, 10));
    let graph = history.graph(&state, at(0), at(60_000), 3).unwrap();
    let known: Vec<_> = graph.iter().map(|column| column.known).collect();
    assert_eq!(known, [1.0, 0.0, 1.0]);
    assert_eq!(history.graph(&press, at(0), at(60_000), 3).unwrap()[0].count, 10);
}

/// Whoever switches the computer off doesn't ask first.
#[test]
fn survives_a_power_cut() {
    const CUT: &str = "HISTORY_BEFORE_THE_POWER_CUT";
    let (series, all) = (series("odd", Kind::Holds), odd(3000));
    if let Some(path) = std::env::var_os(CUT) {
        let history = History::open(path.as_ref()).unwrap();
        for moment in &all {
            history.record(&series, moment.at, moment.reading.clone());
        }
        history.flush();
        // Nothing is closed.
        std::process::exit(0);
    }
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("history");
    let this = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "survives_a_power_cut"])
        .env(CUT, &path)
        .output()
        .unwrap();
    assert!(this.status.success(), "{this:?}");
    check(&History::open(&path).unwrap(), &series, &all);
}

#[test]
fn forgets_a_device() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("history");
    let history = History::open(&path).unwrap();
    let (gone, stays) = (series("a", Kind::Holds), Series { device: "other".into(), ..series("a", Kind::Holds) });
    for time in 0..3000 {
        history.record(&gone, at(time), Reading::Whole(time));
        history.record(&stays, at(time), Reading::Whole(time));
    }
    drop(history);
    let history = History::open(&path).unwrap();
    history.record(&gone, at(5000), Reading::Whole(1));
    history.forget("device").unwrap();
    assert!(history.series("device").is_empty());
    assert!(history.moments(&gone, at(0), at(9000), usize::MAX).unwrap().is_empty());
    drop(history);
    let history = History::open(&path).unwrap();
    assert!(history.series("device").is_empty());
    assert_eq!(history.moments(&stays, at(0), at(9000), usize::MAX).unwrap().len(), 3000);
}

#[test]
fn needs_little_space() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("history");
    let history = History::open(&path).unwrap();
    let (series, mut chance) = (series("voltage", Kind::Holds), Chance(3));
    let count = 200_000;
    for second in 0..count {
        let volts = 230.0 + chance.below(1800) as f64 / 1000.0;
        history.record(&series, at(second * 1000 + chance.below(10)), Reading::Number(volts));
    }
    drop(history);
    let each = History::open(&path).unwrap().size().unwrap() as f64 / count as f64;
    assert!(each < 2.5, "{each} bytes for each value");
}
