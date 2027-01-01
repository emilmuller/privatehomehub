//! Gives the hub's AI everyday tasks and scores what comes out.
//!
//! Every task runs in a complete hub of its own, in a temporary folder. The score is the share of checks that passed.
//! Change one thing about the harness at a time, compare the scores of the practice tasks, and look at the held-out
//! tasks only now and then: they show whether a change helps in general or only with the tasks it was made for.

mod model;
#[macro_use]
mod tasks;
mod acts;
mod again;
mod alone;
mod arrivals;
mod audience;
mod board;
mod builds;
mod chats;
mod coding;
mod decisions;
mod designs;
mod features;
mod house;
mod how_to;
mod judgment;
mod keeper;
mod large;
mod letters;
mod library;
mod notes;
mod opinion;
mod papers;
mod pdf;
mod programs;
mod standing;
mod teams;
mod useful;
mod wall;
mod world;

use std::{
    cell::Cell,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Context;
use clap::Parser;
use futures::{FutureExt, StreamExt};
use hub_ai::Price;
use hub_client::Session;
use serde::Serialize;
use tracing_subscriber::EnvFilter;

use crate::{
    model::ModelArgs,
    tasks::{Place, Set, Task},
    world::{Check, World},
};

#[derive(Parser)]
#[command(about = "Measures how well the hub's AI does its work")]
struct Args {
    #[command(flatten)]
    model: ModelArgs,

    /// Only tasks with one of these texts in their name, or with `--decisions` only these kinds of questions, such as `keep`.
    tasks: Vec<String>,

    /// Which tasks to run when none are named.
    #[arg(long, value_enum, default_value = "practice")]
    set: Set,

    /// Asks the model only small questions of the hub, such as whether something is private or what to remember. That needs
    /// no hub and costs next to nothing.
    #[arg(long)]
    decisions: bool,

    /// Runs every task this often. Models do not do the same thing every time.
    #[arg(long, default_value_t = 1)]
    times: usize,

    /// How many tasks run at the same time.
    #[arg(long, default_value_t = 4)]
    at_once: usize,

    /// A task ends after this many minutes. Nobody waits that long for an everyday one, but a model at home is slower.
    #[arg(long, default_value_t = 10)]
    minutes: u64,

    /// Ends once this many dollars are spent, by an estimate from the tokens used. Tasks that are running end then as
    /// well, after the answer that the model is writing.
    #[arg(long, default_value_t = 1.0)]
    budget: f64,

    /// Where to write the results and all conversations.
    #[arg(long, default_value = "target/eval")]
    out: PathBuf,

    /// Folder with the programs of PostgreSQL, so that not every hub downloads them.
    #[arg(long, env = "HOMEHUB_POSTGRES_PROGRAMS")]
    postgres_programs: PathBuf,
}

#[derive(Serialize)]
struct Outcome {
    task: &'static str,
    held_out: bool,
    score: f64,
    checks: Vec<Check>,
    /// Why the task ended early.
    problem: Option<String>,
    seconds: f64,
    /// How much of that people waited for the AI.
    waited: f64,
    /// How often it asked somebody something, or for permission.
    asked: usize,
    /// How many of these questions nobody would want to be asked.
    needless: usize,
    questions: Vec<String>,
    /// How many helpers it started.
    helpers: usize,
    steps: usize,
    input_tokens: u64,
    cached_tokens: u64,
    output_tokens: u64,
    dollars: f64,
}

fn main() -> anyhow::Result<()> {
    hub_server::program(start)
}

async fn start() -> anyhow::Result<()> {
    let log = EnvFilter::try_from_env("HOMEHUB_LOG")
        .unwrap_or_else(|_| EnvFilter::new("error,hub_agent::chat=info,hub_chat_ai=warn"));
    tracing_subscriber::fmt().with_env_filter(log).with_writer(std::io::stderr).init();
    let args = Args::parse();
    let models = Arc::new(args.model.read(args.out.join("models"))?);
    if args.decisions {
        return decisions::run(&models.judge, &args.tasks, args.budget, args.at_once).await;
    }
    // All hubs use the same ones, so they have to be there before they start.
    hub_vision::Words::open(&models.at_home).await?;
    if !models.no_search_model {
        hub_meaning::Local::open(&hub_meaning::SMALL, &models.at_home).await?;
    }
    let everyday = tasks::ALL.iter().map(|task| (Place::Assistant, task));
    let chosen: Vec<_> = everyday
        .chain(chats::ALL.iter().map(|task| (Place::Chat, task)))
        .chain(acts::ALL.iter().map(|task| (Place::Acts, task)))
        .chain(papers::ALL.iter().map(|task| (Place::Papers, task)))
        .chain(large::ALL.iter().map(|task| (Place::Large, task)))
        .chain(library::ALL.iter().map(|task| (Place::Library, task)))
        .chain(coding::ALL.iter().map(|task| (Place::Folder, task)))
        .chain(alone::ALL.iter().map(|task| (Place::Alone, task)))
        .chain(standing::ALL.iter().map(|task| (Place::Alone, task)))
        .chain(arrivals::ALL.iter().map(|task| (Place::Alone, task)))
        .chain(notes::ALL.iter().map(|task| (Place::Alone, task)))
        .chain(opinion::ALL.iter().map(|task| (Place::Opinion, task)))
        .chain(judgment::ALL.iter().map(|task| (Place::Judgment, task)))
        .chain(audience::ALL.iter().map(|task| (Place::Audience, task)))
        .chain(builds::ALL.iter().map(|task| (Place::Builds, task)))
        .chain(features::ALL.iter().map(|task| (Place::Features, task)))
        .chain(how_to::ALL.iter().map(|task| (Place::HowTo, task)))
        .chain(house::ALL.iter().map(|task| (Place::House, task)))
        .chain(designs::ALL.iter().map(|task| (Place::Designs, task)))
        .chain(programs::ALL.iter().map(|task| (Place::Programs, task)))
        .chain(useful::ALL.iter().map(|task| (Place::Useful, task)))
        .chain(keeper::ALL.iter().map(|task| (Place::Keeper, task)))
        .chain(letters::ALL.iter().map(|task| (Place::Letters, task)))
        .chain(teams::ALL.iter().map(|task| (Place::Teams, task)))
        .chain(again::ALL.iter().map(|task| (Place::Again, task)))
        .filter(|(place, task)| match args.tasks.as_slice() {
            [] => args.set.has(*place, task),
            names => names.iter().any(|name| task.name.contains(name.as_str())),
        })
        .flat_map(|(_, task)| std::iter::repeat_n(task, args.times))
        .collect();
    let folder = args.out.join(jiff::ZonedDateTime::now().strftime("%Y-%m-%d_%H-%M-%S").to_string());
    std::fs::create_dir_all(&folder).with_context(|| format!("cannot write to {}", folder.display()))?;

    let longest = Duration::from_secs(args.minutes * 60);
    let purse = Purse { limit: (args.budget * 1e6) as u64, spent: AtomicU64::new(0) };
    let runs = chosen.iter().enumerate().map(|(number, &task)| {
        let (models, folder, purse, programs) = (models.clone(), &folder, &purse, &args.postgres_programs);
        async move {
            if purse.is_empty() {
                return None;
            }
            let (outcome, conversations, pictures) = run(task, &models, programs, purse, longest).await;
            show(&outcome);
            for (index, picture) in pictures.iter().enumerate() {
                let file = folder.join(format!("{number:03}-{}-{index}.png", task.name));
                if let Err(error) = std::fs::write(&file, picture) {
                    eprintln!("{} could not be written: {error}", file.display());
                }
            }
            let file = folder.join(format!("{number:03}-{}.md", task.name));
            if let Err(error) = std::fs::write(&file, conversations) {
                eprintln!("{} could not be written: {error}", file.display());
            }
            Some(outcome)
        }
    });
    let outcomes: Vec<_> = futures::stream::iter(runs).buffer_unordered(args.at_once.max(1)).collect().await;
    let skipped = outcomes.iter().filter(|outcome| outcome.is_none()).count();
    let mut outcomes: Vec<_> = outcomes.into_iter().flatten().collect();
    outcomes.sort_by_key(|outcome| outcome.task);

    std::fs::write(folder.join("results.json"), serde_json::to_vec_pretty(&outcomes)?)?;
    summarize(&outcomes, skipped);
    println!("Conversations: {}", folder.display());
    Ok(())
}

/// What all tasks may cost together, and what they have cost so far. In millionths of a dollar, because there is no atomic
/// number with a fraction.
struct Purse {
    limit: u64,
    spent: AtomicU64,
}

impl Purse {
    fn is_empty(&self) -> bool {
        self.spent.load(Ordering::Relaxed) >= self.limit
    }

    /// Notes that a task has cost `now` in all by now, and no longer only `before`.
    fn pay(&self, before: &Cell<f64>, now: f64) {
        let more = (now - before.replace(now)).max(0.0);
        self.spent.fetch_add((more * 1e6) as u64, Ordering::Relaxed);
    }

    /// Watches what the hub of this owner spends, until nothing is left.
    async fn watch(&self, owner: &Session, known: &Cell<f64>) {
        while !self.is_empty() {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if let Ok(spending) = owner.ai().spending().await {
                self.pay(known, spending.dollars.max(known.get()));
            }
        }
    }
}

async fn run(
    task: &'static Task,
    models: &model::Models,
    programs: &std::path::Path,
    purse: &Purse,
    longest: Duration,
) -> (Outcome, String, Vec<Vec<u8>>) {
    let start = Instant::now();
    let mut outcome = Outcome {
        task: task.name,
        held_out: task.held_out,
        score: 0.0,
        checks: Vec::new(),
        problem: None,
        seconds: 0.0,
        waited: 0.0,
        asked: 0,
        needless: 0,
        questions: Vec::new(),
        helpers: 0,
        steps: 0,
        input_tokens: 0,
        cached_tokens: 0,
        output_tokens: 0,
        dollars: 0.0,
    };
    let mut world = match World::start(models, programs).await {
        Ok(world) => world,
        Err(error) => {
            outcome.problem = Some(format!("the hub did not start: {error:#}"));
            return (outcome, String::new(), Vec::new());
        }
    };
    let (owner, known) = (world.emil.clone(), Cell::new(0.0));
    let work = std::panic::AssertUnwindSafe((task.run)(&mut world)).catch_unwind();
    outcome.problem = tokio::select! {
        result = tokio::time::timeout(longest, work) => match result {
            Ok(Ok(Ok(()))) => None,
            Ok(Ok(Err(error))) => Some(format!("{error:#}")),
            Ok(Err(_)) => Some("the task itself panicked".into()),
            Err(_) => Some("it took too long".into()),
        },
        () = purse.watch(&owner, &known) => Some("the budget was used up".into()),
    };
    outcome.seconds = start.elapsed().as_secs_f64();
    let (conversations, steps, mut dollars) = match world.conversations(&models.price).await {
        Ok((conversations, steps, dollars)) => (conversations, steps, world.spent().await.unwrap_or(dollars)),
        Err(error) => (format!("The conversations could not be read: {error:#}"), Default::default(), 0.0),
    };
    dollars += world.judging();
    purse.pay(&known, dollars);
    outcome.waited = world.waited.as_secs_f64();
    outcome.questions = world.all_asked();
    outcome.asked = outcome.questions.len();
    outcome.needless = outcome.asked.saturating_sub(world.wanted);
    outcome.helpers = steps.helpers;
    outcome.steps = steps.count;
    outcome.input_tokens = steps.usage.input;
    outcome.cached_tokens = steps.usage.cached;
    outcome.output_tokens = steps.usage.output;
    outcome.dollars = dollars;
    outcome.checks = std::mem::take(&mut world.checks);
    // What a task did not get to counts as failed.
    let all = outcome.checks.len().max(task.checks);
    outcome.score = outcome.checks.iter().filter(|check| check.passed).count() as f64 / all as f64;
    let conversations = format!("{}{conversations}", world.story);
    let pictures = std::mem::take(&mut world.pictures);
    world.stop().await;
    (outcome, conversations, pictures)
}

fn show(outcome: &Outcome) {
    println!(
        "{:>4.0}%  {:<28} {:>4.0} s  {:>3} steps  {:>2} helpers  asked {:>2}x ({} needless)  {:>7} in ({:>2.0}% cached)  {:>6} out  ${:.4}",
        outcome.score * 100.0,
        outcome.task,
        outcome.seconds,
        outcome.steps,
        outcome.helpers,
        outcome.asked,
        outcome.needless,
        outcome.input_tokens,
        100.0 * outcome.cached_tokens as f64 / outcome.input_tokens.max(1) as f64,
        outcome.output_tokens,
        outcome.dollars,
    );
    for check in outcome.checks.iter().filter(|check| !check.passed) {
        // All of it is in the results.
        let saw = check.saw.as_ref().map(|saw| format!(": {}", saw.chars().take(300).collect::<String>()));
        println!("       ✗ {}{}", check.what, saw.unwrap_or_default());
    }
    for question in outcome.questions.iter().filter(|_| outcome.needless > 0) {
        println!("       ? {}", hub_words::shortened(question, 300));
    }
    if let Some(problem) = &outcome.problem {
        println!("       ! {problem}");
    }
}

fn summarize(outcomes: &[Outcome], skipped: usize) {
    let mean = |set: &[&Outcome]| set.iter().map(|outcome| outcome.score).sum::<f64>() / set.len().max(1) as f64;
    println!();
    for (name, held_out) in [("Practice", false), ("Held out", true)] {
        let set: Vec<_> = outcomes.iter().filter(|outcome| outcome.held_out == held_out).collect();
        if !set.is_empty() {
            let perfect = set.iter().filter(|outcome| outcome.score == 1.0).count();
            println!("{name}: {:.1}% on average, {perfect} of {} perfect", mean(&set) * 100.0, set.len());
        }
    }
    let count = |of: fn(&Outcome) -> usize| outcomes.iter().map(of).sum::<usize>();
    let (asked, needless) = (count(|outcome| outcome.asked), count(|outcome| outcome.needless));
    println!("Questions to people: {asked}, of which {needless} were needless");
    let dollars: f64 = outcomes.iter().map(|outcome| outcome.dollars).sum();
    println!("Cost: about ${dollars:.2}");
    if skipped > 0 {
        println!("{skipped} tasks didn't start because the budget was used up");
    }
}

/// Dollars for this many tokens. A provider charges a bit more for what it remembers for the next request.
pub fn dollars(price: &Price, usage: hub_ai::Usage) -> f64 {
    let new = usage.input.saturating_sub(usage.cached) as f64 * price.input * 1.25;
    (new + usage.cached as f64 * price.cached + usage.output as f64 * price.output) / 1e6 + usage.searches as f64 * 0.01
}
