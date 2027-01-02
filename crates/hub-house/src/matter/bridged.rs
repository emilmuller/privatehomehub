//! The other way around: a device of the hub, as other apps see it.
//!
//! The hub is a Matter device for them (`hub_matter::bridge`). It doesn't matter where a device comes from: a heat pump of a
//! plugin and a lamp that isn't smart look like everything else there. Matter has no words for some kinds of devices, and
//! for others it has words that no app listens to, so those aren't there.

use hub_house_line::Row;
use hub_matter::{
    Value,
    bridge::{Bridged, Wants},
};
use hub_protocol::house::{Command, DeviceKind, is_low};
use jiff::{SignedDuration, Timestamp};

use crate::automations::id_of;

use super::{
    FEATURES, cluster,
    color::{hex_of_hue, hex_of_xy, hue_of, xy_of},
};

/// How new a cluster is, by what Matter says about it.
const REVISION: u32 = 0xFFFD;
const IDENTIFY: u32 = 0x3;
const BATTERY: u16 = 0x11;

/// What Matter calls the modes of heating and cooling.
const MODES: [(u64, &[&str]); 6] =
    [(0, &["off"]), (1, &["auto", "heat_cool"]), (3, &["cool"]), (4, &["heat"]), (7, &["fan", "fan_only"]), (8, &["dry"])];
const AUTO: u64 = 1;
const COOL: u64 = 3;
const HEAT: u64 = 4;

/// What a sensor that only knows yes and no is in Matter, and whether yes is no there.
fn two_sides(what: &str) -> Option<(u16, u16, bool)> {
    Some(match what {
        // Yes means that it touches there.
        "door" | "window" | "opening" | "garage_door" | "garage" | "gate" => (0x15, 2, true),
        "moisture" | "leak" | "water" => (0x43, 1, false),
        "cold" => (0x41, 1, false),
        "precipitation" | "rain" => (0x44, 1, false),
        _ => return None,
    })
}

/// How another app sees this part of a device, by the number that it has there. Nothing if no app could do anything with
/// it. `name` is what people call it in the hub.
pub fn bridged(endpoint: u16, row: &Row, name: &str) -> Option<Bridged> {
    let bridged = Bridged { endpoint, ..Bridged::default() };
    let mut part = Part { row, bridged };
    let what = row.what.as_deref().unwrap_or_default();
    match row.kind {
        DeviceKind::Light => part.lamp(),
        DeviceKind::Switch => part.switch(row.is_on == Some(true)),
        // It is off again as soon as it has run, like a button.
        DeviceKind::Scene => part.switch(false),
        DeviceKind::Cover => part.cover(what),
        DeviceKind::Lock => part.lock(),
        DeviceKind::Climate if row.target.is_some() || part.can("target") => part.climate(),
        DeviceKind::Fan => part.fan(),
        DeviceKind::Valve => part.valve(),
        DeviceKind::Sensor => part.sensor(what)?,
        _ => return None,
    }
    part.about(name);
    Some(part.bridged)
}

struct Part<'a> {
    row: &'a Row,
    bridged: Bridged,
}

fn whole(value: f64) -> Value {
    Value::Uint(value.round().max(0.) as u64)
}

/// In hundredths, as Matter writes what is measured.
fn hundredths(value: f64) -> Value {
    Value::Int((value * 100.).round() as i64)
}

fn or_null(value: Option<Value>) -> Value {
    value.unwrap_or(Value::Null)
}

/// As long as Matter allows a name to be.
fn short(text: &str) -> &str {
    &text[..text.floor_char_boundary(32)]
}

/// In °C, whatever the device thinks in.
fn celsius(value: f64, unit: Option<&str>) -> f64 {
    if unit.is_some_and(|unit| unit.ends_with('F')) { (value - 32.) / 1.8 } else { value }
}

impl Part<'_> {
    fn can(&self, command: &str) -> bool {
        self.row.can.iter().any(|known| known == command)
    }

    fn is(&mut self, kind: u16, revision: u16) {
        self.bridged.types.push((kind, revision));
    }

    /// `revision` is that of Matter 1.6.
    fn has(&mut self, cluster: u32, revision: u64, features: u64, values: impl IntoIterator<Item = (u32, Value)>) {
        let about = [(FEATURES, Value::Uint(features)), (REVISION, Value::Uint(revision))];
        let all = values.into_iter().chain(about).map(|(attribute, value)| (cluster, attribute, value));
        self.bridged.values.extend(all);
    }

    fn takes(&mut self, cluster: u32, commands: &[u32]) {
        self.bridged.commands.extend(commands.iter().map(|command| (cluster, *command)));
    }

    fn about(&mut self, name: &str) {
        let row = self.row;
        self.has(IDENTIFY, 6, 0, [(0, Value::Uint(0)), (1, Value::Uint(0))]);
        self.takes(IDENTIFY, &[0]);
        let facts = [
            (5, short(name).into()),
            (0x11, row.reachable.into()),
            (0x12, (*id_of(&row.key).simple().to_string()).into()),
            (0x18, Value::Uint(1)),
        ];
        self.has(cluster::BRIDGED, 6, 0, facts);
        if let Some(left) = row.details.battery {
            self.is(BATTERY, 1);
            let facts = [
                (0, Value::Uint(1)),
                (1, Value::Uint(0)),
                (2, "Battery".into()),
                // In halves of a percent.
                (0xC, whole(left.clamp(0., 100.) * 2.)),
                (0xE, Value::Uint(is_low(left).into())),
                (0xF, is_low(left).into()),
                (0x10, Value::Uint(0)),
                (0x1F, Value::List(vec![Value::Uint(self.bridged.endpoint.into())])),
            ];
            self.has(cluster::POWER_SOURCE, 3, 0b10, facts);
        }
    }

    fn on_off(&mut self, is_on: bool) {
        self.has(cluster::ON_OFF, 6, 0, [(0, is_on.into())]);
        self.takes(cluster::ON_OFF, &[0, 1, 2]);
    }

    fn switch(&mut self, is_on: bool) {
        self.is(0x10A, 4);
        self.on_off(is_on);
    }

    fn lamp(&mut self) {
        let (row, details) = (self.row, &self.row.details);
        let (has_level, has_warmth, has_color) = (self.can("level"), self.can("warmth"), self.can("color"));
        let (kind, revision) = match () {
            () if has_color => (0x10D, 4),
            () if has_warmth => (0x10C, 4),
            () if has_level => (0x101, 3),
            () => (0x100, 3),
        };
        self.is(kind, revision);
        self.on_off(row.is_on == Some(true));
        if has_level || has_warmth || has_color {
            let level = row.level.map(|level| whole((level * 2.54).clamp(1., 254.)));
            let values = [(0, or_null(level)), (2, Value::Uint(1)), (3, Value::Uint(254))];
            self.has(cluster::LEVEL, 6, 1, values.into_iter().chain([(0xF, Value::Uint(0)), (0x11, Value::Null)]));
        }
        if has_level {
            self.takes(cluster::LEVEL, &[0, 2, 4, 6]);
        }
        if !has_warmth && !has_color {
            return;
        }
        let mireds = |kelvin: f64| whole(1e6 / kelvin.max(1.));
        let now = details.color.as_deref().filter(|_| details.warmth.is_none() && has_color);
        let mode = Value::Uint(if now.is_some() { 1 } else { 2 });
        let features = if has_color { 0b1001 } else { 0 } | if has_warmth { 0b1_0000 } else { 0 };
        let mut values = vec![(8, mode.clone()), (0xF, Value::Uint(0)), (0x4001, mode), (0x400A, Value::Uint(features))];
        if has_warmth {
            let (warmest, coolest) = (details.warmest.unwrap_or(2000.), details.coolest.unwrap_or(6500.));
            let warmth = details.warmth.unwrap_or(2700.).clamp(warmest.min(coolest), coolest.max(warmest));
            values.extend([
                (7, mireds(warmth)),
                (0x400B, mireds(coolest)),
                (0x400C, mireds(warmest)),
                (0x400D, mireds(coolest)),
                (0x4010, Value::Null),
            ]);
        }
        if has_color {
            let hex = now.unwrap_or("#ffffff");
            let ((hue, share), (x, y)) = (hue_of(hex).unwrap_or_default(), xy_of(hex).unwrap_or((0.3127, 0.329)));
            values.extend([
                (0, whole(hue / 360. * 254.)),
                (1, whole(share * 254.)),
                (3, whole(x * 65536.)),
                (4, whole(y * 65536.)),
                (0x10, Value::Null),
            ]);
            self.takes(cluster::COLOR, &[0, 3, 6, 7]);
        }
        if has_warmth {
            self.takes(cluster::COLOR, &[0xA]);
        }
        self.has(cluster::COLOR, 9, features, values);
    }

    fn cover(&mut self, what: &str) {
        let row = self.row;
        // How far closed it is, and not how far open.
        let closed = row.level.map(|level| (100. - level).clamp(0., 100.));
        let knows_where = self.can("level") || closed.is_some();
        let (kind, exactly) = match what {
            "curtain" => (4, 14),
            "awning" => (5, 19),
            "shutter" => (6, 17),
            "blind" => (8, 8),
            _ => (0, 0),
        };
        let moves = match row.state.as_deref() {
            Some("opening") => 1,
            Some("closing") => 2,
            _ => 0,
        };
        let hundredths = || or_null(closed.map(|closed| whole(closed * 100.)));
        let mut values = vec![
            (0, Value::Uint(kind)),
            (7, Value::Uint(if knows_where { 0b1001 } else { 1 })),
            // For all of it, and for going up and down.
            (0xA, Value::Uint(moves | moves << 2)),
            (0xD, Value::Uint(exactly)),
            (0x17, Value::Uint(0)),
        ];
        self.is(0x202, 4);
        self.takes(cluster::COVER, &[0, 1, 2]);
        if knows_where {
            values.extend([(8, or_null(closed.map(whole))), (0xB, hundredths()), (0xE, hundredths())]);
        }
        if self.can("level") {
            self.takes(cluster::COVER, &[5]);
        }
        self.has(cluster::COVER, 8, if knows_where { 0b101 } else { 1 }, values);
    }

    fn lock(&mut self) {
        let state = match self.row.state.as_deref() {
            Some("locked") => Value::Uint(1),
            Some("unlocked") => Value::Uint(2),
            Some("open") => Value::Uint(3),
            Some(_) => Value::Uint(0),
            None => Value::Null,
        };
        // Its bits say which ones it doesn't have.
        let modes = Value::Uint(0xFFFE);
        let values =
            [(0, state), (1, Value::Uint(0)), (2, self.row.reachable.into()), (0x25, Value::Uint(0)), (0x26, modes)];
        self.is(0xA, 3);
        self.has(cluster::LOCK, 10, 0, values);
        self.takes(cluster::LOCK, &[0, 1]);
    }

    /// The modes that it has, as Matter numbers them.
    fn modes(&self) -> Vec<(u64, &str)> {
        let modes = self.row.details.modes.iter();
        let number = |mode: &str| MODES.iter().find(|(_, names)| names.contains(&mode)).map(|(number, _)| *number);
        modes.filter_map(|mode| Some((number(mode)?, mode.as_str()))).collect()
    }

    fn climate(&mut self) {
        let (row, details) = (self.row, &self.row.details);
        let modes = self.modes();
        let has = |mode| modes.iter().any(|(number, _)| *number == mode);
        let (cools, chooses) = (has(COOL) || has(AUTO), has(AUTO));
        let heats = has(HEAT) || has(AUTO) || !cools;
        let now = row.mode.as_deref().and_then(|now| modes.iter().find(|(_, mode)| *mode == now));
        let mode = match now {
            _ if row.is_on == Some(false) => 0,
            Some((number, _)) => *number,
            None if heats => HEAT,
            None => COOL,
        };
        let of = |value: f64| celsius(value, row.unit.as_deref());
        let (least, most) = (of(details.least.unwrap_or(7.)), of(details.most.unwrap_or(30.)));
        // Some say nothing about it while they only blow, but apps want to show a number.
        let target = row.target.or(row.value).map_or(20., of).clamp(least.min(most), most.max(least));
        let order = match (heats, cools) {
            (true, true) => 4,
            (true, false) => 2,
            _ => 0,
        };
        let mut values = vec![
            (0, or_null(row.value.map(|value| hundredths(of(value))))),
            (0x1B, Value::Uint(order)),
            (0x1C, Value::Uint(mode)),
        ];
        let limits = |[target_at, widest_least, widest_most, least_at, most_at]: [u32; 5]| {
            let limits = [(widest_least, least), (widest_most, most), (least_at, least), (most_at, most)];
            [(target_at, target)].into_iter().chain(limits).map(|(at, value)| (at, hundredths(value)))
        };
        if heats {
            values.extend(limits([0x12, 3, 4, 0x15, 0x16]));
            self.bridged.settings.push((cluster::THERMOSTAT, 0x12));
        }
        if cools {
            values.extend(limits([0x11, 5, 6, 0x17, 0x18]));
            self.bridged.settings.push((cluster::THERMOSTAT, 0x11));
        }
        if chooses {
            // Both targets are the same one here.
            values.push((0x19, Value::Int(0)));
        }
        let running = match row.state.as_deref() {
            Some("heating") => Some(0b1),
            Some("cooling") => Some(0b10),
            Some("idle" | "off") => Some(0),
            _ => None,
        };
        values.extend(running.map(|running| (0x29, Value::Uint(running))));
        let features = [(heats, 0), (cools, 1), (chooses, 5)].map(|(has, bit)| u64::from(has) << bit).iter().sum();
        self.is(0x301, 5);
        self.bridged.settings.push((cluster::THERMOSTAT, 0x1C));
        self.takes(cluster::THERMOSTAT, &[0]);
        self.has(cluster::THERMOSTAT, 11, features, values);
    }

    fn fan(&mut self) {
        let level = if self.row.is_on == Some(false) { 0. } else { self.row.level.unwrap_or(100.).clamp(0., 100.) };
        let mode = match level {
            ..=0. => 0,
            ..=33. => 1,
            ..=66. => 2,
            _ => 3,
        };
        let values = [(0, Value::Uint(mode)), (1, Value::Uint(0)), (2, whole(level)), (3, whole(level))];
        self.is(if self.row.what.as_deref() == Some("air_purifier") { 0x2D } else { 0x2B }, 3);
        self.has(cluster::FAN, 5, 0, values);
        self.bridged.settings.extend([(cluster::FAN, 0), (cluster::FAN, 2)]);
    }

    fn valve(&mut self) {
        let (now, goal) = match self.row.state.as_deref() {
            Some("closed") => (Value::Uint(0), Value::Uint(0)),
            Some("open") => (Value::Uint(1), Value::Uint(1)),
            Some("opening") => (Value::Uint(2), Value::Uint(1)),
            Some("closing") => (Value::Uint(2), Value::Uint(0)),
            _ => (Value::Null, Value::Null),
        };
        let values = [(0, Value::Null), (1, Value::Null), (3, Value::Null), (4, now), (5, goal)];
        self.is(0x42, 1);
        self.has(cluster::VALVE, 1, 0, values);
        self.takes(cluster::VALVE, &[0, 1]);
    }

    fn sensor(&mut self, what: &str) -> Option<()> {
        let (row, unit) = (self.row, self.row.unit.as_deref());
        let is_on = row.is_on == Some(true);
        if let Some((kind, revision, is_other_way)) = two_sides(what) {
            self.is(kind, revision);
            self.has(cluster::YES_OR_NO, 3, 0, [(0, (is_on != is_other_way).into())]);
            return Some(());
        }
        let measured = |value: Option<f64>, least: f64, most: f64, scale: f64, is_signed: bool| {
            let number = |value: f64| {
                let value = (value.clamp(least, most) * scale).round();
                if is_signed { Value::Int(value as i64) } else { Value::Uint(value as u64) }
            };
            [(0, or_null(value.map(number))), (1, number(least)), (2, number(most))]
        };
        match what {
            "motion" | "occupancy" | "presence" => {
                self.is(0x107, 5);
                // It feels warmth that moves, as almost all of them do.
                let values = [(0, Value::Uint(is_on.into())), (1, Value::Uint(0)), (2, Value::Uint(1))];
                self.has(cluster::OCCUPANCY, 7, 0b10, values);
            }
            "smoke" | "carbon_monoxide" => {
                let (is_smoke, alarm) = (what == "smoke", Value::Uint(if is_on { 2 } else { 0 }));
                self.is(0x76, 1);
                let expressed = Value::Uint(if is_on { if is_smoke { 1 } else { 2 } } else { 0 });
                let battery = Value::Uint(row.details.battery.is_some_and(is_low).into());
                let rest = [(0, expressed), (3, battery), (5, false.into()), (6, false.into()), (7, Value::Uint(0))];
                let values = rest.into_iter().chain([(if is_smoke { 1 } else { 2 }, alarm)]);
                self.has(cluster::SMOKE, 2, if is_smoke { 1 } else { 2 }, values);
            }
            "temperature" => {
                self.is(0x302, 3);
                self.has(0x402, 4, 0, measured(row.value.map(|value| celsius(value, unit)), -100., 200., 100., true));
            }
            "humidity" => {
                self.is(0x307, 3);
                self.has(0x405, 3, 0, measured(row.value, 0., 100., 100., false));
            }
            "pressure" => {
                let in_kilopascal = if unit.is_some_and(|unit| ["hPa", "mbar"].contains(&unit)) { 0.1 } else { 1. };
                self.is(0x305, 2);
                self.has(0x403, 3, 0, measured(row.value.map(|value| value * in_kilopascal), 30., 110., 10., true));
            }
            "illuminance" => {
                // Each ten times as bright is the same step there.
                let value = row.value.map(|value| if value < 1. { 0. } else { 1e4 * value.log10() + 1. });
                self.is(0x106, 4);
                self.has(0x400, 3, 0, measured(value, 0., 65533., 1., false));
            }
            "air_quality" => {
                const QUALITIES: [&str; 7] = ["unknown", "good", "fair", "moderate", "poor", "very_poor", "extremely_poor"];
                let quality = QUALITIES.iter().position(|known| row.state.as_deref() == Some(known)).unwrap_or_default();
                self.is(0x2C, 1);
                self.has(cluster::AIR_QUALITY, 1, 0b1111, [(0, Value::Uint(quality as u64))]);
            }
            _ => return None,
        }
        Some(())
    }
}

/// What the hub does when somebody wants this in another app. Nothing if it doesn't change anything.
pub fn wanted(row: &Row, cluster: u32, wants: &Wants, now: Timestamp) -> Vec<Command> {
    let can = |command: &str| row.can.iter().any(|known| known == command);
    let named = |command: &str| vec![Command::new(command)];
    let is_on = row.is_on == Some(true);
    let (number, fields, is_setting) = match wants {
        Wants::Command(number, fields) => (*number, fields, false),
        Wants::Setting(number, value) => (*number, value, true),
    };
    let field = |number: u8| fields.field(number).and_then(Value::as_number);
    let switch = |on: bool| match () {
        () if on && row.kind == DeviceKind::Scene => named("run"),
        () if can(if on { "on" } else { "off" }) => named(if on { "on" } else { "off" }),
        // Some have it among their modes.
        () if !on && can("mode") => vec![Command::to("mode", "off")],
        () => Vec::new(),
    };
    let level = |to: f64| vec![Command::to("level", to.round().clamp(0., 100.))];
    let mut wanted = match (cluster, is_setting, number) {
        (cluster::ON_OFF, false, 0) => switch(false),
        (cluster::ON_OFF, false, 1) => switch(true),
        (cluster::ON_OFF, false, 2) => switch(!is_on),
        // The first two do nothing for a lamp that is off, unless somebody says so.
        (cluster::LEVEL, false, 0 | 2) if !is_on && field(if number == 0 { 3 } else { 4 }) != Some(1.) => Vec::new(),
        (cluster::LEVEL, false, 0 | 4) => field(0).map(|to| level(to / 2.54)).unwrap_or_default(),
        (cluster::LEVEL, false, 2 | 6) => {
            let (step, before) = (field(1).unwrap_or_default() / 2.54, if is_on { row.level.unwrap_or(0.) } else { 0. });
            level(if field(0) == Some(1.) { before - step } else { before + step })
        }
        (cluster::COLOR, false, 0xA) => {
            field(0).map(|mireds| vec![Command::to("warmth", (1e6 / mireds.max(1.)).round())]).unwrap_or_default()
        }
        (cluster::COLOR, false, 0 | 3 | 6 | 7) => {
            let (hue, share) = row.details.color.as_deref().and_then(hue_of).unwrap_or((0., 1.));
            let of = |number: u8| field(number).unwrap_or_default();
            let color = match number {
                0 => hex_of_hue(of(0) / 254. * 360., share),
                3 => hex_of_hue(hue, of(0) / 254.),
                6 => hex_of_hue(of(0) / 254. * 360., of(1) / 254.),
                _ => hex_of_xy(of(0) / 65536., of(1) / 65536.),
            };
            vec![Command::to("color", color)]
        }
        (cluster::COVER, false, 0) => named("open"),
        (cluster::COVER, false, 1) => named("close"),
        (cluster::COVER, false, 2) => named("stop"),
        (cluster::COVER, false, 5) => field(0).map(|closed| level(100. - closed / 100.)).unwrap_or_default(),
        (cluster::LOCK, false, 0) => named("lock"),
        (cluster::LOCK, false, 1) => named("unlock"),
        (cluster::THERMOSTAT, true, 0x11 | 0x12) => {
            let to = fields.as_number().map(|to| to / 100.);
            to.map(|to| target(row, to)).unwrap_or_default()
        }
        (cluster::THERMOSTAT, false, 0) => {
            // In tenths of a degree.
            let by = field(1).unwrap_or_default() / 10.;
            let before = row.target.map(|target| celsius(target, row.unit.as_deref()));
            before.map(|before| target(row, before + by)).unwrap_or_default()
        }
        (cluster::THERMOSTAT, true, 0x1C) => {
            let names = MODES.iter().find(|(known, _)| fields.as_number() == Some(*known as f64)).map(|(_, names)| *names);
            let mode = names.and_then(|names| row.details.modes.iter().find(|mode| names.contains(&mode.as_str())));
            match (names, mode) {
                (Some(["off"]), _) => switch(false),
                (_, Some(mode)) => vec![Command::to("mode", mode.as_str())],
                // It has only one.
                _ => switch(true),
            }
        }
        (cluster::FAN, true, 0) => match fields.as_number().unwrap_or_default() as u32 {
            0 => switch(false),
            1 => level(33.),
            2 => level(66.),
            3 => level(100.),
            _ => switch(true),
        },
        (cluster::FAN, true, 2) => match fields.as_number() {
            Some(..=0.) => switch(false),
            Some(to) => level(to),
            None => Vec::new(),
        },
        (cluster::VALVE, false, 0) => {
            // Water that somebody wants for a while doesn't run longer than that.
            let close = field(0).map(|seconds| now + SignedDuration::from_secs(seconds as i64));
            let close = close.map(|at| Command::new("close").later(at));
            [Some(Command::new("open")), close].into_iter().flatten().collect()
        }
        (cluster::VALVE, false, 1) => named("close"),
        _ => Vec::new(),
    };
    wanted.retain(|command| can(&command.name) || command.plans().is_some_and(|plan| can(&plan.command.name)));
    wanted
}

/// In °C, as far as the device allows it.
fn target(row: &Row, to: f64) -> Vec<Command> {
    let is_fahrenheit = row.unit.as_deref().is_some_and(|unit| unit.ends_with('F'));
    let to = if is_fahrenheit { to * 1.8 + 32. } else { to };
    let step = row.details.step.filter(|step| *step > 0.).unwrap_or(0.5);
    let to = (to / step).round() * step;
    let (least, most) = (row.details.least.unwrap_or(f64::MIN), row.details.most.unwrap_or(f64::MAX));
    vec![Command::to("target", to.clamp(least.min(most), most.max(least)))]
}

#[cfg(test)]
mod tests {
    use hub_matter::Attribute;
    use hub_protocol::house::DeviceDetails;
    use uuid::Uuid;

    use super::{super::{Order, Values, orders, rows}, *};

    const AT: u16 = 7;

    fn row(kind: DeviceKind, what: &str, state: &str, can: &[&str]) -> Row {
        let can = can.iter().map(|name| (*name).to_owned()).collect();
        let is_on = Some(!["off", "closed", "locked", "clear", "dry", "idle"].contains(&state));
        let (what, state) = (Some(what.to_owned()).filter(|what| !what.is_empty()), Some(state.to_owned()));
        Row { key: "a/1".into(), name: "Here".into(), kind, what, state, is_on, can, reachable: true, ..Row::default() }
    }

    /// What another app knows about it.
    fn told(row: &Row) -> Values {
        let Bridged { types, values, commands, .. } = bridged(AT, row, &row.name).unwrap();
        let numbers = |cluster| {
            let of = commands.iter().filter(move |(at, _)| *at == cluster);
            Value::List(of.map(|(_, command)| Value::Uint((*command).into())).collect())
        };
        let kinds = types.iter().map(|(kind, _)| Value::Struct(vec![(0, Value::Uint((*kind).into()))])).collect();
        let mut said: Vec<_> = values.iter().map(|(cluster, at, value)| (AT, *cluster, *at, value.clone())).collect();
        said.extend(values.iter().map(|(cluster, ..)| (AT, *cluster, super::super::COMMANDS, numbers(*cluster))));
        said.push((AT, cluster::DESCRIPTOR, 0, Value::List(kinds)));
        Values::of(&said)
    }

    fn all() -> Vec<Row> {
        use DeviceKind::{Climate, Cover, Fan, Light, Lock, Sensor, Switch, Valve};
        let measured = |what: &str, value: f64, unit: &str| {
            let base = row(Sensor, what, "", &[]);
            Row { value: Some(value), unit: Some(unit.into()), state: None, is_on: None, ..base }
        };
        let modes = ["off", "auto", "cool", "heat", "dry", "fan"].map(str::to_owned).to_vec();
        let limits = DeviceDetails { least: Some(10.), most: Some(31.), step: Some(0.5), ..DeviceDetails::default() };
        let heater = Row {
            value: Some(20.5),
            unit: Some("°C".into()),
            target: Some(21.5),
            details: limits.clone(),
            ..row(Climate, "", "heating", &["target"])
        };
        let pump = Row {
            mode: Some("heat".into()),
            details: DeviceDetails { modes, ..limits },
            ..Row { can: ["on", "off", "target", "mode"].map(str::to_owned).to_vec(), ..heater.clone() }
        };
        let white = DeviceDetails { warmth: Some(2700.), warmest: Some(2200.), coolest: Some(6500.), ..DeviceDetails::default() };
        let red = DeviceDetails { color: Some("#ff0000".into()), ..DeviceDetails::default() };
        let battery = DeviceDetails { battery: Some(85.), ..DeviceDetails::default() };
        vec![
            row(Light, "", "on", &["on", "off"]),
            Row { level: Some(40.), ..row(Light, "", "on", &["on", "off", "level"]) },
            Row { level: Some(80.), details: white, ..row(Light, "", "on", &["on", "off", "level", "warmth"]) },
            Row { level: Some(80.), details: red, ..row(Light, "", "on", &["on", "off", "level", "color"]) },
            row(Switch, "outlet", "off", &["on", "off"]),
            Row { level: Some(30.), ..row(Cover, "shade", "open", &["open", "close", "stop", "level"]) },
            Row { level: Some(0.), ..row(Cover, "curtain", "closed", &["open", "close", "stop", "level"]) },
            row(Lock, "", "locked", &["lock", "unlock"]),
            heater,
            Row { mode: Some("cool".into()), state: Some("cooling".into()), ..pump.clone() },
            pump,
            Row { level: Some(50.), ..row(Fan, "", "on", &["on", "off", "level"]) },
            row(Valve, "", "open", &["open", "close"]),
            row(Sensor, "door", "open", &[]),
            row(Sensor, "door", "closed", &[]),
            row(Sensor, "moisture", "wet", &[]),
            Row { details: battery, ..row(Sensor, "motion", "detected", &[]) },
            row(Sensor, "smoke", "detected", &[]),
            row(Sensor, "carbon_monoxide", "clear", &[]),
            measured("temperature", -3.25, "°C"),
            measured("humidity", 41.5, "%"),
            measured("pressure", 101.3, "kPa"),
            measured("illuminance", 320., "lx"),
        ]
    }

    #[test]
    fn other_apps_see_what_the_hub_shows() {
        for row in all() {
            let seen = rows(Uuid::nil(), "Hub", &told(&row), true);
            let [seen] = seen.as_slice() else { panic!("{row:?} looks like {seen:?}") };
            let of = |row: &Row| (row.name.clone(), row.kind, row.state.clone(), row.is_on, row.level, row.value);
            assert_eq!(of(seen), of(&row));
            let of = |row: &Row| (row.target, row.details.battery, row.details.color.clone());
            assert_eq!(of(seen), of(&row));
            // One that only heats has no modes here, and always one there.
            assert!(row.mode.is_none() || seen.mode == row.mode, "{row:?} looks like {seen:?}");
            let has = |command: &String| seen.can.contains(command) || *command == "on";
            assert!(row.can.iter().all(has), "{row:?} can do less: {seen:?}");
        }
    }

    #[test]
    fn what_somebody_wants_there_happens_here() {
        let examples = [("level", "55"), ("target", "19.5"), ("mode", "\"cool\""), ("warmth", "4000"), ("color", "\"#00ff00\"")];
        for row in all() {
            let values = told(&row);
            for name in &row.can {
                let to = examples.iter().find(|(known, _)| known == name).map(|(_, to)| serde_json::from_str(to).unwrap());
                let command = Command { name: name.clone(), to: to.unwrap_or_default() };
                let wants = orders(&values, AT, &command, false).into_iter().map(|order| match order {
                    Order::Command { cluster, command, fields, .. } => (cluster, Wants::Command(command, fields)),
                    Order::Write(Attribute { cluster, attribute, .. }, value) => (cluster, Wants::Setting(attribute, value)),
                });
                let done: Vec<_> = wants.flat_map(|(at, wants)| wanted(&row, at, &wants, Timestamp::UNIX_EPOCH)).collect();
                let is_same = |one: &Command| match (one.to.as_f64(), command.to.as_f64()) {
                    (Some(to), Some(other)) => one.name == *name && (to - other).abs() < 10.,
                    // There it goes on by heating or cooling.
                    _ if row.kind == DeviceKind::Climate && name == "on" => ["on", "mode"].contains(&one.name.as_str()),
                    _ => one.name == *name && one.to == command.to,
                };
                assert!(done.iter().any(is_same), "{command:?} became {done:?} for {row:?}");
            }
        }
    }

    #[test]
    fn nothing_surprising_happens() {
        let now = Timestamp::UNIX_EPOCH;
        let fields = |fields: &[(u8, u64)]| Value::Struct(fields.iter().map(|(at, one)| (*at, Value::Uint(*one))).collect());
        let lamp = Row { level: Some(50.), ..row(DeviceKind::Light, "", "off", &["on", "off", "level"]) };
        let dim = Wants::Command(0, fields(&[(0, 200)]));
        assert_eq!(wanted(&lamp, cluster::LEVEL, &dim, now), [], "a lamp that is off stays off");
        let scene = row(DeviceKind::Scene, "", "", &["run"]);
        assert_eq!(wanted(&scene, cluster::ON_OFF, &Wants::Command(1, Value::NOTHING), now), [Command::new("run")]);
        assert_eq!(wanted(&scene, cluster::ON_OFF, &Wants::Command(0, Value::NOTHING), now), []);
        // Water for ten minutes ends after ten minutes.
        let valve = row(DeviceKind::Valve, "", "closed", &["open", "close"]);
        let close = Command::new("close").later(now + SignedDuration::from_mins(10));
        let open = Wants::Command(0, fields(&[(0, 600)]));
        assert_eq!(wanted(&valve, cluster::VALVE, &open, now), [Command::new("open"), close]);
        // Warmer than it can get is as warm as it gets.
        let details = DeviceDetails { least: Some(16.), most: Some(31.), ..DeviceDetails::default() };
        let heater = Row { target: Some(30.), details, ..row(DeviceKind::Climate, "", "heating", &["target"]) };
        let hot = Wants::Setting(0x12, Value::Int(5000));
        assert_eq!(wanted(&heater, cluster::THERMOSTAT, &hot, now), [Command::to("target", 31.)]);
        assert_eq!(bridged(AT, &row(DeviceKind::Vacuum, "", "docked", &["start"]), "Robot"), None);
    }
}
