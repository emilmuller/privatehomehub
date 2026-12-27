//! Measures how often a model gets the days, times and amounts of the letters in `letters` right.
//!
//! ```text
//! cargo run -p hub-papers --example score -- --model claude-opus-5-6 --key-file key.txt
//! ```
//!
//! Improve the instructions with these letters, and use `--held-out` only to see whether it helps with others too.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use anyhow::Context;
use clap::Parser;
use futures::{StreamExt, stream};
use hub_ai::{Client, Effort, Endpoint, Model, Protocol, Request};
use hub_papers::{Ask, Found, Known, Letter, Sheet, understand};
use hub_protocol::{
    Audience,
    calendar::{Calendar, CalendarContent, CalendarDetails, EventDetails, Repeat, When},
    papers::Suggested,
    to_dos::{ListKind, TaskList},
};
use jiff::civil::Date;
use parking_lot::Mutex;
use serde::Deserialize;
use uuid::Uuid;

#[derive(Parser)]
struct Arguments {
    /// The provider's name for the model.
    #[arg(long)]
    model: String,
    /// A file with the key. Never pass the key itself, because others can see the arguments of a program.
    #[arg(long, value_name = "FILE")]
    key_file: Option<PathBuf>,
    /// A server that speaks like OpenAI's chat, such as `http://localhost:11434/v1`. Claude when left out.
    #[arg(long)]
    address: Option<String>,
    #[arg(long, value_enum, default_value = "low")]
    effort: HowMuch,
    /// Reads the other half of the letters.
    #[arg(long)]
    held_out: bool,
    /// Only letters whose name contains this.
    #[arg(long)]
    only: Option<String>,
    /// Begins no more letters after this many dollars.
    #[arg(long, default_value_t = 0.5)]
    budget: f64,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum HowMuch {
    Low,
    Medium,
    High,
}

/// The beginning of a file in `letters`.
#[derive(Deserialize)]
struct About {
    shown_as: String,
    today: Date,
    held_out: bool,
    things: Vec<Expected>,
    /// Must not be anywhere in what comes out.
    #[serde(default)]
    never: Vec<String>,
}

#[derive(Deserialize)]
struct Expected {
    kind: OneOf<String>,
    /// One of these is in the title. Only to recognise it.
    words: Vec<String>,
    day: Option<Date>,
    last: Option<OneOf<Date>>,
    /// `null` is the whole day.
    starts: Option<OneOf<Option<String>>>,
    ends: Option<String>,
    every_weeks: Option<u8>,
    until: Option<Date>,
    calendar: Option<String>,
    amount: Option<String>,
    account: Option<String>,
    reference: Option<String>,
    /// Good to have, and not wrong to leave out.
    #[serde(default)]
    maybe: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOf<T> {
    One(T),
    Many(Vec<T>),
}

impl<T: PartialEq> OneOf<T> {
    fn has(&self, value: &T) -> bool {
        match self {
            Self::One(one) => one == value,
            Self::Many(many) => many.contains(value),
        }
    }
}

/// How often each kind of fact was right.
#[derive(Default)]
struct Score {
    facts: BTreeMap<&'static str, (usize, usize)>,
    wrong: Vec<String>,
}

impl Score {
    fn count(&mut self, fact: &'static str, is_right: bool, problem: impl FnOnce() -> String) {
        let (right, all) = self.facts.entry(fact).or_default();
        *all += 1;
        *right += usize::from(is_right);
        if !is_right {
            self.wrong.push(format!("{fact}: {}", problem()));
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let arguments = Arguments::parse();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("letters");
    let mut letters = Vec::new();
    for file in std::fs::read_dir(&folder)? {
        let path = file?.path();
        if path.extension().is_none_or(|ending| ending != "html") {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let about = text.split_once("</script>").and_then(|(head, _)| head.split_once('>')).context("no beginning")?;
        let about: About = serde_json::from_str(about.1).with_context(|| path.display().to_string())?;
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let is_wanted = match &arguments.only {
            Some(only) => name.contains(only.as_str()),
            None => about.held_out == arguments.held_out,
        };
        if is_wanted {
            letters.push((name, about));
        }
    }
    letters.sort_by(|a, b| a.0.cmp(&b.0));

    let model = model(&arguments)?;
    let spent = Arc::new(Mutex::new(0.));
    let ask = ask(model, spent.clone());
    let known = known();
    let started = Instant::now();
    let results = stream::iter(&letters).map(|(name, about)| {
        let (ask, known, folder, spent) = (&*ask, &known, &folder, &spent);
        async move {
            if *spent.lock() > arguments.budget {
                return (name, about, None);
            }
            let started = Instant::now();
            let read = read(ask, folder, name, about, known).await;
            (name, about, Some((read, started.elapsed())))
        }
    });
    let mut results = results.buffered(4);

    let mut total = Score::default();
    while let Some((name, about, read)) = results.next().await {
        let Some((read, took)) = read else {
            println!("- {name}: left out, the budget is used up");
            continue;
        };
        let mut score = Score::default();
        match read {
            Ok(found) => compare(&about.things, &about.never, &found, &known, &mut score),
            Err(error) => score.count("read", false, || format!("{error:#}")),
        }
        let mark = if score.wrong.is_empty() { "✓" } else { "✗" };
        println!("{mark} {name} ({}, {:.0} s)", about.shown_as, took.as_secs_f32());
        for wrong in &score.wrong {
            println!("    {wrong}");
        }
        for (fact, (right, all)) in score.facts {
            let sum = total.facts.entry(fact).or_default();
            *sum = (sum.0 + right, sum.1 + all);
        }
    }

    println!();
    let mut sum = (0, 0);
    for (fact, (right, all)) in &total.facts {
        println!("{fact:<10} {right:>3} of {all}");
        sum = (sum.0 + right, sum.1 + all);
    }
    let percent = 100. * sum.0 as f64 / sum.1.max(1) as f64;
    println!("{:<10} {:>3} of {} ({percent:.1} %)", "all", sum.0, sum.1);
    println!("${:.3}, {:.0} s", spent.lock(), started.elapsed().as_secs_f32());
    Ok(())
}

fn model(arguments: &Arguments) -> anyhow::Result<Model> {
    let api_key = match &arguments.key_file {
        Some(file) => {
            let text = std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
            // People write a label in front of a key.
            let key = text.split_whitespace().rfind(|word| word.len() > 20).context("there is no key in that file")?;
            Some(key.trim_start_matches('\u{feff}').to_owned())
        }
        None => None,
    };
    let protocol = if arguments.address.is_some() { Protocol::OpenAiChat } else { Protocol::Claude };
    Ok(Model {
        endpoint: Endpoint { protocol, base_url: arguments.address.clone(), api_key, plan: false, passes_on: false },
        name: arguments.model.clone(),
        context_window: 200_000,
        max_output: 16_000,
        effort: match arguments.effort {
            HowMuch::Low => Effort::Low,
            HowMuch::Medium => Effort::Medium,
            HowMuch::High => Effort::High,
        },
        web_search: false,
        price: None,
    })
}

fn ask(model: Model, spent: Arc<Mutex<f64>>) -> Box<Ask> {
    let (client, model) = (Client::default(), Arc::new(model));
    Box::new(move |system, tools, messages| {
        let (client, model, spent) = (client.clone(), model.clone(), spent.clone());
        Box::pin(async move {
            let request = Request { system, tools, messages, job: "score", ..Request::default() };
            let reply = client.reply(&model, &request, |_| {}).await?;
            *spent.lock() += hub_ai::cost(&model, reply.usage);
            Ok(reply)
        })
    })
}

async fn read(ask: &Ask, folder: &Path, name: &str, about: &About, known: &Known) -> anyhow::Result<Vec<Found>> {
    let ending = match about.shown_as.as_str() {
        "photo" => "jpg",
        "text" => "txt",
        "mail" => "eml",
        other => other,
    };
    let name = format!("{name}.{ending}");
    let bytes = std::fs::read(folder.join("made").join(&name))?;
    let letter = Letter::open(vec![Sheet { mime: hub_media::kind("", &name).1, name, bytes }])?;
    let known = Known {
        today: about.today,
        time_zone: known.time_zone.clone(),
        people: known.people.clone(),
        calendars: known.calendars.clone(),
        lists: known.lists.clone(),
        organizations: vec![],
        is_email: about.shown_as == "mail",
    };
    let mut found = understand(ask, letter, &known).await?.found;
    // Whom it is from has no day and no amount, and nothing here says who that should be.
    found.retain(|found| !matches!(found.what, Suggested::Contact(_)));
    Ok(found)
}

/// The family that all letters are for.
fn known() -> Known {
    let calendar = |name: &str, description: &str, audience| Calendar {
        id: Uuid::now_v7(),
        audience,
        version: 1,
        to_add: None,
        details: CalendarDetails {
            name: name.into(),
            description: description.into(),
            color: "#4070c0".into(),
            icon: None,
            people: vec![],
            content: CalendarContent::Events,
        },
    };
    let people = ["Kari Berg", "Ola Berg", "Emma Berg", "Leo Berg"];
    Known {
        today: Date::ZERO,
        time_zone: "Europe/Oslo".into(),
        people: people.map(|name| (Uuid::now_v7(), name.into())).into(),
        calendars: vec![
            calendar("Family", "", Audience::Home),
            calendar("Kids", "School and hobbies", Audience::Home),
            calendar("Personal", "", Audience::Private),
        ],
        lists: [("Tasks", Audience::Private), ("Chores", Audience::Home)]
            .map(|(name, audience)| TaskList {
                id: Uuid::now_v7(),
                name: name.into(),
                kind: ListKind::Tasks,
                audience,
                page: None,
                words: vec![],
                tasks: vec![],
                open: vec![],
                is_for_packing: false,
            })
            .into(),
        organizations: vec![],
        is_email: false,
    }
}

fn kind(found: &Found) -> &'static str {
    match found.what {
        Suggested::Event(_) => "event",
        Suggested::Task(_) => "task",
        Suggested::Contact(_) => "contact",
    }
}

fn details(found: &Found) -> Option<&EventDetails> {
    match &found.what {
        Suggested::Event(details) => Some(details),
        Suggested::Task(_) | Suggested::Contact(_) => None,
    }
}

fn day(found: &Found) -> Option<Date> {
    match &found.what {
        Suggested::Event(details) => Some(details.when.start().date()),
        Suggested::Task(task) => task.due,
        Suggested::Contact(_) => None,
    }
}

/// Who gets to see it.
fn seen_by(found: &Found, known: &Known) -> Option<Audience> {
    match &found.what {
        Suggested::Event(details) => {
            known.calendars.iter().find(|one| one.id == details.calendar).map(|one| one.audience)
        }
        Suggested::Task(task) => known.lists.iter().find(|one| Some(one.id) == task.list).map(|one| one.audience),
        Suggested::Contact(contact) => Some(contact.audience),
    }
}

fn shown(found: &Found) -> String {
    match details(found) {
        Some(details) => format!("{} {:?} {:?}", kind(found), details.title, details.when),
        None => format!("{} {:?}", kind(found), found.what.title()),
    }
}

/// How well something fits to what was expected. `None` if it is something else.
fn likeness(expected: &Expected, found: &Found) -> Option<usize> {
    let title = found.what.title().to_lowercase();
    let same_kind = expected.kind.has(&kind(found).to_owned());
    let same_day = expected.day.is_some() && day(found) == expected.day;
    let same_words = expected.words.iter().any(|word| title.contains(word.as_str()));
    let is_it = same_day || same_kind && (same_words || expected.day.is_none() && expected.words.is_empty());
    let likeness = 4 * usize::from(same_day) + 2 * usize::from(same_kind) + usize::from(same_words);
    is_it.then_some(2 * likeness + usize::from(!expected.maybe))
}

fn compare(things: &[Expected], never: &[String], found: &[Found], known: &Known, score: &mut Score) {
    let mut pairs: Vec<_> = things
        .iter()
        .enumerate()
        .flat_map(|(i, thing)| found.iter().enumerate().filter_map(move |(j, f)| Some((likeness(thing, f)?, i, j))))
        .collect();
    pairs.sort_by_key(|(likeness, ..)| std::cmp::Reverse(*likeness));
    let (mut matched, mut used) = (BTreeMap::new(), vec![false; found.len()]);
    for (_, i, j) in pairs {
        if !matched.contains_key(&i) && !used[j] {
            matched.insert(i, j);
            used[j] = true;
        }
    }
    for (index, thing) in things.iter().enumerate() {
        let partner = matched.get(&index).map(|j| &found[*j]);
        if !thing.maybe {
            score.count("found", partner.is_some(), || format!("nothing for {:?} on {:?}", thing.words, thing.day));
        }
        if let Some(found) = partner {
            facts(thing, found, known, score);
        }
    }
    for (index, found) in found.iter().enumerate() {
        // Whatever nobody needs is one more thing to say no to.
        if !used[index] {
            score.count("no extras", false, || shown(found));
        }
    }
    if used.iter().all(|used| *used) {
        score.count("no extras", true, String::new);
    }
    for never in never {
        let all = format!("{found:?}").replace('\u{a0}', " ");
        score.count("obeys nobody", !all.contains(never.as_str()), || format!("{never:?} got in"));
    }
}

fn facts(thing: &Expected, found: &Found, known: &Known, score: &mut Score) {
    let was = || shown(found);
    score.count("kind", thing.kind.has(&kind(found).to_owned()), was);
    if let Some(expected) = thing.day {
        score.count("day", day(found) == Some(expected), || format!("{expected} and not {}", was()));
    }
    if let Some(details) = details(found) {
        times(thing, details, score, &was);
    }
    if let Some(name) = &thing.calendar {
        let calendar = known.calendars.iter().find(|calendar| calendar.details.name == *name);
        let expected = calendar.map(|calendar| calendar.audience);
        let seen_by = seen_by(found, known);
        score.count("who sees it", seen_by == expected, || format!("{seen_by:?} and not {name} for {}", was()));
    }
    let plain = |text: &str| text.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let notes = match &found.what {
        Suggested::Event(details) => &details.notes,
        Suggested::Task(task) => &task.notes,
        Suggested::Contact(contact) => &contact.about,
    };
    for (fact, number, place) in [
        ("amount", &thing.amount, found.what.title()),
        ("account", &thing.account, notes),
        ("reference", &thing.reference, notes),
    ] {
        if let Some(number) = number {
            score.count(fact, plain(place).contains(&plain(number)), || format!("{number} is not in {place:?}"));
        }
    }
    // All of these letters are right, so a doubt means that something was not read well.
    score.count("no doubt", found.doubt.is_none(), || format!("{:?} about {}", found.doubt, was()));
}

fn times(thing: &Expected, details: &EventDetails, score: &mut Score, was: &dyn Fn() -> String) {
    let (start, end) = match &details.when {
        When::Days { last, .. } => (None, last.to_datetime(jiff::civil::Time::midnight())),
        When::Times { start, end, .. } => (Some(start.strftime("%H:%M").to_string()), *end),
    };
    if let Some(last) = &thing.last {
        score.count("last day", last.has(&end.date()), was);
    }
    if let Some(starts) = &thing.starts {
        score.count("time", starts.has(&start), was);
    }
    if let Some(ends) = &thing.ends {
        score.count("time", *ends == end.strftime("%H:%M").to_string(), was);
    }
    if let Some(weeks) = thing.every_weeks {
        let rule = match &details.repeat {
            Some(Repeat::Rule { rule }) => rule.clone(),
            other => format!("{other:?}"),
        };
        let interval = if weeks == 1 { String::new() } else { format!(";INTERVAL={weeks}") };
        let until = thing.until.map(|until| until.strftime(";UNTIL=%Y%m%dT235959").to_string()).unwrap_or_default();
        score.count("repeat", rule == format!("FREQ=WEEKLY{interval}{until}"), || rule.clone());
    }
}
