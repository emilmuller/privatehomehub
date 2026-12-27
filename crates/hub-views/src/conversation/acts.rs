//! What a step did on the way to its result, in words: one line while it runs, and what it took afterwards.

use std::sync::Arc;

use hub_protocol::ai::{
    Made,
    record::{Act, Did, Record, WebPage},
};
use hub_words::{listed, many};
use jiff::Timestamp;

use super::{Step, StepKind, StepState, in_the_past};

/// What a step does or did, such as `Searching for “butterfly price”`. Nothing for what only a newer app knows.
pub fn words(act: &Act) -> Option<String> {
    let does = match &act.did {
        Did::Asked { by, .. } => format!("Asking {}", by.name),
        Did::Thought { .. } => return Some(if act.took.is_some() { "Thought process" } else { "Thinking" }.into()),
        Did::Searched { queries, .. } if queries.is_empty() => "Searching the web".into(),
        Did::Searched { queries, .. } => {
            let queries: Vec<String> = queries.iter().map(|query| format!("“{query}”")).collect();
            format!("Searching for {}", listed(&queries))
        }
        Did::Opened { page, .. } if page.title.is_empty() => format!("Opening {}", address(page)),
        Did::Opened { page, .. } => format!("Opening “{}”", page.title),
        Did::LookedFor { text, page } => format!("Looking for “{text}” on {}", page.site()),
        Did::Used { what, .. } => what.clone(),
        Did::Ran { .. } => "Running code".into(),
        Did::Unknown => return None,
    };
    let did = in_the_past(&does).filter(|_| act.took.is_some());
    Some(did.unwrap_or(does))
}

/// What goes on in a step at this moment.
pub fn now(record: &Record) -> Option<String> {
    let act = record.acts.last()?;
    match &act.did {
        Did::Searched { pages, .. } if act.took.is_some() && !pages.is_empty() => Some(found(pages)),
        Did::Searched { with, .. } => Some(format!("{} · {with} web search", words(act)?)),
        // The end of it says what it is about right now.
        Did::Thought { text } if act.took.is_none() => last_line(text).or_else(|| words(act)),
        _ => words(act),
    }
}

/// `Found 9 pages on bugaboo.com, prisjakt.no and 3 other sites`.
fn found(pages: &[WebPage]) -> String {
    const NAMED: usize = 3;
    let mut sites: Vec<String> = Vec::new();
    for page in pages {
        if !sites.iter().any(|site| site == page.site()) {
            sites.push(page.site().to_owned());
        }
    }
    if sites.len() > NAMED + 1 {
        let more = sites.len() - NAMED;
        sites.truncate(NAMED);
        sites.push(format!("{more} other sites"));
    }
    format!("Found {} on {}", many(pages.len(), "page", "pages"), listed(&sites))
}

pub fn last_line(text: &str) -> Option<String> {
    let line = text.lines().rev().map(|line| line.trim().trim_matches(['*', '#']).trim()).find(|line| !line.is_empty());
    line.map(|line| line.to_owned())
}

/// How long some steps took, how many pages they saw, and how many more there are than the one that is named.
pub fn facts(steps: &[&Step]) -> Option<String> {
    let more = steps.len().saturating_sub(1);
    let more = (more > 0).then(|| format!("+ {}", many(more, "more step", "more steps")));
    let mut pages: Vec<String> = steps.iter().flat_map(|step| step.record.pages()).map(|page| page.address).collect();
    pages.sort();
    pages.dedup();
    let pages = (pages.len() > 1).then(|| many(pages.len(), "page", "pages"));
    let took: u64 = steps.iter().filter_map(|step| step.record.milliseconds).sum();
    let took = (took >= 1000).then(|| time(took));
    let all: Vec<String> = [more, pages, took].into_iter().flatten().collect();
    (!all.is_empty()).then(|| all.join(" · "))
}

/// How long something runs already. Nothing in the first moment, because most things are over by then.
pub fn running(since: Option<Timestamp>, at: Timestamp) -> Option<String> {
    let seconds = at.duration_since(since?).as_secs();
    (seconds >= 2).then(|| time(seconds as u64 * 1000))
}

pub fn time(milliseconds: u64) -> String {
    let seconds = milliseconds as f64 / 1000.;
    match () {
        () if milliseconds < 100 => "< 0.1 s".into(),
        // Whole ones while it counts, so that nothing flickers.
        () if milliseconds.is_multiple_of(1000) && seconds < 90. => format!("{seconds:.0} s"),
        () if seconds < 10. => format!("{seconds:.1} s"),
        () if seconds < 90. => format!("{seconds:.0} s"),
        () if seconds < 3600. => format!("{:.0} min {:02.0} s", (seconds / 60.).floor(), (seconds % 60.).floor()),
        () => format!("{:.0} h {:.0} min", (seconds / 3600.).floor(), (seconds % 3600. / 60.).floor()),
    }
}

/// The address the way browsers show it.
pub fn address(page: &WebPage) -> String {
    let rest = page.address.split_once("://").map_or(page.address.as_str(), |(_, rest)| rest);
    rest.trim_start_matches("www.").trim_end_matches('/').to_owned()
}

/// Each time that the step asked a model for something.
pub fn made(record: &Record) -> Vec<Made> {
    let made = record.acts.iter().filter_map(|act| match &act.did {
        Did::Asked { made, .. } => made.clone(),
        _ => None,
    });
    made.collect()
}

/// Whether the hub has hidden a password or a key in it.
pub fn hides(step: &Step) -> bool {
    const HIDDEN: &str = "(hidden)";
    let pages = |page: &WebPage| page.address.contains(HIDDEN) || page.quotes.iter().any(|text| text.contains(HIDDEN));
    let acts = |act: &Act| match &act.did {
        Did::Thought { text } | Did::Used { what: text, .. } | Did::Ran { program: text } => text.contains(HIDDEN),
        Did::Searched { queries, pages: found, .. } => {
            queries.iter().any(|text| text.contains(HIDDEN)) || found.iter().any(pages)
        }
        Did::Opened { page, .. } | Did::LookedFor { page, .. } => pages(page),
        Did::Asked { .. } | Did::Unknown => false,
    };
    step.output.contains(HIDDEN) || step.input.contains(HIDDEN) || step.record.acts.iter().any(acts)
}

/// The line of some steps while they run and afterwards.
#[derive(Debug, Default, PartialEq)]
pub struct Headline {
    pub words: Arc<str>,
    /// Behind the words.
    pub facts: Option<String>,
    /// What goes on at this moment, in a line of its own.
    pub now: Option<String>,
}

impl Headline {
    /// `at` is the time now.
    pub fn of(steps: &[Step], at: Timestamp) -> Self {
        let did: Vec<&Step> = steps.iter().filter(|step| step.kind != StepKind::Thinking).collect();
        let runs = steps.iter().rev().find(|step| step.state == StepState::Running);
        let more = did.len().saturating_sub(1);
        let more = (more > 0).then(|| format!("+ {}", many(more, "more step", "more steps")));
        let joined = |all: [Option<String>; 2]| {
            let all: Vec<String> = all.into_iter().flatten().collect();
            (!all.is_empty()).then(|| all.join(" · "))
        };
        let thought = |step: &Step| last_line(&step.output).filter(|line| **line != *step.title);
        match (runs, did.last()) {
            (Some(step), _) if step.kind != StepKind::Thinking => {
                Self { words: step.words(), facts: joined([more, running(step.began, at)]), now: now(&step.record) }
            }
            // What it did last stays there while it thinks, because words that come and go only disturb.
            (Some(step), Some(last)) => {
                let now = thought(step).unwrap_or_else(|| step.title.to_string());
                let now = [Some(now), running(step.began, at)].into_iter().flatten().collect::<Vec<_>>();
                Self { words: last.words(), facts: facts(&did), now: Some(now.join(" · ")) }
            }
            (Some(step), None) => Self { words: step.words(), facts: running(step.began, at), now: thought(step) },
            (None, Some(last)) => Self { words: last.words(), facts: facts(&did), now: None },
            (None, None) => Self { words: "Thought process".into(), ..Self::default() },
        }
    }
}

#[cfg(test)]
mod tests {

    use serde_json::json;

    use super::*;

    fn page(address: &str) -> WebPage {
        WebPage { address: address.into(), ..WebPage::default() }
    }

    fn act(did: Did, took: Option<u64>) -> Act {
        Act { did, at: 0, took, problem: None }
    }

    fn search(queries: &[&str], sites: &[&str], took: Option<u64>) -> Act {
        let queries = queries.iter().map(|query| (*query).to_owned()).collect();
        let pages = sites.iter().map(|site| page(&format!("https://www.{site}/a"))).collect();
        act(Did::Searched { with: "Anthropic".into(), queries, pages }, took)
    }

    #[test]
    fn it_says_what_goes_on() {
        let says = |act: Act| words(&act).unwrap().to_string();
        assert_eq!(says(search(&[], &[], None)), "Searching the web");
        assert_eq!(says(search(&["a", "b"], &[], None)), "Searching for “a” and “b”");
        assert_eq!(says(search(&["a"], &[], Some(1))), "Searched for “a”");
        let click = |took| act(Did::Used { what: "Clicking “Buy”".into(), page: page(""), picture: None }, took);
        assert_eq!((says(click(None)), says(click(Some(3)))), ("Clicking “Buy”".into(), "Clicked “Buy”".into()));
        let opened = Did::Opened { page: page("https://www.a.example/x/"), picture: None };
        assert_eq!(says(act(opened, Some(1))), "Opened a.example/x");
        assert_eq!(words(&act(Did::Unknown, None)), None);

        let found = |sites: &[&str]| now(&Record { acts: vec![search(&["a"], sites, Some(1))], ..Record::default() });
        assert_eq!(found(&["a.no"]).unwrap(), "Found 1 page on a.no");
        assert_eq!(found(&["a.no", "a.no", "b.no"]).unwrap(), "Found 3 pages on a.no and b.no");
        let many = found(&["a.no", "b.no", "c.no", "d.no", "e.no"]).unwrap();
        assert_eq!(many, "Found 5 pages on a.no, b.no, c.no and 2 other sites");
    }

    #[test]
    fn times_are_as_exact_as_they_are_useful() {
        let all = [20, 400, 6240, 42_300, 75_000, 200_500, 7_500_000].map(time);
        assert_eq!(all, ["< 0.1 s", "0.4 s", "6.2 s", "42 s", "75 s", "3 min 20 s", "2 h 5 min"]);
    }

    #[test]
    fn the_line_says_what_goes_on_and_then_what_was_done() {
        let headline = |steps: &[Step]| Headline::of(steps, Timestamp::UNIX_EPOCH);
        let record = |acts| Arc::new(Record { acts, milliseconds: Some(6200), ..Record::default() });
        let mut step = Step {
            kind: StepKind::Web,
            title: "Searching the web: a".into(),
            state: StepState::Running,
            given: Arc::new(json!({})),
            record: record(vec![search(&["a b"], &[], None)]),
            ..Step::default()
        };
        let runs = headline(&[step.clone()]);
        let now = "Searching for “a b” · Anthropic web search";
        assert_eq!((&*runs.words, runs.now.as_deref()), ("Searching the web: a", Some(now)));

        step.state = StepState::Done;
        step.record = record(vec![search(&["a b"], &["a.no", "b.no"], Some(1))]);
        let thinks = Step {
            kind: StepKind::Thinking,
            title: "Thinking".into(),
            state: StepState::Running,
            output: "**First**\n\nIt costs a lot.\n".into(),
            ..Step::default()
        };
        let line = headline(&[step.clone(), thinks]);
        assert_eq!((&*line.words, line.facts.as_deref()), ("Searched the web: a", Some("2 pages · 6.2 s")));
        assert_eq!(line.now.as_deref(), Some("It costs a lot."));
        let done = headline(&[step.clone(), step]);
        assert_eq!((done.facts.as_deref(), done.now), (Some("+ 1 more step · 2 pages · 12 s"), None));
    }
}
