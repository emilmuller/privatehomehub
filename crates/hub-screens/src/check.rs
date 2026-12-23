//! Reads what a program returned, and says exactly what is wrong with it. The AI corrects itself with that.

use hub_protocol::screens::Look;
use serde_json::Value;

use crate::{
    ScreenError,
    run::{Result, Seen},
};

pub fn read(seen: Seen, doubt: bool) -> std::result::Result<Result, ScreenError> {
    let mut looks = Vec::new();
    let mut doubts = Vec::new();
    for value in seen.looks {
        let mut look: Look = serde_json::from_value(value.clone()).map_err(|error| {
            let place = innermost(&value["parts"]).map(|(place, error)| format!("{place}: {error}"));
            ScreenError::Broken(place.unwrap_or_else(|| error.to_string()))
        })?;
        if doubt {
            compare(&value["parts"], &serde_json::to_value(&look.parts).unwrap_or_default(), "", &mut doubts);
        }
        look.say = look.say.or_else(|| seen.said.clone());
        looks.push(look);
    }
    for behind in seen.behind {
        serde_json::from_value::<Look>(behind.clone()).map_err(|error| {
            let place = innermost(&behind["parts"]).map(|(place, error)| format!("{place}: {error}"));
            ScreenError::Broken(format!("Behind a tab, {}", place.unwrap_or_else(|| error.to_string())))
        })?;
    }
    doubts.sort();
    doubts.dedup();
    doubts.truncate(12);
    let glance = seen.glance.map(serde_json::from_value).transpose();
    let glance = glance.map_err(|error| ScreenError::Broken(format!("glance: {error}")))?;
    Ok(Result { looks, glance, doubts })
}

/// Where the smallest part is that cannot be read.
fn innermost(parts: &Value) -> Option<(String, String)> {
    for (number, part) in parts.as_array()?.iter().enumerate() {
        let name = part["part"].as_str().unwrap_or("part");
        let here = format!("{name} (number {} there)", number + 1);
        if let Some((place, error)) = innermost(&part["parts"]) {
            return Some((format!("{here} › {place}"), error));
        }
        if let Err(error) = serde_json::from_value::<hub_protocol::screens::Part>(part.clone()) {
            return Some((here, error.to_string()));
        }
    }
    None
}

/// Finds what the app would silently leave out: options that do not exist and icons nobody has drawn.
fn compare(given: &Value, understood: &Value, place: &str, found: &mut Vec<String>) {
    match (given, understood) {
        (Value::Object(given), Value::Object(understood)) => {
            let place = given.get("part").and_then(Value::as_str).unwrap_or(place);
            if understood.get("part").is_some_and(|part| part == "unknown") {
                found.push(format!("There is no part called {place}"));
                return;
            }
            for (name, value) in given {
                match understood.get(name) {
                    Some(same) if name != "with" && name != "drag" && name != "set" => {
                        compare(value, same, name, found);
                    }
                    Some(_) => {}
                    None if value.is_null() || name == "part" => {}
                    None => found.push(format!("{place} has no option “{name}”")),
                }
            }
            if let Some(icon) = given.get("icon").and_then(Value::as_str).filter(|icon| !is_icon(icon)) {
                found.push(no_icon(icon));
            }
        }
        (Value::Array(given), Value::Array(understood)) => {
            for (given, understood) in given.iter().zip(understood) {
                compare(given, understood, place, found);
            }
        }
        _ => {}
    }
}

pub fn is_icon(name: &str) -> bool {
    hub_icons::find(name).is_some()
}

pub fn no_icon(name: &str) -> String {
    let like = hub_icons::similar(name).into_iter().take(6).collect::<Vec<_>>().join(", ");
    let like = if like.is_empty() { String::new() } else { format!(". Similar ones: {like}") };
    format!("There is no icon called “{name}”{like}")
}

#[cfg(test)]
mod tests {
    use crate::GUIDE;

    #[test]
    fn the_guide_lists_the_icons() {
        let (_, list) = GUIDE.split_once("\nIcons: ").expect("the guide has a line about icons");
        let list = list.lines().next().unwrap_or_default();
        let listed: Vec<_> = list.split([' ', ',', '.']).collect();
        for name in hub_icons::names().filter(|name| hub_icons::is_thing(name) && *name != "homehub") {
            assert!(listed.contains(&name), "the guide does not mention {name}");
        }
    }
}
