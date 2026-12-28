//! What a page of the wiki shows from the databases, so that a fact that is kept there does not have to be written twice.
//!
//! In the text of a page, that is a block of code called `live`:
//!
//! ````text
//! ```live
//! select day, done from boiler_services order by day desc
//! ```
//! ````
//!
//! Its rows are a table then. `live list`, `live line`, `live bar` and `live donut` show them in another way. Instead of a
//! query, there can be a program like in an answer of the AI. Between words, code that begins with `=` is a single value:
//! `` `= max(day) from boiler_services` ``. In any other program that reads Markdown, all of this is code and nothing else.
//!
//! Code between words that has more signs around it than it needs is only code, as in ``` ``=SUM(A1:A3)`` ```. That is how
//! a page shows a formula, and how [`only_code`] writes what others have written.

use std::ops::Range;

/// A part of a page that comes from the databases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveBlock<'a> {
    pub shows: Shows,
    /// The query, or the program.
    pub code: &'a str,
}

/// How the rows of a query look.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shows {
    #[default]
    Table,
    List,
    Line,
    Bar,
    Donut,
}

/// How such a block begins behind the signs for code.
pub const LIVE: &str = "live";

impl Shows {
    pub const ALL: [Self; 5] = [Self::Table, Self::List, Self::Line, Self::Bar, Self::Donut];

    /// As it is written behind `live`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::List => "list",
            Self::Line => "line",
            Self::Bar => "bar",
            Self::Donut => "donut",
        }
    }
}

impl<'a> LiveBlock<'a> {
    /// `None` for every other line, and for other code. An unknown word behind `live` is a table, as nothing would be.
    pub fn read(line: &'a str) -> Option<Self> {
        let fence = Fence::read(line)?;
        let mut words = fence.info.split_whitespace();
        let is_live = words.next().is_some_and(|word| word.eq_ignore_ascii_case(LIVE));
        let shows = words.next().and_then(|word| Shows::ALL.into_iter().find(|shows| shows.word() == word));
        is_live.then(|| Self { shows: shows.unwrap_or_default(), code: fence.code.trim() })
    }

    /// Whether it is a query and no program.
    pub fn is_query(&self) -> bool {
        let mut rest = self.code.trim_start();
        while let Some(comment) = rest.strip_prefix("--") {
            rest = comment.split_once('\n').map_or("", |(_, rest)| rest).trim_start();
        }
        let first = rest.split(|letter: char| !letter.is_ascii_alphabetic()).next().unwrap_or_default();
        ["select", "with", "values", "table"].iter().any(|word| first.eq_ignore_ascii_case(word))
    }

    /// As it stands on a page.
    pub fn written(&self) -> String {
        let word = if self.shows == Shows::default() { String::new() } else { format!(" {}", self.shows.word()) };
        let marks = "`".repeat(Fence::marks_around(self.code));
        format!("{marks}{LIVE}{word}\n{}\n{marks}", self.code.trim())
    }
}

/// A block of code between two lines of signs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fence<'a> {
    /// What stands behind the first signs, such as the language.
    pub info: &'a str,
    pub code: &'a str,
}

impl<'a> Fence<'a> {
    pub fn read(text: &'a str) -> Option<Self> {
        let (sign, count) = fence(text)?;
        let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
        let info = first.trim_start()[count..].trim();
        let (code, last) = rest.trim_end().rsplit_once('\n').unwrap_or(("", rest.trim_end()));
        let ends = |line: &str| closes(line, (sign, count));
        // Somebody can have forgotten the end.
        Some(Self { info, code: if ends(last) { code } else { rest.trim_end() } })
    }

    /// How many signs it takes around this code.
    fn marks_around(code: &str) -> usize {
        code.lines().filter_map(fence).map(|(_, count)| count + 1).max().unwrap_or(3)
    }
}

/// The sign and how many of them there are, if a block of code begins with this line.
pub fn fence(line: &str) -> Option<(char, usize)> {
    let line = line.trim_start_matches(' ');
    let sign = line.chars().next().filter(|sign| matches!(sign, '`' | '~'))?;
    let count = line.chars().take_while(|letter| *letter == sign).count();
    let first = line.lines().next().unwrap_or_default();
    // Behind these signs, another one of them would make it code between words.
    (count >= 3 && !(sign == '`' && first[count..].contains('`'))).then_some((sign, count))
}

/// Whether this line ends the block of code that began with these signs.
pub fn closes(line: &str, (sign, count): (char, usize)) -> bool {
    let line = line.trim();
    line.len() >= count && line.chars().all(|letter| letter == sign)
}

/// The values from the databases that stand between the words of a line, with where they are and what they ask for. The
/// place is that of the whole code with its signs.
pub fn live_values(line: &str) -> Vec<(Range<usize>, &str)> {
    let is_value = |(at, count, code)| Some((at, asks(code).filter(|_| count <= signs_around(code))?));
    codes(line).into_iter().filter_map(is_value).collect()
}

/// What this code between words asks the databases for, if it stands between as few signs as it can.
fn asks(code: &str) -> Option<&str> {
    code.trim().strip_prefix('=').map(str::trim).filter(|asks| !asks.is_empty())
}

/// All code between the words of a line: where it is with its signs, how many of them are on each side, and the code.
fn codes(line: &str) -> Vec<(Range<usize>, usize, &str)> {
    let mut found = Vec::new();
    if fence(line).is_some() {
        return found;
    }
    let mut at = 0;
    while let Some(start) = line[at..].find('`').map(|start| at + start) {
        let is_escaped = line[..start].ends_with('\\');
        let count = line[start..].bytes().take_while(|letter| *letter == b'`').count();
        let inside = start + count;
        at = inside;
        if is_escaped {
            continue;
        }
        let Some(end) = end_of_code(line, inside, count) else { continue };
        at = end + count;
        found.push((start..at, count, &line[inside..end]));
    }
    found
}

/// How many signs it takes around this code between words.
fn signs_around(code: &str) -> usize {
    code.split(|letter| letter != '`').map(str::len).max().unwrap_or(0) + 1
}

/// The same line, in which nothing comes from the databases. It looks the same, and shows as code what it would have asked
/// for. For whatever somebody has written who may not ask anything here.
pub fn only_code(line: &str) -> String {
    if LiveBlock::read(line).is_some()
        && let Some((_, count)) = fence(line)
    {
        let signs = line.len() - line.trim_start_matches(' ').len() + count;
        let code = line.split_once('\n').map_or("", |(_, code)| code);
        return format!("{}text\n{code}", &line[..signs]);
    }
    let mut text = String::with_capacity(line.len());
    let mut done = 0;
    for (at, _) in live_values(line) {
        let code = line[at.clone()].trim_matches('`');
        let signs = "`".repeat(signs_around(code) + 1);
        text += &format!("{}{signs}{code}{signs}", &line[done..at.start]);
        done = at.end;
    }
    text + &line[done..]
}

/// The same line for a program that knows of no values, where this code needs no more signs than any other.
pub fn as_plain_code(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut done = 0;
    for (at, count, code) in codes(line) {
        if asks(code).is_some() && count > signs_around(code) {
            let signs = "`".repeat(signs_around(code));
            text += &format!("{}{signs}{code}{signs}", &line[done..at.start]);
            done = at.end;
        }
    }
    text + &line[done..]
}

/// Where the same number of signs stands again.
fn end_of_code(line: &str, from: usize, count: usize) -> Option<usize> {
    let mut at = from;
    loop {
        let start = at + line[at..].find('`')?;
        let there = line[start..].bytes().take_while(|letter| *letter == b'`').count();
        if there == count {
            return Some(start);
        }
        at = start + there;
    }
}

/// The query for a value between words. People leave out the first word.
pub fn query_of_value(asks: &str) -> String {
    let first = asks.split(|letter: char| !letter.is_ascii_alphabetic()).next().unwrap_or_default();
    match ["select", "with"].iter().any(|word| first.eq_ignore_ascii_case(word)) {
        true => asks.to_owned(),
        false => format!("select {asks}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_says_what_it_shows() {
        let block = |line| LiveBlock::read(line).map(|block| (block.shows, block.code, block.is_query()));
        assert_eq!(block("```live\nselect 1\n```"), Some((Shows::Table, "select 1", true)));
        assert_eq!(block("``` Live  bar \n\nwith a as (select 1)\n\nselect * from a\n```  ").unwrap().0, Shows::Bar);
        assert_eq!(
            block("~~~~live list\n-- all\nSELECT '~~~'\n~~~~"),
            Some((Shows::List, "-- all\nSELECT '~~~'", true))
        );
        let program = "const view = () => table(['a'], sql`select a from b`)";
        let written = format!("```live\n{program}\n```");
        assert_eq!(block(&written), Some((Shows::Table, program, false)));
        // Nobody has written its end yet.
        assert_eq!(block("```live\nselect 1"), Some((Shows::Table, "select 1", true)));
        assert_eq!(block("```live"), Some((Shows::Table, "", false)));
        for other in
            ["```sql\nselect 1\n```", "```\nlive\n```", "live", "```lively\n1\n```", "`live` and ```live```", ""]
        {
            assert_eq!(block(other), None, "{other}");
        }
        for code in ["select 1", "text`\n```\n`"] {
            for shows in Shows::ALL {
                let written = LiveBlock { shows, code }.written();
                assert_eq!(LiveBlock::read(&written), Some(LiveBlock { shows, code }), "{written}");
            }
        }
    }

    #[test]
    fn values_stand_between_words() {
        let values = |line| live_values(line).into_iter().map(|(at, asks)| (&line[at], asks)).collect::<Vec<_>>();
        let line = "Last on `= max(day) from boiler_services`, ``= count(*) filter (where note = '`') from a`` times";
        assert_eq!(
            values(line),
            [
                ("`= max(day) from boiler_services`", "max(day) from boiler_services"),
                ("``= count(*) filter (where note = '`') from a``", "count(*) filter (where note = '`') from a"),
            ]
        );
        for other in ["Press `a = b`", "`=`", "a \\`= 1`", "`= 1", "``=SUM(A1)``", "```live\n`= 1`\n```", "", "æ`ø`å"]
        {
            assert_eq!(values(other), [], "{other}");
        }
        assert_eq!(query_of_value("max(day) from a"), "select max(day) from a");
        assert_eq!(query_of_value("With a as (select 1) select * from a"), "With a as (select 1) select * from a");
    }

    #[test]
    fn what_others_wrote_is_only_code() {
        for (line, written) in [
            ("Write `=SUM(A1:A3)`, and `a`", "Write ``=SUM(A1:A3)``, and `a`"),
            ("`= 1` and ``= '`'`` too", "``= 1`` and ```= '`'``` too"),
            ("```live bar\nselect 1\n```", "```text\nselect 1\n```"),
            ("  ~~~~ Live\n~~~\n~~~~", "  ~~~~text\n~~~\n~~~~"),
            ("```live", "```text\n"),
            ("```sql\nselect 1\n```", "```sql\nselect 1\n```"),
            ("Press `a`", "Press `a`"),
        ] {
            assert_eq!(only_code(line), written);
            assert!(live_values(written).is_empty() && LiveBlock::read(written).is_none(), "{written}");
            assert_eq!(only_code(written), written);
        }
        for (line, plain) in [
            ("Write ``=SUM(A1:A3)``, and ``a``", "Write `=SUM(A1:A3)`, and ``a``"),
            ("```= '`'``` too", "``= '`'`` too"),
            ("```text\n``= 1``\n```", "```text\n``= 1``\n```"),
        ] {
            assert_eq!(as_plain_code(line), plain);
            assert_eq!(only_code(plain), line, "and it comes back the same");
        }
    }
}
