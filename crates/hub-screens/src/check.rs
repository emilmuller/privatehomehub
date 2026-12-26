//! Reads what a program returned, and says exactly what is wrong with it. The AI corrects itself with that.

use std::collections::HashSet;

use hub_design::compare;
use hub_protocol::{
    design::Node,
    screens::{Look, OnDevice, Part},
};
use serde_json::Value;

use crate::{
    ScreenError,
    run::{Result, Seen},
};

const LARGEST_DRAWING: usize = 200_000;
/// Whatever is larger than this has a picture or a library written into it.
const LARGEST_PAGE: usize = 1_500_000;
/// Each one is loaded once the program asks for it.
const MOST_FILES: usize = 200;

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
        let mut look = look;
        // Only the hub asks this.
        look.asks = None;
        drawings(&look.parts)?;
        programs(&mut look.parts)?;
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
    let mut on_widgets = Vec::new();
    for (name, value) in &seen.on_widgets {
        let look = one(value).map_err(|problem| ScreenError::Broken(format!("The widget {name}: {problem}")))?;
        on_widgets.push((name.clone(), look));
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
    if doubt {
        doubts.extend(seen.doubts);
        let all = looks.iter().chain(on_widgets.iter().map(|(_, look)| look));
        doubts.extend(all.flat_map(|look| hub_snapshot::unread(&look.parts)));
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
    let offers = seen.offers.map(serde_json::from_value).transpose();
    let offers = offers.map_err(|error| ScreenError::Broken(format!("widgets: {error}")))?.unwrap_or_default();
    Ok(Result {
        looks,
        offers,
        on_widgets,
        glance,
        dated,
        noticed,
        doubts,
        additions,
        brings: seen.brings,
        has_changed: seen.has_changed,
        said: seen.said,
        used: seen.used,
        asks: seen.asks,
    })
}

/// A drawing is lines and shapes. Whatever would make an app fetch or run something is not one.
pub(crate) fn drawings(parts: &[Part]) -> std::result::Result<(), String> {
    let refused = |why: &str| Err(format!("drawing: {why}"));
    for part in parts {
        match part {
            Part::Row { parts } | Part::Grid { parts, .. } | Part::Card { parts, .. } => drawings(parts)?,
            Part::Design(node) => {
                let mut result = Ok(());
                node.each(&mut |node| {
                    if let (Ok(()), Some(part)) = (&result, &node.part) {
                        result = drawings(std::slice::from_ref(part));
                    }
                });
                result?;
            }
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

/// Gives everything that runs on devices a name of its own.
fn programs(parts: &mut [Part]) -> std::result::Result<(), String> {
    let mut names = HashSet::new();
    each_on_device(parts, &mut |program| {
        if program.page.trim().is_empty() {
            return Err("on_device: It needs a function or HTML, such as on_device(hub => { … })".into());
        }
        if program.page.len() > LARGEST_PAGE {
            return Err("on_device: It is too large. Hand over what it shows as data, and import libraries".into());
        }
        if program.files.len() > MOST_FILES {
            return Err(format!("on_device: It can have {MOST_FILES} files at most"));
        }
        let mut number = 1;
        let given = std::mem::take(&mut program.id);
        program.id.clone_from(&given);
        while !names.insert(program.id.clone()) {
            number += 1;
            program.id = format!("{given}#{number}");
        }
        Ok(())
    })
}

/// Visits everything that runs on devices, also in designs.
pub fn each_on_device<E>(
    parts: &mut [Part],
    visit: &mut impl FnMut(&mut OnDevice) -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    fn in_node<E>(
        node: &mut Node,
        visit: &mut impl FnMut(&mut OnDevice) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        if let Some(part) = &mut node.part {
            each_on_device(std::slice::from_mut(part), visit)?;
        }
        node.inside.iter_mut().try_for_each(|node| in_node(node, visit))
    }
    parts.iter_mut().try_for_each(|part| match part {
        Part::OnDevice(program) => visit(program),
        Part::Row { parts } | Part::Grid { parts, .. } | Part::Card { parts, .. } => each_on_device(parts, visit),
        Part::Design(node) => in_node(node, visit),
        _ => Ok(()),
    })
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
        const OWN: [&str; 2] = ["homehub", "live-activities"];
        let names = hub_icons::names().filter(|name| hub_icons::is_thing(name) && !OWN.contains(name));
        let missing: Vec<_> = names.filter(|name| !listed.contains(name)).collect();
        assert!(missing.is_empty(), "the guide does not mention {missing:?}");
    }
}
