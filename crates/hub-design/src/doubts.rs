//! What an app would leave out without a word.

use serde_json::Value;

/// Finds what the app would silently leave out: options that do not exist and icons nobody has drawn.
pub fn compare(given: &Value, understood: &Value, place: &str, found: &mut Vec<String>) {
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
