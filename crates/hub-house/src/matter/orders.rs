//! What to tell a Matter device so that it does what a person wants.

use std::time::Duration;

use hub_matter::{Attribute, Value};
use hub_protocol::house::Command;

use super::{Values, cluster, color, face::thermostat_modes};

/// One thing to tell a device.
#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    Command {
        endpoint: u16,
        cluster: u32,
        command: u32,
        fields: Value,
        /// Has to be confirmed at once, as locks want it.
        is_timed: bool,
    },
    Write(Attribute, Value),
}

/// Changes how a lamp looks also while it's off, so that it comes on with the right color.
/// The options begin at this field.
fn also_when_off(first: u8) -> [(u8, Value); 2] {
    [(first, Value::Uint(1)), (first + 1, Value::Uint(1))]
}

fn number(value: f64) -> Value {
    Value::Uint(value.round().max(0.) as u64)
}

/// What to tell the device, one after the other, so that this part of it does the command. Nothing if it can't. A lamp that
/// `stays_off` only hears how it should look once it's on.
pub fn orders(values: &Values, endpoint: u16, command: &Command, stays_off: bool) -> Vec<Order> {
    let mut orders = wishes(values, endpoint, command, stays_off);
    orders.retain(|order| match order {
        Order::Command { cluster, .. } | Order::Write(Attribute { cluster, .. }, _) => values.has(endpoint, *cluster),
    });
    orders
}

/// Has a part that is on turn itself off after this time, unless it hears this again until then. None if it can't.
pub fn stays_on(values: &Values, endpoint: u16, time: Duration) -> Option<Order> {
    /// It can count down.
    const LIGHTING: u32 = 0;
    const ON_WITH_TIMED_OFF: u32 = 0x42;
    let part = Part { values, endpoint, stays_off: false };
    values.can(endpoint, cluster::ON_OFF, LIGHTING).then(|| {
        // In tenths of a second.
        let time = (time.as_secs() * 10).min(0xFFFE);
        // The first one says that one that is off stays off.
        let fields = [(0, 1), (1, time), (2, 0)].map(|(field, value)| (field, Value::Uint(value)));
        part.tell(cluster::ON_OFF, ON_WITH_TIMED_OFF, Value::Struct(fields.to_vec()))
    })
}

/// The same, for a device that has whatever it needs for that.
fn wishes(values: &Values, endpoint: u16, command: &Command, stays_off: bool) -> Vec<Order> {
    let part = Part { values, endpoint, stays_off };
    let to = command.to.as_f64().unwrap_or_default();
    let has = |cluster| values.has(endpoint, cluster);
    match command.name.as_str() {
        "on" => part.switch(true),
        "off" => part.switch(false),
        "level" => part.level(to),
        "target" => part.target(to),
        "mode" => part.mode(command.to.as_str().unwrap_or_default()),
        "warmth" => {
            let mireds = 1e6 / to.max(1.);
            let mut orders = vec![part.color(0xA, vec![number(mireds), Value::Uint(0)])];
            orders.extend(part.wake());
            orders
        }
        "color" => part.paint(command.to.as_str().unwrap_or_default()),
        "lock" => vec![part.timed(cluster::LOCK, 0, Value::NOTHING)],
        "unlock" => vec![part.timed(cluster::LOCK, 1, Value::NOTHING)],
        "open" if has(cluster::CLOSURE) => {
            vec![part.timed(cluster::CLOSURE, 1, Value::Struct(vec![(0, Value::Uint(1))]))]
        }
        "close" if has(cluster::CLOSURE) => {
            vec![part.timed(cluster::CLOSURE, 1, Value::Struct(vec![(0, Value::Uint(0))]))]
        }
        "open" if has(cluster::VALVE) => vec![part.tell(cluster::VALVE, 0, Value::NOTHING)],
        "close" if has(cluster::VALVE) => vec![part.tell(cluster::VALVE, 1, Value::NOTHING)],
        "open" => vec![part.tell(cluster::COVER, 0, Value::NOTHING)],
        "close" => vec![part.tell(cluster::COVER, 1, Value::NOTHING)],
        "stop" if has(cluster::CLOSURE) => vec![part.tell(cluster::CLOSURE, 0, Value::NOTHING)],
        "stop" if has(cluster::OPERATION) => vec![part.tell(cluster::OPERATION, 1, Value::NOTHING)],
        "stop" => vec![part.tell(cluster::COVER, 2, Value::NOTHING)],
        "play" => vec![part.tell(cluster::PLAYBACK, 0, Value::NOTHING)],
        "previous" => vec![part.tell(cluster::PLAYBACK, 4, Value::NOTHING)],
        "next" => vec![part.tell(cluster::PLAYBACK, 5, Value::NOTHING)],
        "pause" => {
            let known = [(cluster::PLAYBACK, 1), (cluster::VACUUM, 0), (cluster::OPERATION, 0)];
            let known = known.into_iter().find(|(cluster, _)| has(*cluster));
            known.map(|(cluster, command)| part.tell(cluster, command, Value::NOTHING)).into_iter().collect()
        }
        "start" => part.start(),
        "dock" => vec![part.tell(cluster::VACUUM, 0x80, Value::NOTHING)],
        _ => Vec::new(),
    }
}

struct Part<'a> {
    values: &'a Values,
    endpoint: u16,
    stays_off: bool,
}

impl Part<'_> {
    fn tell(&self, cluster: u32, command: u32, fields: Value) -> Order {
        Order::Command { endpoint: self.endpoint, cluster, command, fields, is_timed: false }
    }

    fn timed(&self, cluster: u32, command: u32, fields: Value) -> Order {
        Order::Command { endpoint: self.endpoint, cluster, command, fields, is_timed: true }
    }

    fn write(&self, cluster: u32, attribute: u32, value: Value) -> Order {
        Order::Write(Attribute { endpoint: self.endpoint, cluster, attribute }, value)
    }

    fn has(&self, cluster: u32) -> bool {
        self.values.has(self.endpoint, cluster)
    }

    fn int(&self, cluster: u32, attribute: u32) -> Option<i64> {
        self.values.int(self.endpoint, cluster, attribute)
    }

    fn switch(&self, on: bool) -> Vec<Order> {
        if self.has(cluster::ON_OFF) {
            return vec![self.tell(cluster::ON_OFF, on.into(), Value::NOTHING)];
        }
        if self.has(cluster::FAN) {
            // 4 is on, and the fan chooses how fast.
            return vec![self.write(cluster::FAN, 0, Value::Uint(if on { 4 } else { 0 }))];
        }
        if self.has(cluster::THERMOSTAT) {
            return self.mode(if on { "heat" } else { "off" });
        }
        Vec::new()
    }

    /// From 0 to 100.
    fn level(&self, to: f64) -> Vec<Order> {
        if self.has(cluster::COVER) {
            // Matter wants to know how far closed it should be, in hundredths of a percent.
            let closed = number((100. - to) * 100.);
            return vec![self.tell(cluster::COVER, 5, Value::Struct(vec![(0, closed)]))];
        }
        if self.has(cluster::FAN) {
            return vec![self.write(cluster::FAN, 2, number(to))];
        }
        // 1 is as dark as it gets, and nothing is off.
        if to <= 0. && self.has(cluster::ON_OFF) && !self.stays_off {
            return self.switch(false);
        }
        let level = number((to * 2.54).clamp(1., 254.));
        if self.stays_off {
            let fields = [(0, level), (1, Value::Uint(0))].into_iter().chain(also_when_off(2));
            return vec![self.tell(cluster::LEVEL, 0, Value::Struct(fields.collect()))];
        }
        let fields = vec![(0, level), (1, Value::Uint(0)), (2, Value::Uint(0)), (3, Value::Uint(0))];
        // It turns on a lamp as well. A speaker only gets louder.
        let command = if self.has(cluster::PLAYBACK) { 0 } else { 4 };
        vec![self.tell(cluster::LEVEL, command, Value::Struct(fields))]
    }

    fn target(&self, to: f64) -> Vec<Order> {
        let modes = thermostat_modes(self.values, self.endpoint);
        let mode = self.int(cluster::THERMOSTAT, 0x1C);
        let cools = mode == Some(3) || !modes.iter().any(|(number, _)| *number == 4);
        let hundredths = Value::Int((to * 100.).round() as i64);
        vec![self.write(cluster::THERMOSTAT, if cools { 0x11 } else { 0x12 }, hundredths)]
    }

    fn mode(&self, to: &str) -> Vec<Order> {
        if self.has(cluster::MODE_SELECT) {
            let options = self.values.list(self.endpoint, cluster::MODE_SELECT, 2);
            let option = options.iter().find(|option| option.field(0).and_then(Value::as_text) == Some(to));
            let Some(mode) = option.and_then(|option| option.field(1)) else { return Vec::new() };
            return vec![self.tell(cluster::MODE_SELECT, 0, Value::Struct(vec![(0, mode.clone())]))];
        }
        let known = thermostat_modes(self.values, self.endpoint);
        let Some((number, _)) = known.into_iter().find(|(_, name)| *name == to) else { return Vec::new() };
        vec![self.write(cluster::THERMOSTAT, 0x1C, Value::Uint(number.unsigned_abs()))]
    }

    fn color(&self, command: u32, fields: Vec<Value>) -> Order {
        let count = fields.len() as u8;
        let fields = (0..).zip(fields);
        self.tell(cluster::COLOR, command, Value::Struct(fields.chain(also_when_off(count)).collect()))
    }

    /// Turns a lamp on that is off.
    fn wake(&self) -> Option<Order> {
        let is_off = self.values.yes(self.endpoint, cluster::ON_OFF, 0) == Some(false);
        (is_off && !self.stays_off).then(|| self.tell(cluster::ON_OFF, 1, Value::NOTHING))
    }

    fn paint(&self, hex: &str) -> Vec<Order> {
        const HUE: i64 = 1;
        let has = self.int(cluster::COLOR, 0x400A).unwrap_or(HUE);
        let order = if has & 8 != 0 {
            let Some((x, y)) = color::xy_of(hex) else { return Vec::new() };
            self.color(7, vec![number(x * 65536.), number(y * 65536.), Value::Uint(0)])
        } else {
            let Some((hue, share)) = color::hue_of(hex) else { return Vec::new() };
            let (hue, share) = (number((hue / 360. * 254.).min(254.)), number(share * 254.));
            self.color(6, vec![hue, share, Value::Uint(0)])
        };
        [order].into_iter().chain(self.wake()).collect()
    }

    fn start(&self) -> Vec<Order> {
        const PAUSED: i64 = 2;
        /// What the standard calls a mode in which a vacuum cleans.
        const CLEANING: i64 = 0x4001;
        if self.has(cluster::OPERATION) {
            let is_paused = self.int(cluster::OPERATION, 4) == Some(PAUSED);
            return vec![self.tell(cluster::OPERATION, if is_paused { 3 } else { 2 }, Value::NOTHING)];
        }
        if self.int(cluster::VACUUM, 4) == Some(PAUSED) {
            return vec![self.tell(cluster::VACUUM, 3, Value::NOTHING)];
        }
        let modes = self.values.list(self.endpoint, cluster::VACUUM_MODE, 0);
        let cleans = |mode: &&Value| {
            let tags = mode.field(2).and_then(Value::as_list).unwrap_or_default();
            tags.iter().any(|tag| tag.field(1).and_then(Value::as_int) == Some(CLEANING))
        };
        let Some(mode) = modes.iter().find(cleans).and_then(|mode| mode.field(1)) else { return Vec::new() };
        vec![self.tell(cluster::VACUUM_MODE, 0, Value::Struct(vec![(0, mode.clone())]))]
    }
}
