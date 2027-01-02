//! What the hub shows of a device: one row for each part that people use or look at, in the words that all devices of the
//! hub share, wherever they come from. Everything else that the device says is in [`values`](super::values()).

use hub_house_line::Row;
use hub_matter::{Attribute, Value};
use hub_matter_standard::{Parts, Standard, split, words};
use hub_protocol::house::{DeviceDetails, DeviceKind};

use super::{
    Values, cluster,
    color::{hex_of_hue, hex_of_xy},
    values::key,
};

/// One part of a device, before it has a name.
struct Face {
    endpoint: u16,
    row: Row,
}

/// All parts of a device that people use or look at. `device` is its id, which never changes.
pub fn rows(device: uuid::Uuid, name: &str, values: &Values, is_connected: bool) -> Vec<Row> {
    let mut faces: Vec<Face> = values.endpoints().into_iter().flat_map(|endpoint| faces(values, endpoint)).collect();
    if faces.is_empty() {
        // Nobody knows yet what it is, and it's there all the same.
        faces.push(Face { endpoint: 0, row: Row { key: "0".into(), ..Row::default() } });
    }
    let names = names(name, values, &faces);
    let rows = faces.into_iter().zip(names).map(|(Face { endpoint, mut row }, name)| {
        let bridged = values.bridged(endpoint);
        // A bridge says about each device behind it whether it's there.
        let is_there = bridged.and_then(|above| values.yes(above, cluster::BRIDGED, 0x11)).unwrap_or(true);
        row.reachable = is_connected && is_there;
        row.key = format!("{device}/{}", row.key);
        row.name = name;
        row.details.battery = battery(values, bridged, endpoint);
        row.details.power = power(values, endpoint);
        row.details.inside = Some(device);
        row
    });
    rows.collect()
}

/// What each part is called. One that is alone has the name of the device.
fn names(name: &str, values: &Values, faces: &[Face]) -> Vec<String> {
    let base = |face: &Face| -> String {
        let bridged = values.bridged(face.endpoint);
        let own = bridged.and_then(|above| values.text(above, cluster::BRIDGED, 5));
        own.unwrap_or(name).to_owned()
    };
    let bases: Vec<String> = faces.iter().map(base).collect();
    let what = |face: &Face| face.row.what.as_deref().map(|what| what.replace('_', " "));
    let mut names = Vec::with_capacity(faces.len());
    for (face, base) in faces.iter().zip(&bases) {
        let others = || faces.iter().zip(&bases).filter(|(_, other)| *other == base).map(|(other, _)| other);
        if others().count() == 1 {
            names.push(base.clone());
            continue;
        }
        let is_only = |said: &Option<String>, of: &dyn Fn(&Face) -> Option<String>| {
            said.is_some() && others().filter(|other| of(other) == *said).count() == 1
        };
        // The first of them that no other part has says enough: a button that is “top”, “on” and “up” is the top one.
        let labels = |face: &Face| labels(values, face.endpoint);
        let is_enough = |label: &String| others().filter(|other| labels(other).contains(label)).count() == 1;
        let all_labels = |face: &Face| Some(labels(face).join(" ")).filter(|all| !all.is_empty());
        let label = labels(face).into_iter().find(is_enough);
        let label = label.or_else(|| all_labels(face).filter(|all| is_only(&Some(all.clone()), &all_labels)));
        let what_it_is = what(face);
        let is_button = face.row.what.as_deref() == Some("button");
        let more = if let Some(label) = label {
            let needs_noun = is_button && !label.to_lowercase().contains("button");
            Some(if needs_noun { format!("{label} button") } else { label })
        } else if is_only(&what_it_is, &what) {
            what_it_is
        } else {
            // Two of a kind: they are counted, as people would do it.
            let place = others().position(|other| other.row.key == face.row.key).unwrap_or_default();
            Some(if is_button { format!("button {}", place + 1) } else { (place + 1).to_string() })
        };
        names.push(format!("{base} {}", more.unwrap_or_default().to_lowercase()));
    }
    names
}

/// What a part says it is for, such as `Left`. Where it is comes first, because people see that.
fn labels(values: &Values, endpoint: u16) -> Vec<String> {
    /// `Left`, `Right`, `Top`, `Bottom` and `Middle`.
    const POSITION: (i64, std::ops::Range<i64>) = (8, 0..5);
    let is_position = |tag: &&Value| {
        let number = |at| tag.field(at).and_then(Value::as_int);
        number(1) == Some(POSITION.0) && number(2).is_some_and(|tag| POSITION.1.contains(&tag))
    };
    let tag = |tag: &Value| {
        let own = tag.field(3).and_then(Value::as_text).map(str::trim).filter(|own| !own.is_empty());
        if let Some(own) = own {
            return Some(own.to_owned());
        }
        let (space, number) = (tag.field(1)?.as_int()?, tag.field(2)?.as_int()?);
        Some(words(Standard::get().tag(space.try_into().ok()?, number.try_into().ok()?)?))
    };
    let all = values.list(endpoint, cluster::DESCRIPTOR, 4);
    let (places, others): (Vec<&Value>, Vec<&Value>) = all.iter().partition(is_position);
    let tags: Vec<String> = places.into_iter().chain(others).filter_map(tag).collect();
    let label = |label: &Value| label.field(1)?.as_text().map(str::to_owned);
    let labels = [cluster::USER_LABEL, cluster::FIXED_LABEL];
    let labels = || labels.iter().find_map(|cluster| values.list(endpoint, *cluster, 0).iter().find_map(label));
    if tags.is_empty() { labels().into_iter().collect() } else { tags }
}

/// In percent, if it has one. It can say so at the part itself, or for the whole device.
fn battery(values: &Values, bridged: Option<u16>, endpoint: u16) -> Option<f64> {
    let places = [Some(endpoint), bridged, bridged.is_none().then_some(0)].into_iter().flatten();
    places.into_iter().find_map(|at| values.number(at, cluster::POWER_SOURCE, 0xC))
}

/// The part that measures how much power this one takes. A plug can do that in another part than the one that is switched.
fn meter(values: &Values, endpoint: u16) -> Option<u16> {
    let measures = |at: &u16| values.number(*at, cluster::POWER, 8).is_some();
    let is_plug = |at: &u16| values.has(*at, cluster::ON_OFF);
    if measures(&endpoint) {
        return Some(endpoint);
    }
    let endpoints = values.endpoints();
    let is_only_plug = endpoints.iter().filter(|at| is_plug(at)).count() == 1 && is_plug(&endpoint);
    let mut meters = endpoints.into_iter().filter(measures);
    let first = meters.next()?;
    (is_only_plug && meters.next().is_none()).then_some(first)
}

/// The row that tells of what the part `at` measures: the one of this part, or of the part that it measures for. What belongs
/// to nothing that people see is about the first one.
pub fn row_of_meter(device: uuid::Uuid, values: &Values, rows: &[Row], at: u16) -> Option<String> {
    let begin = format!("{device}/");
    let part = |row: &Row| row.key.strip_prefix(&begin)?.split('/').next()?.parse::<u16>().ok();
    let own = rows.iter().find(|row| part(row) == Some(at));
    let measured = || rows.iter().find(|row| part(row).is_some_and(|part| meter(values, part) == Some(at)));
    own.or_else(measured).or(rows.first()).map(|row| row.key.clone())
}

/// In watts.
fn power(values: &Values, endpoint: u16) -> Option<f64> {
    let watts = values.number(meter(values, endpoint)?, cluster::POWER, 8)?;
    Some((watts * 10.).round() / 10.)
}

pub(super) fn is_light(values: &Values, endpoint: u16) -> bool {
    values.types(endpoint).iter().any(|kind| [0x100, 0x101, 0x10C, 0x10D].contains(kind))
        || values.has(endpoint, cluster::COLOR)
}

/// What a sensor is about that only knows yes and no, and what each of them means, no first.
pub(super) fn two_sides(types: &[u32]) -> (&'static str, [&'static str; 2]) {
    match () {
        // Yes means that it touches, so the door is closed.
        () if types.contains(&0x15) => ("door", ["open", "closed"]),
        () if types.contains(&0x43) => ("moisture", ["dry", "wet"]),
        () if types.contains(&0x41) => ("cold", ["normal", "freezing"]),
        () if types.contains(&0x44) => ("precipitation", ["dry", "raining"]),
        () => ("state", ["off", "on"]),
    }
}

/// What a part of a device is. What it does counts more than what it measures on the side: a heater with a thermometer is a
/// heater.
fn faces(values: &Values, endpoint: u16) -> Vec<Face> {
    let types = values.types(endpoint);
    let is_for_people = types.iter().any(|kind| Standard::get().device_type(*kind).is_none_or(|kind| !kind.is_utility));
    if endpoint == 0 || !is_for_people {
        return Vec::new();
    }
    let part = Part { values, endpoint, types };
    let used = part.used();
    let rows = match used {
        Some(row) => vec![Row { key: endpoint.to_string(), ..row }],
        None => part.measured(),
    };
    let rows = if rows.is_empty() { vec![part.unknown()] } else { rows };
    rows.into_iter().map(|row| Face { endpoint, row }).collect()
}

struct Part<'a> {
    values: &'a Values,
    endpoint: u16,
    types: Vec<u32>,
}

fn can(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// From one name in the standard to one word for programs: `SeekingCharger` is `seeking_charger`.
fn word(name: &str) -> String {
    split(name).join("_").to_lowercase()
}

/// The name of a choice in the standard, such as `Running` for 1.
fn choice(kind: &str, number: i64) -> Option<String> {
    match Standard::get().parts(kind)? {
        Parts::Choices(choices) => choices.get(&number.try_into().ok()?).map(|name| word(name)),
        _ => None,
    }
}

impl Part<'_> {
    fn has(&self, cluster: u32) -> bool {
        self.values.has(self.endpoint, cluster)
    }

    fn int(&self, cluster: u32, attribute: u32) -> Option<i64> {
        self.values.int(self.endpoint, cluster, attribute)
    }

    fn number(&self, cluster: u32, attribute: u32) -> Option<f64> {
        self.values.number(self.endpoint, cluster, attribute)
    }

    fn takes(&self, cluster: u32, command: i64) -> bool {
        self.values.takes(self.endpoint, cluster, command)
    }

    fn is_a(&self, kinds: &[u32]) -> bool {
        self.types.iter().any(|kind| kinds.contains(kind))
    }

    /// Something that people use.
    fn used(&self) -> Option<Row> {
        let known: [(u32, fn(&Self) -> Row); 12] = [
            (cluster::LOCK, Self::lock),
            (cluster::COVER, Self::cover),
            (cluster::CLOSURE, Self::closure),
            (cluster::THERMOSTAT, Self::climate),
            (cluster::VACUUM, Self::vacuum),
            (cluster::VALVE, Self::valve),
            (cluster::PLAYBACK, Self::media),
            (cluster::FAN, Self::fan),
            (cluster::OPERATION, Self::appliance),
            (cluster::ON_OFF, Self::switched),
            (cluster::MODE_SELECT, Self::setting),
            (cluster::BUTTON, Self::button),
        ];
        let (cluster, row) = known.into_iter().find(|(cluster, _)| self.has(*cluster))?;
        let mut row = row(self);
        row.details.graph = self.graph(cluster);
        Some(row)
    }

    /// What says most about it over time: how warm it is for a heater, and how much power goes through a plug.
    fn graph(&self, cluster: u32) -> Option<String> {
        if cluster == cluster::BUTTON {
            return Some(format!("{}/{cluster}/event 1", self.endpoint));
        }
        if cluster == cluster::ON_OFF
            && let Some(endpoint) = meter(self.values, self.endpoint)
        {
            return Some(key(Attribute { endpoint, cluster: cluster::POWER, attribute: 8 }));
        }
        let of = |attributes: &'static [u32]| attributes.iter().map(move |attribute| (cluster, *attribute));
        let attributes: Vec<(u32, u32)> = match cluster {
            cluster::COVER => of(&[0xE, 8]).collect(),
            cluster::VACUUM | cluster::VALVE | cluster::OPERATION => of(&[4]).collect(),
            cluster::FAN => of(&[3, 2]).collect(),
            cluster::MODE_SELECT => of(&[3]).collect(),
            cluster::ON_OFF => vec![(cluster::LEVEL, 0), (cluster, 0)],
            _ => of(&[0]).collect(),
        };
        let is_there = |(cluster, attribute): &(u32, u32)| {
            self.values.get(self.endpoint, *cluster, *attribute).is_some_and(|value| *value != Value::Null)
        };
        let (cluster, attribute) = attributes.into_iter().find(is_there)?;
        Some(key(Attribute { endpoint: self.endpoint, cluster, attribute }))
    }

    fn unknown(&self) -> Row {
        let name = self.types.iter().find_map(|kind| Standard::get().device_type(*kind));
        Row { key: self.endpoint.to_string(), what: name.map(|kind| word(&kind.name)), ..Row::default() }
    }

    fn lock(&self) -> Row {
        let state = self.int(cluster::LOCK, 0);
        let state = match state {
            Some(1) => Some("locked"),
            Some(2) => Some("unlocked"),
            Some(3) => Some("open"),
            Some(0) => Some("not_fully_locked"),
            _ => None,
        };
        Row {
            kind: DeviceKind::Lock,
            state: state.map(str::to_owned),
            is_on: state.map(|state| state != "locked"),
            can: can(&["lock", "unlock"]),
            careful: can(&["unlock"]),
            ..Row::default()
        }
    }

    fn cover(&self) -> Row {
        let closed = self.number(cluster::COVER, 0xE).or_else(|| self.number(cluster::COVER, 8));
        // Matter says how far closed it is, and people say how far open.
        let level = closed.map(|closed| (100. - closed).round());
        let moves = self.int(cluster::COVER, 0xA).unwrap_or_default() & 3;
        let state = match (moves, level) {
            (1, _) => Some("opening"),
            (2, _) => Some("closing"),
            (_, Some(level)) => Some(if level > 0. { "open" } else { "closed" }),
            _ => None,
        };
        let what = match self.int(cluster::COVER, 0xD) {
            Some(14..=16) => "curtain",
            Some(17 | 22 | 23) => "shutter",
            Some(19 | 20 | 21) => "awning",
            Some(0..=8 | 18) => "shade",
            _ => match self.int(cluster::COVER, 0) {
                Some(4) => "curtain",
                Some(5) => "awning",
                Some(6) => "shutter",
                Some(0..=3) => "shade",
                _ => "blind",
            },
        };
        let mut can = can(&["open", "close", "stop"]);
        // The first bit says that it can go up and down, the third that it knows where it is.
        if self.values.can(self.endpoint, cluster::COVER, 0) && self.takes(cluster::COVER, 5) && level.is_some() {
            can.push("level".into());
        }
        Row {
            kind: DeviceKind::Cover,
            what: Some(what.into()),
            state: state.map(str::to_owned),
            is_on: level.map(|level| level > 0.),
            level,
            can,
            ..Row::default()
        }
    }

    /// Garage doors, gates and everything else that opens and closes with a motor.
    fn closure(&self) -> Row {
        let moves = self.int(cluster::CLOSURE, 1) == Some(1);
        let position = |attribute| self.values.get(self.endpoint, cluster::CLOSURE, attribute)?.field(0)?.as_int();
        let state = match (moves, position(3), position(4)) {
            (true, _, Some(0)) => Some("closing"),
            (true, ..) => Some("opening"),
            (false, Some(0), _) => Some("closed"),
            (false, Some(_), _) => Some("open"),
            _ => None,
        };
        Row {
            kind: DeviceKind::Cover,
            what: Some("gate".into()),
            state: state.map(str::to_owned),
            is_on: position(3).map(|position| position != 0),
            can: can(&["open", "close", "stop"]),
            careful: can(&["open"]),
            ..Row::default()
        }
    }

    fn climate(&self) -> Row {
        const COOL: i64 = 3;
        let mode = self.int(cluster::THERMOSTAT, 0x1C);
        let modes = self.modes();
        // An air conditioner can have a switch of its own.
        let is_off = self.values.yes(self.endpoint, cluster::ON_OFF, 0) == Some(false) || mode == Some(0);
        let cools = mode == Some(COOL) || !modes.iter().any(|(number, _)| *number == 4);
        let [target, least, most, widest_least, widest_most] =
            if cools { [0x11, 0x17, 0x18, 5, 6] } else { [0x12, 0x15, 0x16, 3, 4] };
        let of = |attribute| self.number(cluster::THERMOSTAT, attribute);
        let running = self.int(cluster::THERMOSTAT, 0x29);
        let mode = mode.and_then(|mode| modes.iter().find(|(number, _)| *number == mode)).map(|(_, name)| *name);
        let state = match running {
            _ if is_off => "off",
            Some(running) if running & 0b1001 != 0 => "heating",
            Some(running) if running & 0b1_0010 != 0 => "cooling",
            Some(_) => "idle",
            None => mode.unwrap_or("on"),
        };
        let can_change = modes.len() > 1;
        let mut can = can(&["target"]);
        if can_change {
            can.extend(["mode", "off"].map(str::to_owned));
        }
        if self.takes(cluster::ON_OFF, 1) {
            can.push("on".into());
        }
        Row {
            kind: DeviceKind::Climate,
            what: self.is_a(&[0x050F]).then(|| "water".into()),
            state: Some(state.into()),
            is_on: Some(!is_off),
            value: of(0),
            unit: Some("°C".into()),
            target: of(target),
            mode: Some(if is_off { "off" } else { mode.unwrap_or("on") }.to_owned()).filter(|_| can_change),
            details: DeviceDetails {
                least: of(least).or_else(|| of(widest_least)).or(Some(if cools { 16. } else { 7. })),
                most: of(most).or_else(|| of(widest_most)).or(Some(if cools { 32. } else { 30. })),
                step: Some(0.5),
                modes: modes.iter().map(|(_, name)| (*name).to_owned()).filter(|_| can_change).collect(),
                ..DeviceDetails::default()
            },
            can,
            ..Row::default()
        }
    }

    /// The modes of a thermostat with their numbers, by what it says it can do.
    pub(super) fn modes(&self) -> Vec<(i64, &'static str)> {
        thermostat_modes(self.values, self.endpoint)
    }

    fn vacuum(&self) -> Row {
        let state = self.int(cluster::VACUUM, 4);
        let state = state.and_then(|state| choice("RvcOperationalState.OperationalStateEnum", state));
        let can =
            [("start", true), ("pause", self.takes(cluster::VACUUM, 0)), ("dock", self.takes(cluster::VACUUM, 0x80))];
        Row {
            kind: DeviceKind::Vacuum,
            is_on: state.as_deref().map(|state| state == "running"),
            state,
            can: can.into_iter().filter(|(_, can)| *can).map(|(name, _)| name.to_owned()).collect(),
            ..Row::default()
        }
    }

    fn valve(&self) -> Row {
        let state = match self.int(cluster::VALVE, 4) {
            Some(0) => Some("closed"),
            Some(1) => Some("open"),
            Some(2) if self.int(cluster::VALVE, 5) == Some(0) => Some("closing"),
            Some(2) => Some("opening"),
            _ => None,
        };
        Row {
            kind: DeviceKind::Valve,
            state: state.map(str::to_owned),
            is_on: state.map(|state| state != "closed"),
            level: self.number(cluster::VALVE, 6),
            can: can(&["open", "close"]),
            ..Row::default()
        }
    }

    fn media(&self) -> Row {
        let state = match self.int(cluster::PLAYBACK, 0) {
            _ if self.values.yes(self.endpoint, cluster::ON_OFF, 0) == Some(false) => Some("off"),
            Some(0 | 3) => Some("playing"),
            Some(1) => Some("paused"),
            Some(2) => Some("idle"),
            _ => None,
        };
        let known = [("play", 0), ("pause", 1), ("previous", 4), ("next", 5)];
        let mut can: Vec<String> = known
            .iter()
            .filter(|(_, number)| self.takes(cluster::PLAYBACK, *number))
            .map(|(name, _)| (*name).into())
            .collect();
        if self.has(cluster::ON_OFF) {
            can.extend(["on", "off"].map(str::to_owned));
        }
        let level = self.number(cluster::LEVEL, 0).map(f64::round);
        can.extend(level.map(|_| "level".to_owned()));
        Row {
            kind: DeviceKind::Media,
            what: self.is_a(&[0x23, 0x28]).then(|| "tv".into()),
            is_on: state.map(|state| state == "playing"),
            state: state.map(str::to_owned),
            level,
            can,
            ..Row::default()
        }
    }

    fn fan(&self) -> Row {
        let level = self.number(cluster::FAN, 3).or_else(|| self.number(cluster::FAN, 2));
        let is_on = level.map(|level| level > 0.);
        Row {
            kind: DeviceKind::Fan,
            what: self.is_a(&[0x2D]).then(|| "air_purifier".into()),
            state: is_on.map(|is_on| if is_on { "on" } else { "off" }.into()),
            is_on,
            level,
            can: can(&["on", "off", "level"]),
            ..Row::default()
        }
    }

    /// Washing machines, ovens and whatever else has something to do for a while.
    fn appliance(&self) -> Row {
        let state = self.int(cluster::OPERATION, 4);
        let state = state.and_then(|state| choice("OperationalState.OperationalStateEnum", state));
        let known = [("start", 2), ("pause", 0), ("stop", 1)];
        let known = known.into_iter().filter(|(_, number)| self.takes(cluster::OPERATION, *number));
        Row {
            what: self.unknown().what,
            is_on: state.as_deref().map(|state| state == "running"),
            state,
            can: known.map(|(name, _)| name.to_owned()).collect(),
            ..Row::default()
        }
    }

    /// Lamps, plugs and pumps.
    fn switched(&self) -> Row {
        let is_on = self.values.yes(self.endpoint, cluster::ON_OFF, 0);
        let is_light = is_light(self.values, self.endpoint);
        // A light sensor or a switch on the wall says whether it is on, and nobody can switch it.
        let can_switch = self.takes(cluster::ON_OFF, 1) && !self.is_a(&[0x850]);
        let level = self.number(cluster::LEVEL, 0).filter(|_| self.takes(cluster::LEVEL, 4));
        let mut can = if can_switch { can(&["on", "off"]) } else { Vec::new() };
        can.extend(level.map(|_| "level".to_owned()));
        let mut details = DeviceDetails::default();
        if self.has(cluster::COLOR) {
            self.color(&mut details, &mut can);
        }
        let what = match () {
            () if self.is_a(&[0x303]) => Some("pump"),
            () if !is_light && self.is_a(&[0x10A, 0x10B]) => Some("outlet"),
            () => None,
        };
        Row {
            kind: if is_light { DeviceKind::Light } else { DeviceKind::Switch },
            what: what.map(str::to_owned),
            state: is_on.map(|is_on| if is_on { "on" } else { "off" }.into()),
            is_on,
            level: level.map(|level| level.round().max(1.)),
            details,
            can,
            ..Row::default()
        }
    }

    fn color(&self, details: &mut DeviceDetails, can: &mut Vec<String>) {
        let has = self.int(cluster::COLOR, 0x400A).unwrap_or_default();
        let (has_hue, has_xy, has_warmth) = (has & 1 != 0, has & 8 != 0, has & 16 != 0);
        let of = |attribute| self.number(cluster::COLOR, attribute);
        if has_warmth {
            // The highest number of mireds is the warmest white.
            details.warmest = of(0x400C).filter(|kelvin| *kelvin > 0.).or(Some(2000.));
            details.coolest = of(0x400B).filter(|kelvin| *kelvin > 0.).or(Some(6500.));
            can.push("warmth".into());
        }
        if has_hue || has_xy {
            can.push("color".into());
        }
        match self.int(cluster::COLOR, 8) {
            Some(2) => details.warmth = of(7).filter(|kelvin| *kelvin > 0.).map(f64::round),
            Some(0) => details.color = of(0).zip(of(1)).map(|(hue, share)| hex_of_hue(hue, share / 100.)),
            Some(1) => details.color = of(3).zip(of(4)).map(|(x, y)| hex_of_xy(x, y)),
            _ => {}
        }
    }

    fn setting(&self) -> Row {
        let options = self.values.list(self.endpoint, cluster::MODE_SELECT, 2);
        let name = |option: &Value| Some(option.field(0)?.as_text()?.to_owned());
        let now = self.int(cluster::MODE_SELECT, 3);
        let is_now = |option: &&Value| option.field(1).and_then(Value::as_int) == now;
        Row {
            kind: DeviceKind::Setting,
            mode: options.iter().find(is_now).and_then(name),
            details: DeviceDetails { modes: options.iter().filter_map(name).collect(), ..DeviceDetails::default() },
            can: can(&["mode"]),
            ..Row::default()
        }
    }

    /// It has no state: what counts is when it was pressed, and that is in what happened.
    fn button(&self) -> Row {
        Row { kind: DeviceKind::Other, what: Some("button".into()), ..Row::default() }
    }

    /// What it measures or notices, one row each.
    fn measured(&self) -> Vec<Row> {
        let clusters = self.values.clusters(self.endpoint).into_iter();
        let rows = clusters.flat_map(|cluster| self.sensor(cluster).into_iter().map(move |row| (cluster, row)));
        let graph = |cluster, row: &Row| {
            let attribute = match row.what.as_deref() {
                Some("smoke" | "soil_moisture") => 1,
                Some("carbon_monoxide") => 2,
                _ => 0,
            };
            Some(key(Attribute { endpoint: self.endpoint, cluster, attribute }))
        };
        let mut rows: Vec<Row> = rows
            .map(|(cluster, (more, row))| {
                let details = DeviceDetails { graph: graph(cluster, &row), ..DeviceDetails::default() };
                Row { key: format!("{}/{cluster}{more}", self.endpoint), kind: DeviceKind::Sensor, details, ..row }
            })
            .collect();
        // The one that it is made for comes first, and the others are good to have.
        if let [only] = rows.as_mut_slice() {
            only.key = self.endpoint.to_string();
        }
        rows
    }

    fn sensor(&self, cluster: u32) -> Vec<(&'static str, Row)> {
        let noticed = |what: &str, is_on: Option<bool>, [yes, no]: [&str; 2]| Row {
            what: Some(what.into()),
            state: is_on.map(|is_on| if is_on { yes } else { no }.into()),
            is_on,
            ..Row::default()
        };
        let one = |row| vec![("", row)];
        let measured = |what: &str, attribute: u32, unit: Option<&str>, digits: i32| {
            let value = self.number(cluster, attribute);
            let scale = 10_f64.powi(digits);
            let value = value.map(|value| (value * scale).round() / scale);
            one(Row { what: Some(what.into()), value, unit: unit.map(str::to_owned), ..Row::default() })
        };
        match cluster {
            cluster::YES_OR_NO => {
                let value = self.values.yes(self.endpoint, cluster, 0);
                let (what, [no, yes]) = two_sides(&self.types);
                one(match what {
                    "door" => noticed(what, value.map(|closed| !closed), [no, yes]),
                    what => noticed(what, value, [yes, no]),
                })
            }
            cluster::OCCUPANCY => {
                let value = self.int(cluster, 0).map(|bits| bits & 1 == 1);
                one(noticed("motion", value, ["detected", "clear"]))
            }
            cluster::SMOKE => {
                let alarm = |attribute| self.int(cluster, attribute).map(|state| state > 0);
                let mut rows = Vec::new();
                if self.values.0.keys().any(|at| (at.endpoint, at.cluster, at.attribute) == (self.endpoint, cluster, 1))
                {
                    rows.push(("", noticed("smoke", alarm(1), ["detected", "clear"])));
                }
                if self.values.0.keys().any(|at| (at.endpoint, at.cluster, at.attribute) == (self.endpoint, cluster, 2))
                {
                    rows.push((".co", noticed("carbon_monoxide", alarm(2), ["detected", "clear"])));
                }
                rows
            }
            cluster::AIR_QUALITY => {
                let state = self.int(cluster, 0).filter(|state| *state > 0);
                let state = state.and_then(|state| choice("AirQuality.AirQualityEnum", state));
                one(Row { what: Some("air_quality".into()), state, ..Row::default() })
            }
            cluster::SOIL => measured("moisture", 1, Some("%"), 0)
                .into_iter()
                .map(|(more, row)| (more, Row { what: Some("soil_moisture".into()), ..row }))
                .collect(),
            0x400 => measured("illuminance", 0, Some("lx"), 0),
            0x402 => measured("temperature", 0, Some("°C"), 2),
            0x403 => measured("pressure", 0, Some("kPa"), 1),
            0x404 => measured("flow", 0, Some("m³/h"), 1),
            0x405 => measured("humidity", 0, Some("%"), 1),
            0x40C..=0x42F => {
                let what = match cluster {
                    0x40C => "carbon_monoxide_level",
                    0x40D => "carbon_dioxide",
                    0x413 => "nitrogen_dioxide",
                    0x415 => "ozone",
                    0x42A => "pm25",
                    0x42B => "formaldehyde",
                    0x42C => "pm1",
                    0x42D => "pm10",
                    0x42E => "volatile_compounds",
                    0x42F => "radon",
                    _ => return Vec::new(),
                };
                // It says itself in which unit it measures.
                const UNITS: [&str; 8] = ["ppm", "ppb", "ppt", "mg/m³", "µg/m³", "ng/m³", "particles/m³", "Bq/m³"];
                let unit = self.int(cluster, 8).and_then(|unit| UNITS.get(usize::try_from(unit).ok()?));
                measured(what, 0, unit.copied(), 1)
            }
            _ => Vec::new(),
        }
    }
}

/// The modes that a thermostat can have, with their numbers. Its features say whether it heats, cools and chooses by
/// itself.
pub(super) fn thermostat_modes(values: &Values, endpoint: u16) -> Vec<(i64, &'static str)> {
    let has = |feature| values.can(endpoint, cluster::THERMOSTAT, feature);
    let (heats, cools) = (has(0), has(1));
    let has_mode = values.int(endpoint, cluster::THERMOSTAT, 0x1C).is_some();
    let known = [(0, "off", has_mode), (4, "heat", heats || !cools), (3, "cool", cools), (1, "auto", has(5))];
    known.into_iter().filter(|(_, _, is_there)| *is_there).map(|(number, name, _)| (number, name)).collect()
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::{COMMANDS, Command, Device, Takes};
    use serde_json::json;
    use uuid::Uuid;

    use super::*;
    use crate::matter::{FEATURES, Order, orders};

    /// Such as a lamp: the parts of the device with their types, and what they say.
    fn device(types: &[(u16, u32)], said: &[(u16, u32, u32, Value)]) -> Values {
        let kind = |(endpoint, kind): &(u16, u32)| {
            let kind = Value::List(vec![Value::Struct(vec![(0, Value::Uint((*kind).into()))])]);
            (*endpoint, cluster::DESCRIPTOR, 0, kind)
        };
        Values::of(&types.iter().map(kind).chain(said.iter().cloned()).collect::<Vec<_>>())
    }

    fn shown(values: &Values) -> Vec<Row> {
        rows(Uuid::nil(), "Balcony", values, true)
    }

    fn only(values: &Values) -> Row {
        let mut rows = shown(values);
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows.remove(0)
    }

    fn tell(values: &Values, command: Command) -> Vec<Order> {
        orders(values, 1, &command, false)
    }

    #[test]
    fn blinds_say_how_far_open_they_are() {
        let of = |closed: u64, moves: u64| {
            let said = [
                (1, 0x102, 0xE, Value::Uint(closed)),
                (1, 0x102, 0xA, Value::Uint(moves)),
                (1, 0x102, FEATURES, Value::Uint(5)),
            ];
            device(&[(1, 0x202)], &said)
        };
        let row = only(&of(2500, 0));
        assert_eq!((row.level, row.is_on, row.state.as_deref()), (Some(75.), Some(true), Some("open")));
        assert_eq!(only(&of(10_000, 0)).state.as_deref(), Some("closed"));
        assert_eq!(only(&of(10_000, 0b10_0101)).state.as_deref(), Some("opening"));
        assert!(row.can.contains(&"level".to_owned()));
        let [Order::Command { command: 5, fields, .. }] = &tell(&of(0, 0), Command::to("level", 30))[..] else {
            panic!()
        };
        assert_eq!(fields.field(0), Some(&Value::Uint(7000)));
    }

    #[test]
    fn a_lamp_can_hear_how_bright_it_should_be_without_going_on() {
        let lamp = device(
            &[(1, 0x101)],
            &[(1, 6, 0, false.into()), (1, 8, 0, Value::Uint(254)), (1, 0x300, 7, Value::Uint(300))],
        );
        let level = Command::to("level", 40);
        assert!(matches!(tell(&lamp, level.clone())[..], [Order::Command { cluster: 8, command: 4, .. }]));
        let [Order::Command { cluster: 8, command: 0, fields, .. }] = &orders(&lamp, 1, &level, true)[..] else {
            panic!()
        };
        assert_eq!((fields.field(0), fields.field(3)), (Some(&Value::Uint(102)), Some(&Value::Uint(1))));
        let warmth = Command::to("warmth", 2700);
        assert_eq!((tell(&lamp, warmth.clone()).len(), orders(&lamp, 1, &warmth, true).len()), (2, 1));
    }

    #[test]
    fn a_plug_knows_its_power_and_a_sensor_its_battery() {
        // The meter is another part than the socket, as at many plugs.
        let types = [(1, 0x10A), (2, 0x510)];
        let plug = device(&types, &[(1, 6, 0, true.into()), (2, 0x90, 8, Value::Int(45_260))]);
        let row = only(&plug);
        assert_eq!((row.kind, row.is_on, row.details.power), (DeviceKind::Switch, Some(true), Some(45.3)));
        assert_eq!(row.name, "Balcony");
        let id = row.key.split('/').next().unwrap().parse().unwrap();
        for part in [1, 2, 7] {
            assert_eq!(row_of_meter(id, &plug, &[row.clone()], part).as_ref(), Some(&row.key), "the meter in {part}");
        }

        let said = [(1, 0x45, 0, false.into()), (0, 0x2F, 0xC, Value::Uint(171))];
        let door = only(&device(&[(1, 0x15)], &said));
        assert_eq!((door.what.as_deref(), door.state.as_deref()), (Some("door"), Some("open")));
        assert_eq!((door.is_on, door.details.battery), (Some(true), Some(85.5)));
    }

    #[test]
    fn a_thermostat_shows_what_it_does() {
        let said = [
            (1, 0x201, FEATURES, Value::Uint(0b11)),
            (1, 0x201, 0, Value::Int(2050)),
            (1, 0x201, 0x11, Value::Int(2600)),
            (1, 0x201, 0x12, Value::Int(2150)),
            (1, 0x201, 0x15, Value::Int(500)),
            (1, 0x201, 0x1C, Value::Uint(4)),
            (1, 0x201, 0x29, Value::Uint(1)),
        ];
        let mut values = device(&[(1, 0x301)], &said);
        let row = only(&values);
        assert_eq!((row.value, row.target, row.state.as_deref()), (Some(20.5), Some(21.5), Some("heating")));
        assert_eq!(
            (row.details.least, row.details.modes),
            (Some(5.), vec!["off".to_owned(), "heat".into(), "cool".into()])
        );
        let set = |values: &Values| match tell(values, Command::to("target", 22.5)).remove(0) {
            Order::Write(at, value) => (at.attribute, value),
            other => panic!("{other:?}"),
        };
        assert_eq!(set(&values), (0x12, Value::Int(2250)));
        values = Values::of(&[said.as_slice(), &[(1, 0x201, 0x1C, Value::Uint(3))]].concat());
        assert_eq!(set(&values).0, 0x11, "it cools now");
    }

    #[test]
    fn several_parts_have_names_of_their_own() {
        let tag = |tag: u64| Value::List(vec![Value::Struct(vec![(1, Value::Uint(8)), (2, Value::Uint(tag))])]);
        let said = [(1, 6, 0, true.into()), (2, 6, 0, false.into())];
        let names = |values: &Values| shown(values).into_iter().map(|row| row.name).collect::<Vec<_>>();
        let two = device(&[(1, 0x10A), (2, 0x10A)], &said);
        assert_eq!(names(&two), ["Balcony 1", "Balcony 2"]);
        let tagged = [said.as_slice(), &[(1, 0x1D, 4, tag(0)), (2, 0x1D, 4, tag(1))]].concat();
        let tagged = names(&device(&[(1, 0x10A), (2, 0x10A)], &tagged));
        assert_eq!(tagged, ["Balcony left", "Balcony right"]);
        let said = [(1, 0x402, 0, Value::Int(-312)), (2, 0x405, 0, Value::Uint(8150))];
        let weather = shown(&device(&[(1, 0x302), (2, 0x307)], &said));
        assert_eq!((weather[0].name.as_str(), weather[0].value), ("Balcony temperature", Some(-3.12)));
        assert_eq!((weather[1].name.as_str(), weather[1].value), ("Balcony humidity", Some(81.5)));
    }

    #[test]
    fn buttons_are_called_what_people_see() {
        let tag = |space: u64, tag: u64, own: Option<&str>| {
            let own = own.map_or(Value::Null, |own| Value::Text(own.into()));
            Value::Struct(vec![(1, Value::Uint(space)), (2, Value::Uint(tag)), (3, own)])
        };
        let names = |one: Vec<Value>, two: Vec<Value>| -> Vec<String> {
            let said = [(1, 0x3B, 0, Value::Uint(2)), (2, 0x3B, 0, Value::Uint(2))];
            let tags = [(1, 0x1D, 4, Value::List(one)), (2, 0x1D, 4, Value::List(two))];
            let values = device(&[(1, 0xF), (2, 0xF)], &[said.as_slice(), &tags].concat());
            shown(&values).into_iter().map(|row| row.name).collect()
        };
        // They say everything that somebody could call them: `On`, `Top` and the number that is on the package.
        let (on, off) = (tag(0x43, 0, None), tag(0x43, 1, None));
        let (top, bottom) = (tag(8, 2, None), tag(8, 3, None));
        let (first, second) = (tag(0x43, 8, Some("Button 1")), tag(0x43, 8, Some("Button 2")));
        let both = names(vec![on.clone(), top, first.clone()], vec![off.clone(), bottom, second.clone()]);
        assert_eq!(both, ["Balcony top button", "Balcony bottom button"]);
        assert_eq!(names(vec![on.clone(), first], vec![on.clone(), second]), ["Balcony button 1", "Balcony button 2"]);
        assert_eq!(names(vec![on.clone()], vec![off]), ["Balcony on button", "Balcony off button"]);
        assert_eq!(names(vec![on.clone()], vec![on]), ["Balcony button 1", "Balcony button 2"]);
    }

    #[test]
    fn a_bridge_has_devices_with_their_own_names() {
        let parts = Value::List(vec![Value::Uint(4)]);
        let said = [
            (3, 0x39, 5, "Hall lamp".into()),
            (3, 0x39, 0x11, false.into()),
            (3, 6, 0, true.into()),
            (5, 0x39, 5, "Cellar".into()),
            (5, 0x1D, 3, parts),
            (4, 6, 0, true.into()),
        ];
        let shown = shown(&device(&[(1, 0xE), (3, 0x100), (4, 0x100), (5, 0x13)], &said));
        let of = |name: &str| shown.iter().find(|row| row.name == name).unwrap_or_else(|| panic!("{shown:?}"));
        assert!(!of("Hall lamp").reachable && of("Cellar").reachable);
    }

    /// A device of any type in the standard, with all that belongs to it, is shown and can be used.
    #[test]
    fn every_type_works() {
        for kind in Standard::get().device_types().filter(|kind| !kind.is_utility) {
            let mut said = Vec::new();
            for cluster in kind.clusters.iter().filter_map(|id| Standard::get().cluster(*id)) {
                said.push((1, cluster.id, FEATURES, Value::Uint(0x3FF)));
                for attribute in &cluster.attributes {
                    said.push((1, cluster.id, attribute.id, example(&attribute.kind)));
                }
            }
            let values = device(&[(1, kind.id)], &said);
            let rows = shown(&values);
            assert!(!rows.is_empty(), "{}", kind.name);
            let known: Vec<String> = crate::matter::values(&values).into_iter().map(|value| value.key).collect();
            for row in rows {
                let graph = row.details.graph.as_ref();
                let has_graph = graph.is_some_and(|key| known.contains(key) || key.contains("event"));
                // One that only tells others what to do, or stands for those behind it, has nothing to show.
                let is_plain = row.what.is_none() && row.can.is_empty();
                assert!(has_graph || is_plain, "{} {graph:?}", kind.name);
                let map = serde_json::to_value(&row).unwrap();
                let mut device = map.as_object().unwrap().clone();
                device.extend(
                    [
                        ("id", json!(Uuid::nil())),
                        ("plugin", json!(Uuid::nil())),
                        ("changed_at", json!("2026-12-31T12:00:00Z")),
                    ]
                    .map(|(name, value)| (name.to_owned(), value)),
                );
                let device: Device = serde_json::from_value(device.into()).unwrap();
                for name in &row.can {
                    let (_, takes) =
                        COMMANDS.iter().find(|(known, _)| known == name).unwrap_or_else(|| panic!("{name}"));
                    let to = match takes {
                        Takes::Nothing => json!(null),
                        Takes::Share => json!(40),
                        Takes::Target => json!(device.details.least),
                        Takes::Warmth => json!(device.details.warmest),
                        Takes::Color => json!("#ffb46b"),
                        Takes::Mode => json!(device.details.modes.first()),
                        Takes::Plan | Takes::Period => unreachable!("a real device keeps no plans"),
                        Takes::YesOrNo | Takes::App | Takes::Button | Takes::Text => {
                            unreachable!("Matter devices have no remote control")
                        }
                    };
                    let command = Command { name: name.clone(), to }.check(&device).unwrap();
                    assert!(!tell(&values, command).is_empty(), "{} can't {name}", kind.name);
                }
            }
        }
    }

    fn example(kind: &hub_matter_standard::Kind) -> Value {
        use hub_matter_standard::Kind;
        match kind {
            Kind::YesOrNo => true.into(),
            Kind::Text => "Text".into(),
            Kind::Bytes => Value::Bytes(vec![1]),
            Kind::Number => Value::Single(1.5),
            Kind::List(kind) => Value::List(vec![example(kind)]),
            Kind::OneOf(name) => match Standard::get().parts(name) {
                Some(Parts::Fields(fields)) => {
                    // The tag of a vacuum's mode says that it cleans.
                    let field = |field: &hub_matter_standard::Field| (field.id as u8, example(&field.kind));
                    Value::Struct(fields.iter().map(field).collect())
                }
                Some(Parts::Choices(choices)) => {
                    Value::Uint(choices.keys().last().copied().unwrap_or(1).min(0x4001).into())
                }
                _ => Value::Uint(0xFF),
            },
            _ => Value::Uint(1),
        }
    }
}
