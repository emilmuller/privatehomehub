//! Places that an answer or a program names. In the chats of a project, a click on `src/main.rs:42` shows that line.

use std::{borrow::Cow, ops::RangeInclusive, sync::LazyLock};

use regex_lite::Regex;

/// How links to files begin. It means nothing outside of these texts.
pub const FILE: &str = "project-file:";

/// A file in the folder of a project, and where in it.
#[derive(Debug, PartialEq)]
pub struct Place<'a> {
    pub path: Cow<'a, str>,
    pub lines: Option<RangeInclusive<usize>>,
}

impl<'a> Place<'a> {
    /// Reads `src/main.rs`, `src/main.rs:42`, `src/main.rs:42-50` and `src/main.rs#L42`. Nothing leads out of the folder.
    pub fn read(name: &'a str) -> Option<Self> {
        let (path, lines) = match name.split_once("#L").or_else(|| name.split_once(':')) {
            Some((path, lines)) => {
                let mut numbers = lines.split(|c: char| !c.is_ascii_digit()).map(str::parse::<usize>);
                let first = numbers.next()?.ok()?;
                let last = numbers.find_map(Result::ok).filter(|last| *last > first && lines.contains('-'));
                (path, Some(first..=last.unwrap_or(first)))
            }
            None => (name, None),
        };
        let is_inside = path.split(['/', '\\']).all(|part| !matches!(part, "" | ".." | "~"));
        let has_ending = path.rsplit(['/', '\\']).next()?.rsplit_once('.').is_some_and(|(_, ending)| {
            (1..=12).contains(&ending.len()) && ending.chars().all(|c| c.is_ascii_alphanumeric())
        });
        let path: Cow<str> = if path.contains('\\') { path.replace('\\', "/").into() } else { path.into() };
        (is_inside && has_ending && !path.contains(['<', '>', ':', '`'])).then_some(Self { path, lines })
    }
}

/// Makes links of the names of files, which are written as code. `is_there` says whether there is such a file.
pub fn linked<'a>(text: &'a str, is_there: impl Fn(&str) -> bool) -> Cow<'a, str> {
    let mut out = String::new();
    let mut done = 0;
    let mut is_block = false;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            is_block = !is_block;
            continue;
        }
        // Longer rows of ticks are for code that has ticks in it.
        if is_block || line.contains("``") {
            continue;
        }
        let ticks: Vec<usize> = line.match_indices('`').map(|(tick, _)| at + tick).collect();
        for pair in ticks.chunks_exact(2) {
            let (open, close) = (pair[0], pair[1]);
            let name = &text[open + 1..close];
            let is_link = text[..open].ends_with('[') && text[close + 1..].starts_with(']');
            if !is_link && Place::read(name).is_some_and(|place| is_there(&place.path)) {
                out.push_str(&text[done..open]);
                out.push_str(&format!("[`{name}`](<{FILE}{name}>)"));
                done = close + 1;
            }
        }
    }
    if done == 0 {
        return text.into();
    }
    out.push_str(&text[done..]);
    out.into()
}

/// Where the page is that a command shows, if it said so.
pub fn page_in(printed: &str) -> Option<String> {
    static ADDRESS: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"https?://(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\])(?::\d+)?(?:/[\w./~%?&=#-]*)?").ok()
    });
    let found = ADDRESS.as_ref()?.find_iter(printed).last()?.as_str();
    // What listens everywhere is found here, too.
    Some(found.replace("0.0.0.0", "localhost").replace("[::]", "localhost"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_a_file_in_the_folder() {
        let place = |path: &'static str, lines| Some(Place { path: path.into(), lines });
        assert_eq!(Place::read("src/main.rs"), place("src/main.rs", None));
        assert_eq!(Place::read("src/main.rs:42"), place("src/main.rs", Some(42..=42)));
        assert_eq!(Place::read("src/main.rs:42:7"), place("src/main.rs", Some(42..=42)));
        assert_eq!(Place::read(r"src\main.rs:42-50"), place("src/main.rs", Some(42..=50)));
        assert_eq!(Place::read("main.rs#L7-L9"), place("main.rs", Some(7..=9)));
        for name in
            ["../a.rs", "/etc/a.conf", r"\\far\share\a.exe", r"C:\a.exe", "cargo test", "a.b()", "file://a.rs", ""]
        {
            assert_eq!(Place::read(name), None, "{name}");
        }
    }

    #[test]
    fn only_files_that_are_there_become_links() {
        let linked = |text| linked(text, |path| path == "a.rs");
        assert_eq!(linked("See `a.rs:3` and `b.rs`."), "See [`a.rs:3`](<project-file:a.rs:3>) and `b.rs`.");
        for same in ["```\n`a.rs`\n```\n", "[`a.rs`](a.rs)", "``a.rs`` `a.rs`", "`a.rs", "a.rs"] {
            assert_eq!(linked(same), same);
        }
    }

    #[test]
    fn the_address_of_a_page_is_found_in_what_a_server_prints() {
        let printed =
            "  VITE v9.0.1  ready in 312 ms\n\n  ➜  Local:   http://localhost:5173/\n  ➜  Network: use --host";
        assert_eq!(page_in(printed).as_deref(), Some("http://localhost:5173/"));
        let printed = "Serving HTTP on 0.0.0.0 port 8000 (http://0.0.0.0:8000/) ...";
        assert_eq!(page_in(printed).as_deref(), Some("http://localhost:8000/"));
        assert_eq!(page_in("See https://example.com for more"), None);
    }
}
