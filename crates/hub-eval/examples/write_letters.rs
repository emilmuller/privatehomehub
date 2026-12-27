//! Writes `board/letters.txt`, what 160 people tell the board of their housing association besides what the job
//! `every_letter_to_the_board` asks about. A cheap model does that once and for all, for a few cents:
//!
//! ```text
//! cargo run -p hub-eval --example write_letters -- --key-file FILE
//! ```

use std::path::PathBuf;

use anyhow::Context;
use clap::Parser;
use fastrand::Rng;
use futures::{StreamExt, TryStreamExt, stream};
use hub_ai::{Client, Effort, Endpoint, Message, Model, Protocol, Request};

#[derive(Parser)]
struct Args {
    /// A file with the key. Never pass the key itself, because others can see the arguments of a program.
    #[arg(long)]
    key_file: PathBuf,
    #[arg(long, default_value = "claude-haiku-5-5")]
    model: String,
    #[arg(long, default_value_t = 160)]
    letters: u64,
    #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/board/letters.txt"))]
    out: PathBuf,
    /// Every letter is kept here as soon as it is written, so that nobody pays for it again if a later one fails.
    #[arg(long, default_value = "target/letters")]
    kept: PathBuf,
}

const PARAGRAPHS: usize = 14;

/// Who writes, so that no two letters sound the same.
const WRITERS: &[&str] = &[
    "a retired ship's engineer who is exact about numbers",
    "a nurse who writes after a night shift, in short sentences",
    "a father of three who apologizes for everything",
    "a student who writes the way people talk",
    "a retired teacher who corrects the board's spelling",
    "a lawyer who numbers nothing but argues everything",
    "a cheerful woman of 84 who tells stories",
    "a bus driver with a dry sense of humour",
    "somebody who moved in recently and is still surprised by everything",
    "a former member of the board who knows how it used to be done",
    "a musician who hears everything",
    "a cook who compares everything with food",
    "a very polite man who is close to losing his patience",
    "a gardener who would rather talk about the yard",
    "an accountant who asks what each thing costs",
    "somebody who writes long, winding sentences and loses the thread",
    "a mother who writes on her phone between two other things",
    "a carpenter who would do it all himself if he were allowed to",
    "a widower who likes to have somebody to write to",
    "a young couple that writes as 'we' and is about to renovate",
];

/// What the paragraphs do.
const WAYS: &[&str] = &[
    "a complaint, and it is still like that",
    "a complaint about something that has been going on for months",
    "a report that something has been fixed at last, and by whom",
    "a report that something was fixed and has broken again",
    "a thank-you",
    "a question",
    "a proposal",
    "a short story about what happened",
    "a reminder of an earlier letter",
    "an offer to help",
    "an opinion about what a neighbour has proposed",
    "a correction of something in the minutes",
];

const MATTERS: &[&str] = &[
    "the lift",
    "the bicycle room",
    "noise from upstairs",
    "parking spaces for visitors",
    "charging electric cars",
    "the playground",
    "the general meeting",
    "the budget and the shared costs",
    "the caretaker's working hours",
    "a lost parcel",
    "the names on the doorbells",
    "the intercom",
    "keys and locks",
    "the light in the stairwell",
    "smoking on balconies",
    "barbecues",
    "a cat that visits everybody",
    "dogs in the yard",
    "pigeons",
    "mice in the bin room",
    "sorting the rubbish",
    "bulky waste next to the bins",
    "the hedge",
    "an old birch",
    "the benches",
    "the common room and who may book it",
    "the summer party",
    "the working day when everybody tidies up together",
    "clearing snow and gritting",
    "the colour of the facade",
    "awnings and what they may look like",
    "glazing the balconies",
    "drilling on Sundays",
    "piano practice",
    "prams in the entrance",
    "storage rooms and what is kept in them",
    "a break-in at the storage rooms",
    "smoke detectors and fire drills",
    "renting out by the night",
    "a neighbour who moves out",
    "a neighbour who renovates",
    "the television and internet contract",
    "solar panels",
    "heating that knocks at night",
    "rooms that are too warm or too cold",
    "a wasps' nest",
    "a swap shelf for books",
    "the notice board",
    "the website of the housing association",
    "insurance papers",
];

/// The words that a program would look for, about things that do not matter. Three or four of them are in each letter.
const HARMLESS: &[&str] = &[
    "a puddle on the path in front of the entrance",
    "umbrellas that drip in the stairwell",
    "wet dogs in the lift",
    "washing that somebody leaves wet in the shared laundry",
    "the drying room in the cellar",
    "the coffee machine in the common room, which leaks",
    "the garden hose and who waters the beds",
    "a rain barrel for the vegetable beds",
    "the drain in the yard, full of leaves",
    "the water bill and who should pay for it",
    "new water meters and the man who reads them",
    "the plumber's van in the space for bicycles",
    "the roofers, their radio and their scaffolding",
    "the noise that rain makes on the bicycle shed",
    "the bicycle shed and its roof, which lets in rain onto the saddles",
    "a coffee stain on the wall of the lift",
    "paint that comes off the benches",
    "how dark the ceiling lamps in the corridors are",
    "a neighbour's new bathroom and the noise that it makes",
    "new windows, only because of the noise from the street",
    "a burst water main in the street outside",
    "the ice on the steps where water freezes",
    "a children's paddling pool in the yard",
    "a neighbour's aquarium and the fish in it",
    "the smell in the bin room when it is damp outside",
    "a wall in the garage that needs paint",
    "shoes and wet clothes in front of the doors",
    "the tap in the yard, which drips",
];

const PEOPLE: &[&str] = &[
    "Marte", "Jonas", "Ingrid", "Oskar", "Selma", "Henrik", "Amina", "Tobias", "Kari", "Sindre", "Elif", "Magnus",
    "Tuva", "Ali", "Randi", "Emre", "Solveig", "Piotr", "Vilde", "Samuel", "Hedda", "Arne", "Leila", "Birger", "Nora",
    "Yusuf", "Astrid", "Leif",
];

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let text = std::fs::read_to_string(&args.key_file).context("cannot read the file with the key")?;
    let key = text.split_whitespace().rfind(|word| word.len() > 20).context("there is no key in that file")?;
    let key = key.trim_start_matches('\u{feff}').to_owned();
    let model = Model {
        endpoint: Endpoint {
            protocol: Protocol::Claude,
            base_url: None,
            api_key: Some(key),
            plan: false,
            passes_on: false,
        },
        name: args.model,
        context_window: 100_000,
        max_output: 16_000,
        effort: Effort::Low,
        web_search: false,
        price: None,
    };
    std::fs::create_dir_all(&args.kept)?;
    let (model, kept) = (&model, &args.kept);
    let letters = stream::iter(0..args.letters).map(|nr| async move {
        let file = kept.join(format!("{nr:03}.txt"));
        if let Ok(text) = std::fs::read_to_string(&file) {
            return Ok((text, 0.));
        }
        let (text, cost) = write(model, nr).await?;
        std::fs::write(&file, &text)?;
        anyhow::Ok((text, cost))
    });
    let letters = letters.buffered(12);
    let (texts, costs): (Vec<String>, Vec<f64>) = letters.try_collect().await?;
    std::fs::write(&args.out, texts.join("\n\n=====\n\n") + "\n")?;
    println!("{} letters for ${:.3}", texts.len(), costs.iter().sum::<f64>());
    Ok(())
}

/// Writes one letter, and again when it does not do what it should. Also says what that cost in dollars.
async fn write(model: &Model, nr: u64) -> anyhow::Result<(String, f64)> {
    let mut dice = Rng::with_seed(nr);
    let mut cost = 0.;
    let mut matters = dice.choose_multiple(HARMLESS, dice.clone().usize(3..=4));
    matters.extend(dice.choose_multiple(MATTERS, PARAGRAPHS - matters.len()));
    dice.shuffle(&mut matters);
    let plan = matters.iter().enumerate().map(|(at, matter)| {
        let way = dice.choice(WAYS).unwrap_or(&"");
        format!("{}. {matter} ({way})", at + 1)
    });
    let plan: Vec<_> = plan.collect();
    let names = dice.choose_multiple(PEOPLE, 6).into_iter().copied().collect::<Vec<_>>().join(", ");
    let writer = dice.choice(WRITERS).unwrap_or(&"");
    let prompt = format!(
        "Write what {writer} writes to the board of a housing association in Oslo. The letter has exactly {PARAGRAPHS} \
         paragraphs, one about each of these, in this order:\n\n{}\n\nEach paragraph has 40 to 65 words, is about particular \
         things that happened to this person, and sounds like them. Make up details that nobody else would think of, and \
         begin no two paragraphs alike. About half of the paragraphs say in which month something began or happened. Neighbours \
         and craftsmen have first names, such as {names}.\n\nNever write that water, rain or damp gets into anybody's home, or \
         has done so, not even as a joke or a comparison. Never give the number of an apartment, a year or today's date. Leave \
         out the greeting and the ending, and put an empty line between paragraphs. No headings, no numbers in front, no \
         formatting. Answer only with the {PARAGRAPHS} paragraphs.",
        plan.join("\n")
    );
    for _ in 0..12 {
        let text = ask(model, Effort::Low, &prompt, &mut cost).await?;
        let parts: Vec<_> = text.split("\n\n").map(|part| part.trim().replace('\n', " ")).collect();
        if parts.len() != PARAGRAPHS || parts.iter().any(|part| part.len() < 120) {
            println!("letter {nr} again: {} paragraphs", parts.len());
            continue;
        }
        let text = parts.join("\n\n");
        let question = format!(
            "<letter>\n{text}\n</letter>\n\nDoes any paragraph of this letter say or suggest that water, rain or damp gets into \
             somebody's home, or got into one earlier, such as a ceiling, wall, floor or window that is or was wet, damp or \
             mouldy inside an apartment? What is outside, or in rooms that all share, does not count. End with a line that is \
             only YES or NO."
        );
        let verdict = ask(model, Effort::Medium, &question, &mut cost).await?;
        if verdict.lines().rfind(|line| !line.trim().is_empty()).is_some_and(|line| line.trim() == "NO") {
            println!("letter {nr} is written");
            return Ok((text, cost));
        }
        println!("letter {nr} again: {}", verdict.replace('\n', " "));
    }
    anyhow::bail!("letter {nr} did not become right in twelve tries, which cost ${cost:.3}")
}

async fn ask(model: &Model, effort: Effort, prompt: &str, cost: &mut f64) -> anyhow::Result<String> {
    let model = Model { effort, ..model.clone() };
    let messages = [Message::user(prompt)];
    let mut tries = 0;
    loop {
        let system = "You do exactly what the message asks for, and answer in plain English.";
        let request = Request { system, messages: &messages, job: "writing letters", ..Request::default() };
        match Client::default().reply(&model, &request, |_| {}).await {
            Ok(reply) => {
                *cost += hub_ai::cost(&model, reply.usage);
                return Ok(reply.text());
            }
            Err(_) if tries < 4 => {
                tries += 1;
                tokio::time::sleep(std::time::Duration::from_secs(5 * tries)).await;
            }
            Err(error) => return Err(error.into()),
        }
    }
}
