//! Every value of a device with its name and unit, for people who look for a fault, for the assistant and for the history.

use hub_history::{Kind as Lasts, Reading, Series};
use hub_matter::{Attribute, Clock, Happened as Event, Priority, Said, Value};
use hub_matter_standard::{Field, Kind, Meaning, Parts, Standard, Unit, words};
use hub_protocol::house::{Fact, Happened, ValueNow};
use jiff::Timestamp;
use serde_json::{Map, Value as Json};

use super::{FIRST_GLOBAL, Values, cluster, face};
use crate::home::capitalized;

/// Who may do what with the device, and its keys. It has no meaning for anybody but controllers.
const NOT_KEPT: [u32; 3] = [cluster::ACCESS, cluster::CREDENTIALS, cluster::GROUP_KEYS];

/// How far closed a blind is, with its name. People say how far open it is, and so do the other values of the hub.
const CLOSED: [(u32, &str); 6] = [
    (8, "Position, rounded"),
    (9, "Tilt, rounded"),
    (0xB, "Target position"),
    (0xC, "Target tilt"),
    (0xE, "Position"),
    (0xF, "Tilt"),
];

fn closed(at: Attribute) -> Option<&'static str> {
    let known = CLOSED.iter().find(|(attribute, _)| (at.cluster, at.attribute) == (cluster::COVER, *attribute));
    known.map(|(_, name)| *name)
}

/// How long it's still on or off. Some devices say that ten times a second, and nobody looks at it later.
const COUNTS_DOWN: [(u32, u32); 2] = [(cluster::ON_OFF, 0x4001), (cluster::ON_OFF, 0x4002)];

/// The frequency of the mains.
const FREQUENCY: (u32, u32) = (cluster::POWER, 0xE);

fn field(at: Attribute) -> Option<&'static Field> {
    Standard::get().cluster(at.cluster)?.attribute(at.attribute)
}

fn kind(at: Attribute) -> &'static Kind {
    field(at).map_or(&Kind::Anything, |field| &field.kind)
}

fn read(at: Attribute, value: &Value) -> Meaning {
    let meaning = Meaning::read(kind(at), value);
    match meaning {
        // The standard wants thousandths here, and some makers send 50 for 50 Hz. No mains has 0.05 Hz.
        Meaning::Measured(number, unit) if (at.cluster, at.attribute) == FREQUENCY && number.abs() < 1. => {
            Meaning::Measured(number * 1000., unit)
        }
        Meaning::Measured(number, unit) if closed(at).is_some() => Meaning::Measured(100. - number, unit),
        meaning => meaning,
    }
}

/// What people call what most homes have. The standard's own words are for those who build devices.
const PLAIN: [(u32, u32, &str); 35] = [
    (cluster::ON_OFF, 0, "On"),
    (0x08, 0, "Level"),
    (0x300, 7, "Color temperature"),
    (0x300, 0x400B, "Coolest white"),
    (0x300, 0x400C, "Warmest white"),
    (0x2F, 0x0B, "Battery voltage"),
    (0x2F, 0x0C, "Battery level"),
    (0x2F, 0x0E, "Battery condition"),
    (0x2F, 0x0F, "Battery must be replaced"),
    (0x90, 4, "Voltage"),
    (0x90, 5, "Current"),
    (0x90, 8, "Power"),
    (0x91, 1, "Energy used"),
    (0x91, 2, "Energy returned"),
    (0x91, 3, "Energy used lately"),
    (0x91, 4, "Energy returned lately"),
    (0x201, 0, "Temperature"),
    (0x201, 1, "Outdoor temperature"),
    (0x201, 0x11, "Target for cooling"),
    (0x201, 0x12, "Target for heating"),
    (0x201, 0x1C, "Mode"),
    (0x201, 0x29, "Running"),
    (0x400, 0, "Light level"),
    (0x402, 0, "Temperature"),
    (0x403, 0, "Air pressure"),
    (0x404, 0, "Flow"),
    (0x405, 0, "Humidity"),
    (0x406, 0, "Occupancy"),
    (cluster::YES_OR_NO, 0, "State"),
    (0x5B, 0, "Air quality"),
    (0x5C, 1, "Smoke"),
    (0x5C, 2, "Carbon monoxide"),
    (0x5C, 3, "Battery warning"),
    (0x101, 0, "Lock"),
    (cluster::WIFI, 4, "Signal strength"),
];

/// The same for what values belong to.
const PLAIN_GROUPS: [(u32, &str); 16] = [
    (cluster::ON_OFF, "On and off"),
    (0x08, "Level"),
    (0x300, "Color"),
    (0x2F, "Power source"),
    (0x90, "Electricity"),
    (0x91, "Energy"),
    (0x400, "Light"),
    (0x402, "Temperature"),
    (0x403, "Air pressure"),
    (0x404, "Flow"),
    (0x405, "Humidity"),
    (0x406, "Occupancy"),
    (cluster::YES_OR_NO, "Sensor"),
    (cluster::THREAD, "Thread"),
    (cluster::WIFI, "Wi-Fi"),
    (cluster::ETHERNET, "Ethernet"),
];

fn group(cluster: u32) -> String {
    if let Some((_, plain)) = PLAIN_GROUPS.iter().find(|(id, _)| *id == cluster) {
        return (*plain).to_owned();
    }
    let known = Standard::get().cluster(cluster);
    known.map_or_else(|| format!("Cluster 0x{cluster:04X}"), |cluster| words(&cluster.name))
}

/// Such as `On and off` and `On time`. What the standard doesn't know keeps its number.
fn label(at: Attribute) -> (String, String) {
    if let Some((.., plain)) =
        PLAIN.iter().find(|(cluster, attribute, _)| (*cluster, *attribute) == (at.cluster, at.attribute))
    {
        return (group(at.cluster), (*plain).to_owned());
    }
    let name = || field(at).map_or_else(|| format!("Attribute 0x{:04X}", at.attribute), |field| words(&field.name));
    (group(at.cluster), closed(at).map_or_else(name, str::to_owned))
}

pub(super) fn key(at: Attribute) -> String {
    format!("{}/{}/{}", at.endpoint, at.cluster, at.attribute)
}

fn unit(kind: &Kind) -> Option<Unit> {
    if let Kind::Measured(unit, _) = kind { Some(*unit) } else { None }
}

/// How people write it. A share has no unit.
fn symbol(unit: Unit) -> Option<String> {
    Some(unit.symbol().to_owned()).filter(|symbol| !symbol.is_empty())
}

/// It is there to run the device or the network. A battery is something that people want to know of.
fn is_technical(at: Attribute) -> bool {
    let is_utility = Standard::get().cluster(at.cluster).is_none_or(|cluster| cluster.is_utility);
    let is_fixed = field(at).is_some_and(|field| field.is_fixed);
    let is_rounded = at.cluster == cluster::COVER && matches!(at.attribute, 8 | 9);
    is_fixed || is_rounded || is_utility && at.cluster != cluster::POWER_SOURCE
}

/// Whether anybody wants to see it.
fn is_shown(at: Attribute) -> bool {
    at.attribute < FIRST_GLOBAL && !NOT_KEPT.contains(&at.cluster)
}

/// A value for the history. Its numbers have a unit of their own, see [`series`].
fn reading(meaning: &Meaning) -> Reading {
    match meaning {
        Meaning::Nothing => Reading::Nothing,
        Meaning::YesOrNo(value) => Reading::YesOrNo(*value),
        Meaning::Whole(value) => i64::try_from(*value).map_or(Reading::Number(*value as f64), Reading::Whole),
        Meaning::Number(value) | Meaning::Measured(value, _) => Reading::Number(*value),
        Meaning::Text(_) | Meaning::Bytes(_) | Meaning::Time(_) | Meaning::Choice(..) => match json(meaning) {
            Json::String(text) => Reading::Text(text.into()),
            other => Reading::Text(other.to_string().into()),
        },
        Meaning::Flags(_) | Meaning::Parts(_) | Meaning::List(_) => Reading::Parts(json(meaning).to_string().into()),
    }
}

/// With names instead of numbers, for people and for the assistant.
fn json(meaning: &Meaning) -> Json {
    match meaning {
        Meaning::Nothing => Json::Null,
        Meaning::YesOrNo(value) => (*value).into(),
        Meaning::Whole(value) => i64::try_from(*value).map_or_else(|_| value.to_string().into(), Json::from),
        Meaning::Number(value) | Meaning::Measured(value, _) => (*value).into(),
        Meaning::Text(value) => value.trim().into(),
        Meaning::Bytes(value) => value.iter().map(|byte| format!("{byte:02x}")).collect::<String>().into(),
        Meaning::Time(value) => match Timestamp::try_from(*value) {
            Ok(at) => at.to_string().into(),
            Err(_) => Json::Null,
        },
        Meaning::Choice(_, Some(name)) => words(name).into(),
        Meaning::Choice(number, None) => format!("Number {number}").into(),
        Meaning::Flags(flags) => flags.iter().map(|flag| Json::from(words(flag))).collect(),
        Meaning::Parts(parts) => {
            parts.iter().map(|(name, value)| (words(name), json(value))).collect::<Map<_, _>>().into()
        }
        Meaning::List(items) => items.iter().map(json).collect(),
    }
}

/// The values that one attribute stands for: itself, or each field of it if it has fields. How much energy went through a
/// plug comes with the time at which that was so, and nobody could make a graph of both together.
fn pieces(at: Attribute, value: &Value) -> Vec<(String, Option<String>, Option<Unit>, Meaning)> {
    let known = match kind(at) {
        Kind::OneOf(name) => match Standard::get().parts(name) {
            Some(Parts::Fields(fields)) => Some(fields),
            _ => None,
        },
        _ => None,
    };
    match (known, value) {
        (Some(known), Value::Struct(fields)) => {
            let piece = |(number, value): &(u8, Value)| {
                let field = known.iter().find(|field| field.id == u32::from(*number));
                let kind = field.map_or(&Kind::Anything, |field| &field.kind);
                let name = field.map_or_else(|| format!("Field {number}"), |field| words(&field.name));
                (format!("{}.{number}", key(at)), Some(name), unit(kind), Meaning::read(kind, value))
            };
            fields.iter().map(piece).collect()
        }
        // It has fields, and there is nothing in it right now.
        (Some(_), Value::Null) => Vec::new(),
        _ => vec![(key(at), None, unit(kind(at)), read(at, value))],
    }
}

/// The history that a value belongs to. The unit is a part of it, so that °C and °F never end up in the same graph.
fn series(device: &str, key: String, unit: Option<Unit>, lasts: Lasts) -> Series {
    let unit = unit.and_then(|unit| match serde_json::to_value(unit) {
        Ok(Json::String(name)) => Some(name),
        _ => None,
    });
    Series { device: device.into(), name: key, unit, kind: lasts }
}

/// What goes into the history when a device says something.
pub fn readings(device: &str, said: &Said) -> Vec<(Series, Reading)> {
    let at = said.attribute;
    if !is_shown(at) || COUNTS_DOWN.contains(&(at.cluster, at.attribute)) {
        return Vec::new();
    }
    // The version of a device is the same when it comes back, and its temperature isn't.
    let lasts = if is_technical(at) { Lasts::Stays } else { Lasts::Holds };
    let pieces = pieces(at, &said.value).into_iter();
    pieces.map(|(key, _, unit, meaning)| (series(device, key, unit, lasts), reading(&meaning))).collect()
}

/// The way back: what a device had said when this went into its history. `like` is something else that it said there. None
/// if nobody can tell any more, such as for all that has several parts.
pub fn unread(at: Attribute, reading: &Reading, like: &Value) -> Option<Value> {
    let whole = |number: i64| match like {
        Value::Int(_) => Value::Int(number),
        _ => u64::try_from(number).map_or(Value::Int(number), Value::Uint),
    };
    Some(match reading {
        Reading::Silence => return None,
        Reading::Nothing => Value::Null,
        Reading::YesOrNo(value) => Value::Bool(*value),
        Reading::Whole(number) => whole(*number),
        Reading::Number(number) => match like {
            Value::Single(_) => Value::Single(*number as f32),
            Value::Double(_) => Value::Double(*number),
            // Such as hundredths of a degree.
            _ => match kind(at) {
                Kind::Measured(_, scale) => {
                    whole(scale.write(if closed(at).is_some() { 100. - number } else { *number }) as i64)
                }
                _ => whole(*number as i64),
            },
        },
        Reading::Text(text) => {
            if let Kind::Time(since) = kind(at) {
                return since.count(text.parse::<Timestamp>().ok()?.try_into().ok()?).map(Value::Uint);
            }
            let is_it = |number: &u64| matches!(read(at, &Value::Uint(*number)), Meaning::Choice(_, Some(name)) if words(&name) == **text);
            match (0..=u64::from(u8::MAX)).find(is_it) {
                Some(number) => whole(number as i64),
                None if matches!(like, Value::Text(_)) => Value::Text(text.to_string()),
                // A choice that the standard doesn't have.
                None => whole(text.strip_prefix("Number ")?.parse().ok()?),
            }
        }
        Reading::Parts(parts) => {
            let flags: Vec<String> = serde_json::from_str(parts).ok()?;
            let bit_of = |flag: &str| {
                let is_it = |bit: &u32| match read(at, &Value::Uint(1 << bit)) {
                    Meaning::Flags(names) => names.iter().any(|name| words(name) == flag),
                    _ => false,
                };
                (0..64).find(is_it)
            };
            // Some have room for a number, and are called `Zone 3`.
            let number_in = |flag: &str| {
                let (name, number) = flag.rsplit_once(' ')?;
                Some(number.parse::<u64>().ok()? << bit_of(&format!("{name} 1"))?)
            };
            let set = |flag: &String| bit_of(flag).map(|bit| 1 << bit).or_else(|| number_in(flag));
            Value::Uint(flags.iter().map(set).sum::<Option<u64>>()?)
        }
    })
}

/// Whether the value of one attribute is one series of the history, and says something about the home.
pub fn is_told(at: Attribute, value: &Value) -> bool {
    is_shown(at) && !is_technical(at) && matches!(pieces(at, value).as_slice(), [(key, ..)] if !key.contains('.'))
}

/// What another system has written down about a value.
pub enum Foreign {
    YesOrNo(bool),
    /// With its unit, if it has one.
    Number(f64, Option<String>),
}

/// Where that belongs in the history, if it's clear what it means. Something that has a unit here needs one there.
pub fn recorded(device: &str, at: Attribute, value: &Foreign) -> Option<(Series, Reading)> {
    let (key, kind) = match kind(at) {
        // How much energy it was comes with the time at which it was so, and only the first is worth a graph.
        Kind::OneOf(name) => {
            let Some(Parts::Fields(fields)) = Standard::get().parts(name) else { return None };
            let field = fields.iter().find(|field| matches!(field.kind, Kind::Measured(..)))?;
            (format!("{}.{}", key(at), field.id), &field.kind)
        }
        kind => (key(at), kind),
    };
    let reading = match (kind, value) {
        (Kind::YesOrNo, Foreign::YesOrNo(value)) => Reading::YesOrNo(*value),
        (Kind::Measured(unit, _), Foreign::Number(number, Some(written))) => {
            Reading::Number(unit.read(*number, written)?)
        }
        _ => return None,
    };
    let lasts = if is_technical(at) { Lasts::Stays } else { Lasts::Holds };
    Some((series(device, key, unit(kind), lasts), reading))
}

/// All that a device says about itself and the house, by part and with names.
pub fn values(values: &Values) -> Vec<ValueNow> {
    let mut all = Vec::with_capacity(values.0.len());
    for (at, (value, since)) in values.0.iter().filter(|(at, _)| is_shown(**at)) {
        let (group, name) = match (at.cluster, at.attribute) {
            (cluster::LEVEL, 0) if face::is_light(values, at.endpoint) => ("Brightness".into(), "Brightness".into()),
            _ => label(*at),
        };
        for (key, piece, unit, meaning) in pieces(*at, value) {
            all.push(ValueNow {
                key,
                part: at.endpoint,
                group: group.clone(),
                name: match piece {
                    // How much energy it was is the point of it.
                    Some(piece) if piece == "Energy" => name.clone(),
                    Some(piece) => format!("{name}: {}", piece.to_lowercase()),
                    None => name.clone(),
                },
                value: json(&meaning),
                unit: unit.and_then(symbol),
                at: *since,
                is_technical: is_technical(*at),
                sides: sides(values, *at),
            });
        }
    }
    all
}

/// What people call no and yes at a sensor that only knows those two.
fn sides(values: &Values, at: Attribute) -> Option<[String; 2]> {
    let is_one = (at.cluster, at.attribute) == (cluster::YES_OR_NO, 0);
    is_one.then(|| face::two_sides(&values.types(at.endpoint)).1.map(capitalized))
}

/// Something that happened, with its name and all that is known about it, and how it goes into the history.
pub fn happened(device: &str, event: &Event, at: Timestamp) -> (Series, Happened) {
    let known = Standard::get().cluster(event.cluster).and_then(|cluster| cluster.event(event.event));
    let name = known.map_or_else(|| format!("Event 0x{:02X}", event.event), |event| words(&event.name));
    let value = json(&Meaning::of_fields(known.map_or(&[], |event| &event.fields), &event.fields));
    let key = format!("{}/{}/event {}", event.endpoint, event.cluster, event.event);
    let series = series(device, key.clone(), None, Lasts::Happens);
    (series, Happened { key, part: event.endpoint, group: group(event.cluster), name, value, at })
}

/// The way back: what happened, as far as whole numbers say it. The name is that of its series.
pub fn happened_then(name: &str, value: &Json) -> Option<Event> {
    let (place, event) = name.rsplit_once("/event ")?;
    let (endpoint, cluster) = place.split_once('/')?;
    let (endpoint, cluster, event) = (endpoint.parse().ok()?, cluster.parse().ok()?, event.parse().ok()?);
    let known = Standard::get().cluster(cluster).and_then(|cluster| cluster.event(event));
    let fields = known.map_or(&[][..], |event| &event.fields).iter();
    let fields = fields.filter_map(|field| {
        Some((u8::try_from(field.id).ok()?, Value::Uint(value.get(words(&field.name))?.as_u64()?)))
    });
    let fields = Value::Struct(fields.collect());
    Some(Event { endpoint, cluster, event, number: 0, priority: Priority::Info, at: Clock::Time(0), fields })
}

/// Who made it, and what it is.
pub fn about(values: &Values) -> Vec<Fact> {
    let text = |attribute| values.text(0, cluster::INFORMATION, attribute);
    let known = [
        ("Manufacturer", text(1)),
        ("Model", text(3)),
        ("Part number", text(0xC)),
        ("Serial number", text(0xF)),
        ("Firmware version", text(0xA)),
        ("Hardware version", text(8)),
        ("Product page", text(0xD)),
    ];
    let mut facts: Vec<Fact> = known.into_iter().filter_map(|(name, value)| Some(Fact::new(name, value?))).collect();
    let types = values.endpoints().into_iter().flat_map(|endpoint| values.types(endpoint));
    let types = types.filter_map(|kind| Standard::get().device_type(kind)).filter(|kind| !kind.is_utility);
    let mut types: Vec<String> = types.map(|kind| words(&kind.name)).collect();
    types.dedup();
    if !types.is_empty() {
        facts.insert(0, Fact::new("Type", types.join(", ")));
    }
    facts
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ENERGY: u32 = 0x91;

    fn said(cluster: u32, attribute: u32, value: Value) -> Said {
        Said { attribute: Attribute { endpoint: 1, cluster, attribute }, value }
    }

    #[test]
    fn yes_has_the_word_for_what_the_sensor_is_about() {
        let of = |kind: u64| {
            let types = Value::List(vec![Value::Struct(vec![(0, Value::Uint(kind)), (1, Value::Uint(1))])]);
            let said = [(1, cluster::DESCRIPTOR, 0, types), (1, cluster::YES_OR_NO, 0, Value::Bool(true))];
            let shown = values(&Values::of(&said)).into_iter().find(|value| value.key == "1/69/0").unwrap();
            shown.sides.map(|[_, yes]| yes)
        };
        assert_eq!((of(0x15).as_deref(), of(0x43).as_deref()), (Some("Closed"), Some("Wet")));
    }

    #[test]
    fn energy_is_a_number_of_its_own() {
        // As a plug says it: 1.234 kWh until a certain time.
        let energy = Value::Struct(vec![(0, Value::Int(1_234_000)), (4, Value::Uint(5000))]);
        let said = said(ENERGY, 1, energy);
        let all = readings("plug", &said);
        assert_eq!(all[0].0.name, "1/145/1.0");
        assert_eq!((all[0].0.unit.as_deref(), &all[0].1), (Some("kilowatt_hour"), &Reading::Number(1.234)));
        let shown = values(&Values::of(&[(1, ENERGY, 1, said.value)]));
        assert_eq!(shown[0].name, "Energy used");
        assert_eq!((&shown[0].value, shown[0].unit.as_deref()), (&json!(1.234), Some("kWh")));
    }

    #[test]
    fn only_lamps_have_a_brightness() {
        let level = |kind| {
            let types = Value::List(vec![Value::Struct(vec![(0, Value::Uint(kind))])]);
            let shown = values(&Values::of(&[(1, 0x1D, 0, types), (1, cluster::LEVEL, 0, Value::Uint(127))]));
            shown.into_iter().find(|value| value.key == "1/8/0").unwrap().name
        };
        assert_eq!((level(0x101), level(0x303)), ("Brightness".into(), "Level".into()));
    }

    #[test]
    fn a_wrong_frequency_is_put_right() {
        let of = |value| readings("plug", &said(cluster::POWER, 0xE, Value::Int(value))).remove(0).1;
        assert_eq!((of(50), of(49_980)), (Reading::Number(50.), Reading::Number(49.98)));
    }

    #[test]
    fn who_may_control_it_is_never_shown() {
        for cluster in NOT_KEPT {
            assert!(readings("lock", &said(cluster, 0, Value::Uint(1))).is_empty());
            assert!(values(&Values::of(&[(0, cluster, 0, Value::Uint(1))])).is_empty());
        }
    }

    #[test]
    fn what_nobody_knows_keeps_its_numbers() {
        let shown = values(&Values::of(&[(1, 0xFFF1_FC00, 7, Value::Text("new".into()))]));
        assert_eq!((shown[0].group.as_str(), shown[0].name.as_str()), ("Cluster 0xFFF1FC00", "Attribute 0x0007"));
        assert_eq!(shown[0].value, json!("new"));
    }

    /// Rules are tried with what the history has. So nothing of what they look at may get lost on the way there.
    #[test]
    fn a_reading_becomes_the_value_that_it_was() {
        let tried = [0, 1, 2, 3, 5, 50, 254, 2150, 49_980]
            .map(Value::Uint)
            .into_iter()
            .chain([-550, 0, 230_000].map(Value::Int))
            .chain([
                Value::Null,
                Value::Bool(true),
                Value::Bool(false),
                Value::Single(21.5),
                Value::Double(0.25),
                Value::Text("Lamp".into()),
            ]);
        let tried: Vec<Value> = tried.collect();
        let ids = || (0..0x100).chain(0x4000..0x4020);
        let all =
            (0..0x600).flat_map(|cluster| ids().map(move |attribute| Attribute { endpoint: 1, cluster, attribute }));
        let (mut count, mut lost) = (0, Vec::new());
        for at in all.filter(|at| field(*at).is_some()) {
            // No device says -550 for a choice, or half a one.
            let is_likely = |value: &&Value| match value {
                Value::Single(_) | Value::Double(_) => matches!(kind(at), Kind::Number),
                Value::Int(_) => matches!(kind(at), Kind::Whole | Kind::Measured(..)),
                Value::Text(_) => matches!(kind(at), Kind::Text),
                _ => true,
            };
            for value in tried.iter().filter(is_likely).filter(|value| is_told(at, value)) {
                let of = |value: &Value| {
                    readings("one", &Said { attribute: at, value: value.clone() }).pop().map(|(_, reading)| reading)
                };
                let Some(reading) = of(value) else { continue };
                count += 1;
                if unread(at, &reading, value).and_then(|value| of(&value)) != Some(reading) {
                    lost.push((at, value));
                }
            }
        }
        assert!(count > 1000, "{count}");
        assert!(lost.is_empty(), "{} of {count}: {:?}", lost.len(), &lost[..lost.len().min(20)]);
    }
}
