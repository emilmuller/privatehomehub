//! Reads what a program returned, and says exactly what is wrong with it. The AI corrects itself with that.

use hub_protocol::screens::{Look, Part};
use serde_json::Value;

use crate::{
    ScreenError,
    run::{Result, Seen},
};

const LARGEST_DRAWING: usize = 200_000;

pub fn read(seen: Seen, doubt: bool) -> std::result::Result<Result, ScreenError> {
    let mut looks = Vec::new();
    let mut doubts = Vec::new();
    let mut one = |value: &Value| -> std::result::Result<Look, String> {
        let look: Look = serde_json::from_value(value.clone()).map_err(|error| {
            let place = innermost(&value["parts"]).map(|(place, error)| format!("{place}: {error}"));
            place.unwrap_or_else(|| error.to_string())
        })?;
        if doubt {
            compare(&value["parts"], &serde_json::to_value(&look.parts).unwrap_or_default(), "", &mut doubts);
        }
        drawings(&look.parts)?;
        Ok(look)
    };
    let mut additions = Vec::new();
    for step in &seen.additions {
        let looks = step.iter().map(|(words, value)| match one(value) {
            Ok(look) => Ok((words.clone(), look)),
            Err(problem) => Err(ScreenError::Broken(format!("What it adds to {words}: {problem}"))),
        });
        additions.push(looks.collect::<std::result::Result<Vec<_>, _>>()?);
    }
    for value in seen.looks {
        let mut look = one(&value).map_err(ScreenError::Broken)?;
        look.say = look.say.or_else(|| seen.said.clone());
        looks.push(look);
    }
    for behind in seen.behind {
        let look = serde_json::from_value::<Look>(behind.clone()).map_err(|error| {
            let place = innermost(&behind["parts"]).map(|(place, error)| format!("{place}: {error}"));
            ScreenError::Broken(format!("Behind a tab, {}", place.unwrap_or_else(|| error.to_string())))
        })?;
        drawings(&look.parts).map_err(ScreenError::Broken)?;
    }
    doubts.extend(seen.missing.iter().map(|id| format!("There is no event, photo, file or device {id} here")));
    doubts.sort();
    doubts.dedup();
    doubts.truncate(12);
    let glance = seen.glance.map(serde_json::from_value).transpose();
    let glance = glance.map_err(|error| ScreenError::Broken(format!("glance: {error}")))?;
    let dated = seen.dated.map(serde_json::from_value).transpose();
    let dated = dated.map_err(|error| ScreenError::Broken(format!("calendar: {error}")))?.unwrap_or_default();
    let noticed = seen.noticed.map(serde_json::from_value).transpose();
    let noticed = noticed.map_err(|error| ScreenError::Broken(format!("notices: {error}")))?.unwrap_or_default();
    Ok(Result {
        looks,
        glance,
        dated,
        noticed,
        doubts,
        additions,
        brings: seen.brings,
        has_changed: seen.has_changed,
        said: seen.said,
        used: seen.used,
    })
}

/// A drawing is lines and shapes. Whatever would make an app fetch or run something is not one.
pub(crate) fn drawings(parts: &[Part]) -> std::result::Result<(), String> {
    let refused = |why: &str| Err(format!("drawing: {why}"));
    for part in parts {
        match part {
            Part::Row { parts } | Part::Grid { parts, .. } | Part::Card { parts, .. } => drawings(parts)?,
            Part::Drawing { svg, .. } => {
                let small = svg.to_lowercase();
                if !small.trim_start().starts_with("<svg") || !small.trim_end().ends_with("</svg>") {
                    return refused("It has to be one <svg …>…</svg>");
                }
                if svg.len() > LARGEST_DRAWING {
                    return refused("It is too large. Draw it with fewer shapes");
                }
                if ["<!", "<?", "<script", "<foreignobject", "<image", "@import"]
                    .iter()
                    .any(|word| small.contains(word))
                {
                    return refused("Only shapes and text are allowed");
                }
                let elsewhere = |start: &str| {
                    small
                        .split(start)
                        .skip(1)
                        .any(|rest| !rest.trim_start_matches(['=', ' ', '"', '\'']).starts_with('#'))
                };
                if elsewhere("href") || elsewhere("url(") {
                    return refused("href and url() can only point to something inside of it, such as #shade");
                }
            }
            _ => {}
        }
    }
    Ok(())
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
    use super::*;
    use crate::GUIDE;

    #[test]
    fn drawings_stay_inside() {
        let ok = |inside: &str| {
            let part = Part::Drawing { svg: format!("<svg viewBox=\"0 0 9 9\">{inside}</svg>"), about: String::new() };
            drawings(&[Part::Row { parts: vec![part] }]).is_ok()
        };
        assert!(ok("<rect fill=\"url(#a)\"/><use href='#b'/>"));
        for bad in [
            "<image href=\"x\"/>",
            "<use xlink:href=\"file:///etc/passwd\"/>",
            "<rect fill=\"url(http://x)\"/>",
            "<script/>",
            "<!ENTITY a>",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }

    #[test]
    fn the_guide_lists_the_icons() {
        let (_, list) = GUIDE.split_once("\nIcons: ").expect("the guide has a line about icons");
        let list = list.lines().next().unwrap_or_default();
        let listed: Vec<_> = list.split([' ', ',', '.']).collect();
        // Those of the app itself.
        const OWN: [&str; 3] = ["homehub", "more-pages", "fewer-pages"];
        let names = hub_icons::names().filter(|name| hub_icons::is_thing(name) && !OWN.contains(name));
        let missing: Vec<_> = names.filter(|name| !listed.contains(name)).collect();
        assert!(missing.is_empty(), "the guide does not mention {missing:?}");
    }
}
