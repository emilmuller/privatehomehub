//! Everything that a device of the hub's own smart home says, and what it said before. It is how the assistant finds out
//! why something doesn't work.

use hub_protocol::house::{AskGraph, ContactState, Device, Firmware, Graph, GraphKind, Inside, Pace, UpdateStage};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use super::{Failure, Job, Output, Work, house};
use crate::clock;

pub const LOOK_AT_DEVICE: &str = "look_at_device";

#[derive(Deserialize, JsonSchema)]
pub struct LookInput {
    /// Its name or id.
    device: String,
    /// What one of its values was over a time. Without it, you get everything as it is now.
    #[serde(default)]
    history: Option<Over>,
}

#[derive(Deserialize, JsonSchema)]
struct Over {
    /// The key of the value, as this tool lists it, such as 1/6/0. "connected" says when the device could be reached.
    /// Leave it out for the value that says most about the device.
    #[serde(default)]
    value: Option<String>,
    /// A local time such as 2026-12-24T08:00.
    from: String,
    /// Until now if you leave it out.
    #[serde(default)]
    to: Option<String>,
    /// How many pieces to divide the time into, 24 if you leave it out and 200 at most.
    #[serde(default)]
    pieces: Option<u32>,
}

pub struct LookAtDevice;

impl Job for LookAtDevice {
    type Input = LookInput;
    const NAME: &'static str = LOOK_AT_DEVICE;
    const ABOUT: &'static str = "Shows everything about one device: whether the hub reaches it and what is wrong if not, \
        who made it, every value that it has with its unit, and what happened at it last. With history, what one of its \
        values was over time, such as how warm it was last night, how much power a plug used or when a blind moved. Use \
        it to find out why something doesn't work and to answer questions about the past.";

    fn title(input: &Self::Input) -> String {
        match input.history {
            Some(_) => format!("Checking the history of {}", input.device),
            None => format!("Checking {}", input.device),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let plugins = &work.account.hub.plugins;
        let device = house::named(&plugins.devices().await?, &input.device)?;
        if device.details.inside.is_none() {
            return Err(Failure(format!("All that is known about {} is in house_devices", device.name)));
        }
        let zone = clock::zone(&work.account.time_zone().await?);
        let Some(over) = input.history else {
            return Ok(everything(&device, &plugins.inside(device.id).await?, &zone).into());
        };
        let key = over.value.or(device.details.graph.clone()).ok_or_else(|| Failure("Say which value".into()))?;
        let read = |text: &str| clock::read(text, &zone).map_err(Failure);
        let from = read(&over.from)?;
        let to = over.to.as_deref().map(read).transpose()?.unwrap_or_else(Timestamp::now).min(Timestamp::now());
        if to <= from {
            return Err(Failure("The time has to begin before it ends, and before now".into()));
        }
        let columns = over.pieces.unwrap_or(24).clamp(1, 200);
        let graph = plugins.graph(device.id, AskGraph { key: key.clone(), from, to, columns }).await?;
        if graph.last.is_none() {
            return Err(Failure(format!("Nothing was recorded for {key}. Look at the device to see its values")));
        }
        Ok(history(&graph, from, to, &zone).into())
    }
}

/// Such as `2026-12-24 08:00:12`.
pub fn at(moment: Timestamp, zone: &TimeZone) -> String {
    moment.to_zoned_datetime(zone.clone()).strftime("%Y-%m-%d %H:%M:%S").to_string()
}

fn with_unit(value: &Value, unit: Option<&str>) -> String {
    let text = match value {
        Value::Null => return "unknown".into(),
        Value::String(text) => text.clone(),
        value => value.to_string(),
    };
    unit.map_or_else(|| text.clone(), |unit| format!("{text} {unit}"))
}

fn everything(device: &Device, inside: &Inside, zone: &TimeZone) -> String {
    let contact = &inside.contact;
    let state = match contact.state {
        _ if !device.is_direct() && !device.reachable => "offline",
        ContactState::Connected => "connected",
        ContactState::Connecting => "connecting",
        ContactState::Silent => "offline, it is in the network but doesn't answer",
        ContactState::Missing => "offline, it is not in the network. It may have no power or be too far away",
    };
    let mut lines = vec![
        format!("{} (id {})", device.name, device.id),
        format!("Connection: {state}, since {}", at(contact.since, zone)),
    ];
    lines.extend(contact.heard.map(|heard| format!("Last heard: {}", at(heard, zone))));
    lines.extend((contact.failed > 0).then(|| format!("Failed tries since then: {}", contact.failed)));
    lines.extend(contact.problem.as_ref().map(|problem| format!("Last problem: {problem}")));
    lines.extend(contact.way.iter().chain(&inside.about).map(|fact| format!("{}: {}", fact.name, fact.value)));
    lines.extend(inside.firmware.as_ref().map(|firmware| software(firmware, zone)));
    lines.extend(super::house::coming(device, zone));
    lines.extend(device.details.pace.as_ref().map(warming));
    if contact.state != ContactState::Connected {
        lines.push("The values below are the last ones that it said.".into());
    }
    lines.push(format!("\nValues, now {}: key | part, group and name | value | since", at(Timestamp::now(), zone)));
    lines.extend(inside.values.iter().map(|value| {
        let side =
            value.sides.as_ref().zip(value.value.as_bool()).map(|(sides, is_so)| sides[usize::from(is_so)].clone());
        let says = side.unwrap_or_else(|| with_unit(&value.value, value.unit.as_deref()));
        let since = at(value.at, zone);
        format!("{} | {}, {}, {} | {says} | {since}", value.key, value.part, value.group, value.name)
    }));
    if !inside.happened.is_empty() {
        lines.push("\nWhat happened last: key | when | what".into());
        lines.extend(inside.happened.iter().map(|one| {
            let more = if one.value.is_null() { String::new() } else { format!(" {}", one.value) };
            format!("{} | {} | {}{more}", one.key, at(one.at, zone), one.name)
        }));
    }
    lines.join("\n")
}

/// How fast the room gets warm, and why it may not get as warm as somebody wants.
fn warming(pace: &Pace) -> String {
    let (way, end) = if pace.work == "cool" { ("colder", "coldest") } else { ("warmer", "warmest") };
    let how = if pace.is_learned { "learned from its history" } else { "assumed until it's learned" };
    let most = pace.most.map(|most| format!(", {most:.1}° at the {end} in this weather")).unwrap_or_default();
    format!("The room gets {:.1}° {way} per hour ({how}){most}", pace.per_hour)
}

/// Which software it has, and whether there is newer software from its maker.
fn software(firmware: &Firmware, zone: &TimeZone) -> String {
    let checked = firmware.checked.map(|checked| format!(", checked {}", at(checked, zone))).unwrap_or_default();
    let newer = match (&firmware.new, firmware.checked) {
        (Some(new), _) => {
            format!("version {} is available, an adult can install it on the page of the device", new.version)
        }
        (None, Some(_)) => "no newer version".into(),
        (None, None) => "not known yet whether there is a newer version".into(),
    };
    let going = firmware.updating.as_ref().map(|going| match (going.stage, &going.problem) {
        (UpdateStage::Failed, Some(problem)) => format!(". The last update failed: {problem}"),
        (UpdateStage::Failed, None) => ". The last update failed".into(),
        (_, _) => format!(". It is being updated since {}", at(going.since, zone)),
    });
    format!("Software: {}, {newer}{checked}{}", firmware.version, going.unwrap_or_default())
}

fn history(graph: &Graph, from: Timestamp, to: Timestamp, zone: &TimeZone) -> String {
    let unit = graph.unit.as_deref();
    let mut lines = vec![format!("{}, {} to {}", graph.name, at(from, zone), at(to, zone))];
    if matches!(graph.shows, GraphKind::Words | GraphKind::Events) && !graph.moments.is_empty() {
        lines.push("when | what".into());
        lines.extend(graph.moments.iter().map(|moment| {
            let says = if moment.is_gone { "offline".to_owned() } else { with_unit(&moment.value, unit) };
            format!("{} | {says}", at(moment.at, zone))
        }));
        return lines.join("\n");
    }
    let is_share = graph.shows == GraphKind::YesOrNo;
    lines.push(match graph.shows {
        GraphKind::YesOrNo => {
            let yes = graph.sides.as_ref().map_or("yes", |[_, yes]| yes);
            format!("from | share of the time with {yes} | how often it was said")
        }
        GraphKind::Numbers => format!("from | lowest | highest | average, in {} | values", unit.unwrap_or("numbers")),
        GraphKind::Words | GraphKind::Events => "from | how often".into(),
    });
    let piece = to.duration_since(from).as_millis() / graph.columns.len().max(1) as i128;
    let round = |number: f64| (number * 100.).round() / 100.;
    lines.extend(graph.columns.iter().enumerate().map(|(index, column)| {
        let begins = from + SignedDuration::from_millis((piece * index as i128) as i64);
        let says = match column.numbers {
            None if graph.shows == GraphKind::Events => String::new(),
            None => "nothing known | ".to_owned(),
            Some([.., share]) if is_share => format!("{}% | ", round(share * 100.)),
            Some([low, high, average]) => format!("{} | {} | {} | ", round(low), round(high), round(average)),
        };
        format!("{} | {says}{}", at(begins, zone), column.count)
    }));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::{Contact, GraphColumn, GraphMoment, NewFirmware, OWN, ValueNow};
    use serde_json::json;

    use super::*;

    #[test]
    fn it_says_what_is_wrong_and_what_was() {
        let oslo = clock::zone("Europe/Oslo");
        let then: Timestamp = "2026-12-24T07:00:00Z".parse().unwrap();
        let device = serde_json::from_value(json!({
            "id": uuid::Uuid::nil(), "plugin": OWN, "name": "Heater", "kind": "switch", "reachable": false,
            "changed_at": then,
        }));
        let contact = Contact {
            state: ContactState::Silent,
            since: then,
            heard: Some(then),
            failed: 3,
            problem: Some("The device doesn't answer".into()),
            way: vec![],
        };
        let value = ValueNow {
            key: "1/144/8".into(),
            part: 1,
            group: "Electrical power measurement".into(),
            name: "Active power".into(),
            value: json!(1200.5),
            unit: Some("W".into()),
            at: then,
            is_technical: false,
            sides: None,
        };
        let firmware = Firmware {
            version: "1.2".into(),
            new: Some(NewFirmware { version: "1.3".into(), ..NewFirmware::default() }),
            checked: Some(then),
            updating: None,
        };
        let inside = Inside {
            name: "Heater".into(),
            about: vec![],
            contact,
            values: vec![value],
            happened: vec![],
            firmware: Some(firmware),
        };
        let said = everything(&device.unwrap(), &inside, &oslo);
        assert!(
            said.contains("offline, it is in the network") && said.contains("Failed tries since then: 3"),
            "{said}"
        );
        let line = "1/144/8 | 1, Electrical power measurement, Active power | 1200.5 W | 2026-12-24 08:00:00";
        assert!(said.contains(line), "{said}");
        assert!(said.contains("Software: 1.2, version 1.3 is available"), "{said}");

        let columns = vec![GraphColumn { numbers: Some([20., 21.456, 20.5]), count: 4 }, GraphColumn::default()];
        let graph = Graph { name: "Temperature".into(), unit: Some("°C".into()), columns, ..Graph::default() };
        let said = history(&graph, then, then + SignedDuration::from_hours(2), &oslo);
        assert!(said.contains("2026-12-24 08:00:00 | 20 | 21.46 | 20.5 | 4"), "{said}");
        assert!(said.ends_with("2026-12-24 09:00:00 | nothing known | 0"), "{said}");
        let moments = vec![GraphMoment { at: then, value: json!("Heating"), is_gone: false }];
        let graph = Graph { shows: GraphKind::Words, moments, ..Graph::default() };
        assert!(history(&graph, then, then + SignedDuration::from_hours(2), &oslo).ends_with("08:00:00 | Heating"));
    }
}
