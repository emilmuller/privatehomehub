//! How a lamp or a heater is that isn't smart itself, and what the devices have to do that control it.
//!
//! An appliance is a row like those of devices, and [`see`] makes it from the rows of its parts. What somebody wants from
//! it, each part does as far as it can, see [`split`]. A plug with a smart bulb behind it stays on when the lamp goes off,
//! because the bulb can't be reached without power.

use hub_house_line::Row;
use hub_protocol::house::{AUTOMATIC, ByHand, Command, DeviceKind, LATER, Role, roles};
use serde_json::Value;

use crate::claims::Aspect;

/// Whether this row is that of an appliance. Its parts are in [`made_of`].
pub fn is_appliance(row: &Row) -> bool {
    row.details.made_of.is_some()
}

/// The rows of its parts that there are, in their order.
pub fn made_of<'a>(appliance: &Row, find: impl Fn(&str) -> Option<&'a Row>) -> Vec<&'a Row> {
    appliance.details.made_of.iter().flatten().filter_map(|key| find(key)).collect()
}

pub(crate) fn roles_of(appliance: &Row, parts: &[&Row]) -> Vec<Role> {
    roles(appliance.kind, &parts.iter().map(|part| part.kind).collect::<Vec<_>>())
}

/// Whether one of its parts has turned off the power of the others.
pub fn is_without_power(appliance: &Row, parts: &[&Row]) -> bool {
    let is_off = |(part, role): (&&Row, Role)| role == Role::Power && part.reachable && part.is_on == Some(false);
    parts.iter().zip(roles_of(appliance, parts)).any(is_off)
}

/// What an appliance is like, going by its parts. `appliance` says what it is, and all else in it is made anew.
pub fn see(appliance: &Row, parts: &[&Row]) -> Row {
    let roles = roles_of(appliance, parts);
    let with = |wanted: Role| -> Vec<&Row> {
        parts.iter().zip(&roles).filter(|(_, role)| **role == wanted).map(|(part, _)| *part).collect()
    };
    let (main, power) = (with(Role::Main), with(Role::Power));
    let is_off = is_without_power(appliance, parts);
    let is_there = main.iter().any(|part| part.reachable);
    // One that is offline may be different by now, and the others know.
    let seen: Vec<&Row> = main.iter().copied().filter(|part| part.reachable || !is_there).collect();
    let is_on = match is_off {
        true => Some(false),
        false if seen.iter().all(|part| part.is_on.is_none()) => None,
        false => Some(seen.iter().any(|part| part.is_on == Some(true))),
    };
    // How bright a lamp is, its plug doesn't know, and neither does a dimmer that says it's a fan.
    let same: Vec<&Row> = main.iter().copied().filter(|part| part.kind == appliance.kind).collect();
    let shining: Vec<&Row> = {
        let same = seen.iter().copied().filter(|part| part.kind == appliance.kind);
        let (on, off): (Vec<_>, Vec<_>) = same.partition(|part| part.is_on == Some(true));
        if on.is_empty() { off } else { on }
    };
    let levels: Vec<f64> = shining.iter().filter_map(|part| part.level).collect();
    let level = match &levels[..] {
        [] => None,
        [first, rest @ ..] if rest.iter().all(|level| level == first) => Some(*first),
        all => Some((all.iter().sum::<f64>() / all.len() as f64).round()),
    };
    let mut can: Vec<String> = Vec::new();
    let mut careful: Vec<String> = Vec::new();
    for part in &main {
        let may = |name: &&String| {
            // It has its own plans, and theirs say nothing about it.
            let is_own = [AUTOMATIC, LATER].contains(&name.as_str());
            ["on", "off"].contains(&name.as_str()) || part.kind == appliance.kind && !is_own
        };
        for (from, to) in [(&part.can, &mut can), (&part.careful, &mut careful)] {
            for name in from.iter().filter(may) {
                if !to.contains(name) {
                    to.push(name.clone());
                }
            }
        }
    }
    let by_hand = by_hand(parts);
    if by_hand.is_some() {
        can.push(AUTOMATIC.into());
    }
    let limit =
        |of: fn(&Row) -> Option<f64>, pick: fn(f64, f64) -> f64| same.iter().filter_map(|part| of(part)).reduce(pick);
    // What goes through its plug is all that it needs.
    let (through, own) =
        (power.iter().filter_map(|part| part.details.power), main.iter().filter_map(|part| part.details.power));
    let watts = through.reduce(f64::max).or_else(|| own.reduce(|one, other| one + other));
    let mut now = Row {
        key: appliance.key.clone(),
        name: appliance.name.clone(),
        kind: appliance.kind,
        what: appliance.what.clone(),
        state: is_on.map(|is_on| if is_on { "on" } else { "off" }.into()),
        is_on,
        level,
        can,
        careful,
        reachable: is_there || is_off,
        ..Row::default()
    };
    now.details.made_of.clone_from(&appliance.details.made_of);
    now.details.inside = appliance.details.inside;
    now.details.warmest = limit(|part| part.details.warmest, f64::min);
    now.details.coolest = limit(|part| part.details.coolest, f64::max);
    now.details.warmth = shining.iter().find_map(|part| part.details.warmth);
    now.details.color = shining.iter().find_map(|part| part.details.color.clone());
    now.details.battery = main.iter().filter_map(|part| part.details.battery).reduce(f64::min);
    now.details.power = watts;
    now.details.by_hand = by_hand;
    now
}

/// As long as one of them is set by hand, the whole is.
fn by_hand(parts: &[&Row]) -> Option<ByHand> {
    let mut all = parts.iter().filter_map(|part| part.details.by_hand.as_ref());
    let first = all.next()?.clone();
    Some(all.fold(first, |one, other| ByHand {
        until: one.until.zip(other.until).map(|(one, other)| one.max(other)),
        ..one
    }))
}

/// What the parts have to do so that an appliance does this, by their keys. Those that give power to the others come first,
/// and not each part has something to do.
///
/// For people, a lamp goes on when they choose how bright it is. Rules only say how it looks while it's on, so for them
/// `turns_on` is false.
pub fn split(appliance: &Row, parts: &[&Row], command: &Command, turns_on: bool) -> Vec<(String, Command)> {
    let does = |(part, role): (&&Row, Role)| {
        Some((role == Role::Main, part.key.clone(), for_part(appliance, part, role, command, turns_on)?))
    };
    let mut all: Vec<_> = parts.iter().zip(roles_of(appliance, parts)).filter_map(does).collect();
    all.sort_by_key(|(is_main, ..)| *is_main);
    all.into_iter().map(|(_, key, command)| (key, command)).collect()
}

/// The same for right now: whoever is offline is left out if others answer. Nobody does for a lamp that should go off and has
/// no power. Bulbs that only get their power with this are told as well, although they need a moment.
pub fn split_now(appliance: &Row, parts: &[&Row], command: &Command, turns_on: bool) -> Option<Vec<(String, Command)>> {
    if !appliance.can.contains(&command.name) {
        return None;
    }
    let mut all = split(appliance, parts, command, turns_on);
    let is_there = |key: &str| parts.iter().any(|part| part.key == key && part.reachable);
    if is_without_power(appliance, parts) {
        let gets_power = all.iter().any(|(key, command)| command.name == "on" && is_there(key));
        let is_dark = command.name == "off" || command.name == "level" && command.to.as_f64() == Some(0.);
        if is_dark && !gets_power {
            return Some(Vec::new());
        }
    } else if all.iter().any(|(key, _)| is_there(key)) {
        all.retain(|(key, _)| is_there(key));
    }
    (!all.is_empty()).then_some(all)
}

/// Whether a part is the way this command wants it, as far as it shows.
pub fn has_done(part: &Row, command: &Command) -> bool {
    let is_near = |now: Option<f64>, by: f64| match (now, command.to.as_f64()) {
        (Some(now), Some(to)) => (now - to).abs() <= by,
        _ => true,
    };
    match command.name.as_str() {
        "on" => part.is_on != Some(false),
        "off" => part.is_on != Some(true),
        "level" if command.to.as_f64() == Some(0.) => part.is_on != Some(true),
        "level" => is_near(part.level, 1.),
        // Bulbs round it to what they can show.
        "warmth" => is_near(part.details.warmth, 100.),
        _ => true,
    }
}

/// What one of its parts has to do, if anything.
pub(crate) fn for_part(appliance: &Row, part: &Row, role: Role, command: &Command, turns_on: bool) -> Option<Command> {
    let is_look = appliance.kind == DeviceKind::Light && Aspect::of(command).is_some_and(Aspect::is_look);
    let is_dark = command.name == "level" && command.to.as_f64().is_some_and(|level| level <= 0.);
    let power = || (is_look && turns_on).then(|| Command::new(if is_dark { "off" } else { "on" }));
    match (role, command.name.as_str()) {
        (_, "on") | (Role::Main, "off") => return Some(command.clone()),
        (Role::Power, _) => return power().filter(|power| power.name == "on"),
        _ => {}
    }
    if part.kind != appliance.kind || !part.can.contains(&command.name) {
        return power();
    }
    let to = match (command.name.as_str(), command.to.as_f64()) {
        // Some bulbs in a lamp can be warmer than others.
        ("warmth", Some(to)) => {
            let to = to.max(part.details.warmest.unwrap_or(to));
            Value::from(to.min(part.details.coolest.unwrap_or(to)))
        }
        _ => command.to.clone(),
    };
    Some(Command { name: command.name.clone(), to })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn row(key: &str, kind: &str, more: serde_json::Value) -> Row {
        let mut row = json!({ "key": key, "name": key, "kind": kind, "reachable": true, "can": ["on", "off"] });
        row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(row).unwrap()
    }

    fn lamp(parts: &[&Row]) -> Row {
        let keys: Vec<&str> = parts.iter().map(|part| part.key.as_str()).collect();
        row("lamp", "light", json!({ "what": "floor_lamp", "details": { "made_of": keys } }))
    }

    fn bulb(key: &str, is_on: bool, level: f64, reachable: bool) -> Row {
        let details = json!({ "warmest": 2200, "coolest": if key == "a" { 4000 } else { 6500 }, "warmth": 2700 });
        let can = ["on", "off", "level", "warmth"];
        row(
            key,
            "light",
            json!({ "is_on": is_on, "level": level, "reachable": reachable, "can": can, "details": details }),
        )
    }

    fn plug(is_on: bool, watts: f64) -> Row {
        row("plug", "switch", json!({ "what": "outlet", "is_on": is_on, "details": { "power": watts } }))
    }

    fn told(appliance: &Row, parts: &[&Row], command: Command, turns_on: bool) -> String {
        let to = |command: &Command| if command.to.is_null() { String::new() } else { format!(" {}", command.to) };
        let all = split(appliance, parts, &command, turns_on).into_iter();
        all.map(|(key, command)| format!("{key} {}{}", command.name, to(&command))).collect::<Vec<_>>().join(", ")
    }

    #[test]
    fn a_lamp_on_a_plug() {
        let plug = plug(true, 8.5);
        let lamp = see(&lamp(&[&plug]), &[&plug]);
        assert_eq!((lamp.kind, lamp.what.as_deref(), lamp.is_on), (DeviceKind::Light, Some("floor_lamp"), Some(true)));
        assert_eq!((lamp.can.join(" "), lamp.level, lamp.details.power), ("on off".into(), None, Some(8.5)));
        assert_eq!(told(&lamp, &[&plug], Command::new("off"), true), "plug off");
        assert_eq!(told(&lamp, &[&plug], Command::to("level", 40), false), "", "it can't be dimmed");
    }

    #[test]
    fn a_lamp_with_several_bulbs() {
        let bulbs = [bulb("a", true, 40., true), bulb("b", true, 61., true), bulb("c", false, 100., true)];
        let parts: Vec<&Row> = bulbs.iter().collect();
        let lamp = see(&lamp(&parts), &parts);
        assert_eq!((lamp.is_on, lamp.level), (Some(true), Some(51.)), "those that are on count");
        assert_eq!((lamp.details.warmest, lamp.details.coolest), (Some(2200.), Some(6500.)));
        assert_eq!(told(&lamp, &parts, Command::new("off"), true), "a off, b off, c off");
        assert_eq!(
            told(&lamp, &parts, Command::to("warmth", 5000.), true),
            "a warmth 4000.0, b warmth 5000.0, c warmth 5000.0"
        );
    }

    #[test]
    fn a_bulb_that_has_done_it() {
        let lit = bulb("a", true, 40., true);
        let done = |command: Command| has_done(&lit, &command);
        assert!(done(Command::new("on")) && done(Command::to("level", 40.4)) && done(Command::to("warmth", 2710)));
        assert!(!done(Command::new("off")) && !done(Command::to("level", 0)) && !done(Command::to("level", 80)));
        assert!(done(Command::to("color", "#ff0000")), "nobody waits for what can't be compared");
    }

    #[test]
    fn a_bulb_that_is_offline() {
        let bulbs = [bulb("a", true, 40., false), bulb("b", false, 60., true)];
        let parts: Vec<&Row> = bulbs.iter().collect();
        let now = see(&lamp(&parts), &parts);
        assert_eq!((now.reachable, now.is_on, now.level), (true, Some(false), Some(60.)));
        let told = split_now(&now, &parts, &Command::new("on"), true).unwrap();
        assert_eq!(told, [("b".to_owned(), Command::new("on"))]);
        let bulbs = [bulb("a", true, 40., false)];
        let parts: Vec<&Row> = bulbs.iter().collect();
        let now = see(&lamp(&parts), &parts);
        assert_eq!((now.reachable, now.is_on, now.level), (false, Some(true), Some(40.)), "the last that is known");
        let now = see(&lamp(&[]), &[]);
        assert!(!now.reachable && now.can.is_empty() && now.is_on.is_none(), "nothing controls it");
        assert_eq!(split_now(&now, &[], &Command::new("on"), true), None);
    }

    #[test]
    fn bulbs_behind_a_plug() {
        let (on, off) = (plug(true, 9.), plug(false, 0.));
        let (bulb, gone) = (bulb("a", true, 40., true), bulb("a", true, 40., false));
        let now = see(&lamp(&[&bulb, &on]), &[&bulb, &on]);
        assert_eq!((now.is_on, now.level, now.details.power), (Some(true), Some(40.), Some(9.)));
        assert_eq!(told(&now, &[&bulb, &on], Command::new("off"), true), "a off", "the bulb needs the power");
        assert_eq!(told(&now, &[&bulb, &on], Command::new("on"), true), "plug on, a on");
        assert_eq!(told(&now, &[&bulb, &on], Command::to("level", 20), true), "plug on, a level 20");
        assert_eq!(told(&now, &[&bulb, &on], Command::to("level", 20), false), "a level 20");
        assert_eq!(told(&now, &[&bulb, &on], Command::to("level", 0), true), "a level 0");
        let now = see(&lamp(&[&gone, &off]), &[&gone, &off]);
        assert_eq!((now.reachable, now.is_on), (true, Some(false)), "it isn't offline, but off");
        assert!(is_without_power(&now, &[&gone, &off]));
        let told = |command: &str| split_now(&now, &[&gone, &off], &Command::new(command), true).map(|all| all.len());
        assert_eq!((told("on"), told("off")), (Some(2), Some(0)), "nothing has to be done for a lamp that is off");
    }

    #[test]
    fn one_bulb_in_it_cannot_be_dimmed() {
        let (plain, bulb) = (row("b", "light", json!({ "is_on": true })), bulb("a", true, 40., true));
        let now = see(&lamp(&[&plain, &bulb]), &[&plain, &bulb]);
        assert!(now.can.contains(&"level".into()));
        assert_eq!(told(&now, &[&plain, &bulb], Command::to("level", 20), true), "b on, a level 20");
        assert_eq!(told(&now, &[&plain, &bulb], Command::to("level", 0), true), "b off, a level 0");
        assert_eq!(told(&now, &[&plain, &bulb], Command::to("level", 20), false), "a level 20");
    }

    #[test]
    fn it_is_by_hand_for_as_long_as_one_of_its_parts() {
        let hand = |until: serde_json::Value| json!({ "by_hand": { "until": until, "wants": { "do": "off" } } });
        let one = row("a", "light", json!({ "is_on": true, "details": hand(json!("2026-12-24T12:00:00Z")) }));
        let other = row("b", "light", json!({ "is_on": true, "details": hand(json!("2026-12-24T13:00:00Z")) }));
        let now = see(&lamp(&[&one, &other]), &[&one, &other]);
        assert_eq!(now.details.by_hand.unwrap().until, Some("2026-12-24T13:00:00Z".parse().unwrap()));
        assert_eq!(now.can, ["on", "off", AUTOMATIC]);
    }
}
