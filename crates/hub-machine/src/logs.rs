//! What the programs of the hub have written down, for whoever wants to know why something didn't work. Each has a file for
//! every day.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use hub_protocol::machine::{LogLevel, LogLine, LogPage, LogPart, LogQuery};
use jiff::Timestamp;

/// So many lines at once.
const PAGE: usize = 1000;
/// Nobody reads more of one day than its end, and a program that says the same over and over must not fill the memory.
const LONGEST: u64 = 16 << 20;

/// Where the programs write.
#[derive(Debug, Clone, Default)]
pub struct Logs {
    /// The hub and the smart home.
    data: PathBuf,
    /// The keeper, if there is one.
    keeper: Option<PathBuf>,
}

impl Logs {
    pub fn new(data: &Path, keeper: Option<PathBuf>) -> Self {
        Self { data: data.join("logs"), keeper }
    }

    /// The parts that have written something.
    pub fn parts(&self) -> Vec<LogPart> {
        LogPart::ALL.into_iter().filter(|part| !self.files(*part).is_empty()).collect()
    }

    /// The files of a program, the newest one first.
    fn files(&self, part: LogPart) -> Vec<PathBuf> {
        let (folder, name) = match part {
            LogPart::Hub => (Some(&self.data), "hub"),
            LogPart::SmartHome => (Some(&self.data), "smart-home"),
            LogPart::Keeper => (self.keeper.as_ref(), "keeper"),
            LogPart::Other => (None, ""),
        };
        let all = folder.and_then(|folder| fs::read_dir(folder).ok()).into_iter().flatten().flatten();
        let files = all.filter_map(|file| {
            let (path, full) = (file.path(), file.file_name());
            // Such as `hub.2027-01-01.log`, so the newest one comes last in the alphabet.
            let day = full.to_str()?.strip_prefix(name)?.strip_prefix('.')?.strip_suffix(".log")?.to_owned();
            Some((day, path))
        });
        let mut files: Vec<_> = files.collect();
        files.sort_unstable_by(|one, other| other.0.cmp(&one.0));
        files.into_iter().map(|(_, path)| path).collect()
    }

    /// Reads from the disk, so it must not hold up anything else.
    pub fn read(&self, query: &LogQuery) -> LogPage {
        let wanted = query.with.trim().to_lowercase();
        let most = query.most.unwrap_or(PAGE).clamp(1, PAGE);
        let fits = |line: &LogLine| {
            query.before.is_none_or(|before| line.at < before)
                && (!query.problems || line.level.is_problem())
                && (wanted.is_empty() || line.words.to_lowercase().contains(&wanted))
        };
        let mut lines: Vec<LogLine> = Vec::new();
        for file in self.files(query.part) {
            // One that is gone was too old just now.
            let Ok(text) = end_of(&file) else { continue };
            let mut day: Vec<_> = lines_of(&text).filter(&fits).collect();
            day.append(&mut lines);
            lines = day;
            if lines.len() > most {
                break;
            }
        }
        let has_earlier = lines.len() > most;
        if has_earlier {
            // Whoever asks for what is before these would otherwise miss those of the same moment.
            let mut first = lines.len() - most;
            while first > 0 && lines[first - 1].at == lines[first].at {
                first -= 1;
            }
            lines.drain(..first);
        }
        LogPage { lines, has_earlier }
    }
}

fn end_of(file: &Path) -> io::Result<String> {
    use io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(file)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(LONGEST)))?;
    let mut text = Vec::new();
    file.take(LONGEST).read_to_end(&mut text)?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// Each begins with its time and its level. What doesn't belongs to the one before, such as where a program crashed.
fn lines_of(text: &str) -> impl Iterator<Item = LogLine> {
    let mut rows = text.lines().peekable();
    std::iter::from_fn(move || {
        let mut line = loop {
            if let Some(line) = line_of(rows.next()?) {
                break line;
            }
        };
        while let Some(more) = rows.next_if(|row| line_of(row).is_none()) {
            line.words.push('\n');
            line.words.push_str(more);
        }
        line.words.truncate(line.words.trim_end().len());
        Some(line)
    })
}

/// Such as `2027-01-01T12:36:15.854495Z  INFO Version 0.5.0`.
fn line_of(row: &str) -> Option<LogLine> {
    let (at, rest) = row.split_once(' ')?;
    let at: Timestamp = at.ends_with('Z').then(|| at.parse().ok()).flatten()?;
    let (level, words) = rest.trim_start().split_once(' ').unwrap_or((rest.trim(), ""));
    let level = match level {
        "TRACE" | "DEBUG" => LogLevel::Detail,
        "INFO" => LogLevel::Info,
        "WARN" => LogLevel::Warning,
        "ERROR" => LogLevel::Error,
        _ => return None,
    };
    Some(LogLine { at, level, words: words.to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(page: &LogPage) -> Vec<&str> {
        page.lines.iter().map(|line| &*line.words).collect()
    }

    #[test]
    fn the_end_of_a_log_goes_over_several_days() {
        let folder = tempfile::tempdir().unwrap();
        let logs = Logs::new(folder.path(), Some(folder.path().join("update-hub")));
        assert!(logs.parts().is_empty() && logs.read(&LogQuery::default()).lines.is_empty());

        let write = |name: &str, text: &str| {
            let path = folder.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("logs/hub.2026-12-31.log", "2026-12-31T23:59:59.000001Z  INFO Before midnight\n");
        write(
            "logs/hub.2027-01-01.log",
            "the rest of a line that began earlier\n\
             2027-01-01T08:00:00.5Z  INFO The hub is running on 0.0.0.0:7443\n\
             2027-01-01T08:00:01.5Z ERROR it crashed\nat a place\n  and another one\n\
             2027-01-01T08:00:02.5Z  WARN Nobody keeps the HUB running any more\n",
        );
        write("logs/smart-home.2027-01-01.log", "2027-01-01T08:00:00Z  INFO The antenna answers\n");
        assert_eq!(logs.parts(), [LogPart::Hub, LogPart::SmartHome]);
        write("update-hub/keeper.2027-01-01.log", "2027-01-01T08:00:00Z  INFO Keeping the hub running\n");
        assert_eq!(logs.parts(), LogPart::ALL);

        let all = logs.read(&LogQuery::default());
        let crashed = "it crashed\nat a place\n  and another one";
        let warned = "Nobody keeps the HUB running any more";
        assert_eq!(words(&all), ["Before midnight", "The hub is running on 0.0.0.0:7443", crashed, warned]);
        assert!(!all.has_earlier);
        let problems = logs.read(&LogQuery { problems: true, ..LogQuery::default() });
        assert_eq!(words(&problems), [crashed, warned]);
        assert_eq!(problems.lines[0].level, LogLevel::Error);
        let about = logs.read(&LogQuery { with: " hub ".into(), ..LogQuery::default() });
        assert_eq!(about.lines.len(), 2);
        let before = logs.read(&LogQuery { before: Some(all.lines[1].at), ..LogQuery::default() });
        assert_eq!(words(&before), ["Before midnight"]);
        let last = logs.read(&LogQuery { most: Some(1), ..LogQuery::default() });
        assert_eq!((words(&last), last.has_earlier), (vec![warned], true));
        let other = logs.read(&LogQuery { part: LogPart::SmartHome, ..LogQuery::default() });
        assert_eq!(words(&other), ["The antenna answers"]);
    }

    #[test]
    fn a_long_log_comes_page_by_page_without_a_gap() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("logs")).unwrap();
        // Two lines for each moment, so a page ends between two that belong together.
        let text: String = (0..1501)
            .flat_map(|turn| [turn; 2])
            .map(|turn| format!("2027-01-01T08:{:02}:{:02}Z  INFO line {turn}\n", turn / 60, turn % 60))
            .collect();
        fs::write(folder.path().join("logs/hub.2027-01-01.log"), format!("2027-01-01T07:00:00Z  INFO first\n{text}"))
            .unwrap();
        let logs = Logs::new(folder.path(), None);
        let (mut before, mut count) = (None, 0);
        loop {
            let page = logs.read(&LogQuery { before, ..LogQuery::default() });
            count += page.lines.len();
            before = page.lines.first().map(|line| line.at);
            if !page.has_earlier {
                assert_eq!(page.lines[0].words, "first");
                break;
            }
        }
        assert_eq!(count, 2 * 1501 + 1);
    }
}
