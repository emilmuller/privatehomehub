//! What the AI gives to a tool, for whoever has to allow it: in words that everybody understands. Exactly how it stands is
//! under Details.

use std::collections::HashMap;

use hub_protocol::Audience;
use hub_words::cut;
use serde_json::Value;
use uuid::Uuid;

use super::{Failure, Work, capital, find};
use crate::finds::CONVERSATIONS;

/// Nobody reads more than that of one thing before they decide.
const LONGEST: usize = 2000;
/// Something that the hub can't name still has to be seen, because it could be somebody who gets to see it.
const UNKNOWN: &str = "an unnamed item";

/// What the lines of a longer text begin with, except for the first one.
pub const INSIDE: &str = "    ";

/// One line for each thing that is given, such as `Name: Cabin`.
pub async fn in_words(work: &Work, input: &Value) -> Result<String, Failure> {
    let mut ids = Vec::new();
    ids_in(input, &mut ids);
    let names = names(work, &ids).await?;
    let lines = input.as_object().into_iter().flatten().filter_map(|(name, value)| {
        let words = said(value, &names)?;
        Some(if is_id(name) { capital(&words) } else { format!("{}: {words}", label(name)) })
    });
    Ok(lines.collect::<Vec<_>>().join("\n"))
}

/// Something is known by its name and not by what its place in a request is called.
fn is_id(name: &str) -> bool {
    matches!(name, "id" | "ids")
}

fn label(name: &str) -> String {
    let name = name.trim_end_matches("_ids").trim_end_matches("_id");
    capital(&name.replace('_', " "))
}

fn ids_in(value: &Value, ids: &mut Vec<Uuid>) {
    match value {
        Value::String(text) => ids.extend(text.parse::<Uuid>()),
        Value::Array(all) => all.iter().for_each(|one| ids_in(one, ids)),
        Value::Object(all) => all.values().for_each(|one| ids_in(one, ids)),
        _ => {}
    }
}

/// What these are called: people, groups, devices, and everything that the AI could find.
async fn names(work: &Work, ids: &[Uuid]) -> Result<HashMap<Uuid, String>, Failure> {
    let account = &work.account;
    let mut names = HashMap::new();
    if ids.is_empty() {
        return Ok(names);
    }
    let (people, groups) = (account.home.home.people().await?, account.groups.names().await?);
    names.extend(people.into_iter().map(|person| (person.id, person.name)));
    names.extend(groups.all().iter().map(|group| (group.id, groups.who(Audience::Circle(group.id)))));
    if ids.iter().any(|id| !names.contains_key(id)) {
        let devices = account.reachable().await?;
        names.extend(devices.into_iter().map(|one| (one.device.id, format!("“{}”", one.device.name))));
    }
    let index = &account.hub.index;
    let reader = find::reader(work).await?;
    for id in ids {
        if names.contains_key(id) {
            continue;
        }
        let Some(key) = index.named(&reader, *id).await else { continue };
        let is_chat = key.source == CONVERSATIONS;
        if let Some((_, thing)) = index.things(&reader, &[key]).await?.pop() {
            let title = if is_chat && thing.title.is_empty() { "New chat".into() } else { thing.title };
            names.insert(*id, format!("“{title}”"));
        }
    }
    Ok(names)
}

/// None if there is nothing to say.
fn said(value: &Value, names: &HashMap<Uuid, String>) -> Option<String> {
    let words = match value {
        Value::Null => return None,
        Value::Bool(true) => "Yes".into(),
        Value::Bool(false) => "No".into(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => match text.parse::<Uuid>() {
            Ok(id) => names.get(&id).map_or(UNKNOWN, String::as_str).to_owned(),
            // Whatever a text says, nobody takes it for a line that the hub wrote.
            Err(_) => text.trim().lines().collect::<Vec<_>>().join(&format!("\n{INSIDE}")),
        },
        Value::Array(all) => {
            let all: Vec<String> = all.iter().filter_map(|one| said(one, names)).collect();
            all.join(if all.iter().any(|one| one.contains(", ")) { "; " } else { ", " })
        }
        Value::Object(all) => {
            let all = all.iter().filter_map(|(name, value)| {
                let words = said(value, names)?;
                Some(if is_id(name) { words } else { format!("{}: {words}", label(name).to_lowercase()) })
            });
            all.collect::<Vec<_>>().join(", ")
        }
    };
    (!words.is_empty()).then(|| cut(&words, LONGEST))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn it_says_what_people_know() {
        let (anna, unknown) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let names = HashMap::from([(anna, "Anna".to_owned())]);
        let words = |value: Value| said(&value, &names);
        assert_eq!(words(json!([anna, unknown])).as_deref(), Some("Anna, an unnamed item"));
        assert_eq!(words(json!(null)), None);
        assert_eq!(words(json!(false)).as_deref(), Some("No"));
        let ways =
            json!([{ "label": "Mobile", "value": "+47 900 00 000" }, { "label": "Work", "value": "22 00 00 00" }]);
        assert_eq!(
            words(ways).as_deref(),
            Some("label: Mobile, value: +47 900 00 000; label: Work, value: 22 00 00 00")
        );
        assert_eq!(
            (label("keep_out_of_photos").as_str(), label("folder_id").as_str()),
            ("Keep out of photos", "Folder")
        );
        assert_eq!(words(json!("a".repeat(LONGEST + 100))).unwrap().chars().count(), LONGEST + 1);
    }
}
