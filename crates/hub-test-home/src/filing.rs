//! What the pretend AI does with files that somebody uploads without choosing a place, and a few that it has put away.

use std::{fs, path::Path, time::Duration};

use anyhow::ensure;
use hub_client::{
    Session,
    protocol::{ai::ConversationState, wiki::Topic},
};
use hub_words::listed;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::pretend_ai::Say;

/// Where something goes: a word in its name or in what the hub reads in it, the folder, what it is called there if its name
/// says nothing, and what it is.
type Rule = (&'static str, &'static str, &'static str, &'static str);

const RULES: &[Rule] = &[
    ("dishwasher", MANUALS, "", "Manual of the dishwasher in the kitchen, with its error codes"),
    ("electricity", "Bills", "Electricity bill May 2026", "Electricity bill for May 2026, 812 kr, due on 14 June"),
    ("water", "Bills", "Water bill 2026", "Water bill for the first half of 2026, 1,460 kr"),
    ("survey", "Work/Survey", "", "Survey of 1,200 households about their energy use, one row for each household"),
    ("contract", "Work", "", "Employment contract, signed in 2024"),
];
/// The only thing that the others need as well.
const MANUALS: &str = "Manuals";

const UPLOADED: &[(&str, &str)] = &[
    ("scan_0042.txt", "Fjord Electricity\nInvoice for May 2026\nElectricity 612 kWh\nTo pay: 812 kr by 14 June 2026\n"),
    ("Water 2026.txt", "Town of Skogveien\nWater and drains, January to June 2026\nTo pay: 1,460 kr\n"),
];

/// Bob uploads two bills, so that there is something to see where the hub says what it has put away.
pub async fn fill(bob: &Session, scratch: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(scratch)?;
    let mut bills = Vec::new();
    for (name, text) in UPLOADED {
        let path = scratch.join(name);
        fs::write(&path, text)?;
        bills.push(bob.upload_unsorted(&path, |_| {}).await?.id);
        fs::remove_file(&path)?;
    }
    // Other files may be on their way as well, such as those that came with an email.
    for _ in 0..240 {
        let handling = bob.ai().handling(&Topic::files()).await?;
        let is_done = |bill: &Uuid| {
            let one = handling.handled.iter().find(|one| one.id == *bill);
            one.and_then(|one| one.run.as_ref()).is_some_and(|run| run.state != ConversationState::Working)
        };
        if bills.iter().all(is_done) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    ensure!(false, "the pretend AI does not put files away");
    Ok(())
}

/// What there is to put away: its name, its id, and everything that is said about it.
fn uploaded(question: &str) -> Vec<(&str, &str, &str)> {
    let files = question.split_once("<files>").map_or("", |(_, rest)| rest);
    let files = files.split_once("</files>").map_or(files, |(files, _)| files);
    let each = files.split("\n- ").filter_map(|text| {
        let (_, rest) = text.split_once('“')?;
        let (name, rest) = rest.split_once('”')?;
        Some((name, rest.split_once("id ")?.1.get(..36)?, text))
    });
    each.collect()
}

/// `question` is in small letters.
pub fn put_away(question: &str, turn: usize) -> Say {
    let known: Vec<(&str, &str, &Rule)> = uploaded(question)
        .into_iter()
        .filter_map(|(name, id, text)| Some((name, id, RULES.iter().find(|(word, ..)| text.contains(word))?)))
        .collect();
    let (shared, own): (Vec<_>, Vec<_>) = known.into_iter().partition(|(.., (_, folder, ..))| *folder == MANUALS);
    let change = |(name, id, (_, folder, better, about)): &(&str, &str, &Rule), place: &str| {
        let mut change = json!({ "change": "move", "ids": [id], "path": folder, "place": place, "about": about });
        let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
        if !better.is_empty() && name.starts_with("scan") {
            change["name"] = json!(format!("{better}.{ending}"));
        }
        change
    };
    let changes = |files: &[(&str, &str, &Rule)], place: &str| -> Vec<(&'static str, Value)> {
        let changes: Vec<Value> = files.iter().map(|file| change(file, place)).collect();
        vec![("change_files", json!({ "changes": changes }))]
    };
    match (turn, own.is_empty(), shared.is_empty()) {
        (0, false, _) => Say { calls: changes(&own, "private"), ..Say::default() },
        (0, true, false) | (1, false, false) => Say { calls: changes(&shared, "home"), ..Say::default() },
        (_, true, true) => {
            Say { text: "Everything stayed where it was, because nothing says what it belongs to.", ..Say::default() }
        }
        _ => {
            // Up to the comma, it says what a file is, and after that what is in it.
            let what = |about: &str| about.split(", ").next().unwrap_or(about).to_owned();
            let mut all: Vec<String> = own.iter().chain(&shared).map(|(.., (.., about))| what(about)).collect();
            all.dedup();
            all.iter_mut().skip(1).for_each(|words| words[..1].make_ascii_lowercase());
            Say { made: format!("{}.", listed(&all)), ..Say::default() }
        }
    }
}
