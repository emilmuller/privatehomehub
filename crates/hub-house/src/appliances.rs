//! Lamps, heaters and everything else that isn't smart itself, but that a plug or smart bulbs control.
//!
//! The hub says which ones there are, and they are kept here, so that they work without it. Next to the guests each has a
//! name in code and a history of its own. How one is comes from its parts (`hub_automations::appliance`): whenever one of
//! them changes, so does the appliance. What people want from it, its parts do. What automations want is split up in the
//! engine, because a part that is offline has to hear it later.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use futures::future::join_all;
use hub_automations::{Told, appliance};
use hub_house_line::{Appliance, Guest, News, Row};
use hub_protocol::house::{Command, Contact, ContactState, DeviceKind, Fact, LATER, Role, roles};
use jiff::Timestamp;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

use crate::{
    SmartHome, SmartHomeError,
    automations::told,
    guests::{Known, Visitor, says},
    home::{Device, part_of, refused},
};

/// A bulb whose plug has just been turned on is back in the network within this time.
const STARTS_WITHIN: Duration = Duration::from_secs(60);
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// Three bulbs go off one after the other, and a lamp goes off once. It waits this long for the last one.
const SETTLES_WITHIN: Duration = Duration::from_secs(1);

type Devices = BTreeMap<Uuid, Device>;
type Guests = BTreeMap<Uuid, Visitor>;

/// What it is, without how it is.
fn blank(one: &Appliance) -> Row {
    let mut row = Row {
        key: Appliance::key(one.id),
        name: one.name.clone(),
        kind: one.kind,
        what: one.what.clone(),
        ..Row::default()
    };
    (row.details.inside, row.details.made_of) = (Some(one.id), Some(one.parts.clone()));
    row
}

fn row_of(key: &str, devices: &Devices, guests: &Guests) -> Option<Row> {
    let (id, _) = part_of(key)?;
    match devices.get(&id) {
        Some(device) => device.rows.iter().find(|row| row.key == key).cloned(),
        None => guests.get(&id).filter(|guest| guest.known.appliance.is_none()).map(Visitor::row),
    }
}

impl Visitor {
    fn begin(one: Appliance, at: Timestamp) -> Self {
        let guest = Guest { id: one.id, row: blank(&one), through: String::new() };
        Self::new(Known { guest, added_at: at, in_code: None, appliance: Some(one), player: None }, at)
    }

    fn made_of(&self) -> Vec<&Row> {
        appliance::made_of(&self.known.guest.row, |key| self.parts.get(key))
    }

    /// The part with this key is offline because its plug has only just been turned on, or is about to be.
    fn starts(&self, key: &str) -> bool {
        let (parts, row) = (self.made_of(), &self.known.guest.row);
        let all = roles(row.kind, &parts.iter().map(|part| part.kind).collect::<Vec<_>>());
        let waits = |(part, role): (&&Row, &Role)| part.key == key && *role == Role::Main && !part.reachable;
        parts.iter().zip(&all).any(waits)
            && (appliance::is_without_power(row, &parts)
                || self.power_since.is_some_and(|since| since.elapsed() < STARTS_WITHIN))
    }

    /// Whether all parts have done what they were told, or had the time for it.
    fn is_settled(&mut self) -> bool {
        let is_due = |key: &str, command: &Command| {
            self.parts.get(key).is_some_and(|part| part.reachable && !appliance::has_done(part, command))
        };
        self.waits_for.retain(|key, (command, since)| since.elapsed() < SETTLES_WITHIN && is_due(key, command));
        self.waits_for.is_empty()
    }

    /// How people can see what it hangs on.
    pub fn contact(&self, since: Timestamp, heard: Option<Timestamp>) -> Contact {
        let (parts, is_there) = (self.made_of(), self.known.guest.row.reachable);
        let names = |parts: Vec<&&Row>| parts.iter().map(|part| part.name.as_str()).collect::<Vec<_>>().join(", ");
        let problem = match is_there {
            true => None,
            false if parts.is_empty() => Some("No device controls it. Choose a smart plug or bulb for it.".into()),
            false => Some(format!("{} can't be reached", names(parts.iter().filter(|part| !part.reachable).collect()))),
        };
        Contact {
            state: match is_there {
                true => ContactState::Connected,
                false if parts.is_empty() => ContactState::Missing,
                false => ContactState::Silent,
            },
            since,
            heard,
            failed: 0,
            problem,
            way: (!parts.is_empty())
                .then(|| Fact::new("Controlled by", names(parts.iter().collect())))
                .into_iter()
                .collect(),
        }
    }
}

impl SmartHome {
    /// These are all appliances that there are from now on.
    pub fn set_appliances(&self, all: Vec<Appliance>) -> Result<(), SmartHomeError> {
        let at = Timestamp::now();
        let mut devices = self.0.devices.lock();
        let mut guests = self.0.guests.all.lock();
        let (mut heard, mut new): (BTreeSet<Uuid>, Vec<Uuid>) = Default::default();
        let is_gone = |(id, one): &(&Uuid, &Visitor)| {
            one.known.appliance.is_some() && all.iter().all(|appliance| appliance.id != **id)
        };
        let gone: Vec<Uuid> = guests.iter().filter(is_gone).map(|(id, _)| *id).collect();
        self.0.store.forget_guests(&gone)?;
        for id in &gone {
            let Some(one) = guests.remove(id) else { continue };
            // An automation about it goes on with what it was made of.
            let in_code = one.known.in_code.filter(|name| self.0.rules.uses(name));
            if let (Some(name), Some(part)) = (in_code, only_part(one.known.appliance.as_ref(), &devices, &guests)) {
                call(part, Some(name), &mut devices, &mut guests);
                heard.insert(part);
            }
            self.0.history.silent(&id.to_string(), at);
            self.tell(News::Gone { keys: vec![Appliance::key(*id)] });
        }
        for one in all {
            let id = one.id;
            if !guests.contains_key(&id) {
                new.push(id);
                guests.insert(id, Visitor::begin(one.clone(), at));
            }
            let only = only_part(Some(&one), &devices, &guests);
            heard.extend(only.and_then(|part| self.pass_name(part, id, &mut devices, &mut guests)));
            let rows = one.parts.iter().filter_map(|key| row_of(key, &devices, &guests));
            let parts: BTreeMap<String, Row> = rows.map(|row| (row.key.clone(), row)).collect();
            let Some(visitor) = guests.get_mut(&id) else { continue };
            (visitor.parts, visitor.known.appliance, visitor.is_new) = (parts, Some(one), true);
            if self.see_appliance(visitor, at) || new.contains(&id) {
                heard.insert(id);
            }
        }
        // All at once, so that an automation about a plug is about the lamp on it from one moment to the next.
        let heard = heard.iter().filter_map(|id| match devices.get(id) {
            Some(device) => told(device),
            None => guests.get(id).and_then(Visitor::told),
        });
        self.0.rules.replace(&gone, heard.collect());
        self.0.store.keep(&devices.values().map(|device| &device.known).collect::<Vec<_>>())?;
        self.0.store.keep_guests(&guests.values().map(|guest| &guest.known).collect::<Vec<_>>())?;
        drop(guests);
        self.name_in_code(&devices);
        drop(devices);
        new.into_iter().for_each(|id| self.bring_past(id));
        Ok(())
    }

    /// The name in code of a plug belongs to the lamp on it, if automations use it or if both are called the same. The plug
    /// gets another one. Returns the plug if that is so.
    fn pass_name(&self, part: Uuid, to: Uuid, devices: &mut Devices, guests: &mut Guests) -> Option<Uuid> {
        let (row, in_code) = match devices.get(&part) {
            Some(device) => (device.rows.first()?, device.known.in_code.clone()?),
            None => guests.get(&part).and_then(|guest| Some((&guest.known.guest.row, guest.known.in_code.clone()?)))?,
        };
        let known = &guests.get(&to)?.known;
        let has_own = known.in_code.as_ref().is_some_and(|name| self.0.rules.uses(name));
        let is_same = known.in_code.is_none() && known.guest.row.name == row.name;
        if has_own || !(self.0.rules.uses(&in_code) || is_same) {
            return None;
        }
        let what = if row.kind == DeviceKind::Light { "Bulb" } else { "Plug" };
        let taken: BTreeSet<&String> = devices
            .values()
            .filter_map(|device| device.known.in_code.as_ref())
            .chain(guests.values().filter_map(|guest| guest.known.in_code.as_ref()))
            .collect();
        // Such as `treePlug` for the plug of a `tree`, and `windowPlug2` for a `windowPlug`.
        let base = if in_code.ends_with(what) { in_code.clone() } else { format!("{in_code}{what}") };
        let mut names = std::iter::once(base.clone()).chain((2..).map(|number| format!("{base}{number}")));
        let other = names.find(|name| !taken.contains(name) && !self.0.rules.uses(name));
        call(part, other, devices, guests);
        call(to, Some(in_code), devices, guests);
        Some(part)
    }

    /// Looks how an appliance is now, and says so if that is different.
    pub(crate) fn see_appliance(&self, visitor: &mut Visitor, at: Timestamp) -> bool {
        let Some(one) = &visitor.known.appliance else { return false };
        let (id, blank, parts) = (one.id, blank(one), &visitor.parts);
        let made_of = appliance::made_of(&blank, |key| parts.get(key));
        let has_power = !appliance::is_without_power(&blank, &made_of);
        let mut row = appliance::see(&blank, &made_of);
        row.details.graph = says(&row).first().map(|one| one.key.to_owned());
        if !row.can.is_empty() {
            row.can.push(LATER.into());
            row.details.later = visitor.comes();
        }
        visitor.power_since = match visitor.has_power {
            false if has_power => Some(Instant::now()),
            _ => visitor.power_since.filter(|_| has_power),
        };
        visitor.has_power = has_power;
        if visitor.known.guest.row == row {
            return false;
        }
        self.is_now(visitor, Guest { id, row: row.clone(), through: String::new() }, at);
        self.tell(News::Changed { rows: vec![row] });
        true
    }

    /// Some rows are like this now, and some are gone. Returns what automations have to hear of the appliances with them.
    pub(crate) fn parts_are_now(&self, guests: &mut Guests, rows: &[Row], gone: &[String], at: Timestamp) -> Vec<Told> {
        let mut heard = Vec::new();
        for visitor in guests.values_mut() {
            let Some(one) = &visitor.known.appliance else { continue };
            let mut is_other = false;
            for row in rows.iter().filter(|row| one.parts.contains(&row.key)) {
                is_other |= visitor.parts.insert(row.key.clone(), row.clone()).as_ref() != Some(row);
            }
            for key in gone {
                is_other |= visitor.parts.remove(key).is_some();
            }
            if is_other && visitor.is_settled() && self.see_appliance(visitor, at) {
                heard.extend(visitor.told());
            }
        }
        heard
    }

    /// A part is about to hear this. Until it has done so, and the others as well, the appliance stays as it is, because
    /// nobody is to see that two of its three bulbs are off already. An automation would take that for how it is now.
    pub(crate) fn expect(&self, part: &str, command: &Command) {
        let mut guests = self.0.guests.all.lock();
        let mut waits = false;
        for visitor in guests.values_mut() {
            let is_due = |row: &Row| row.reachable && !appliance::has_done(row, command);
            if visitor.parts.len() > 1 && visitor.parts.get(part).is_some_and(is_due) {
                let since = visitor.waits_for.get(part).map_or_else(Instant::now, |(_, since)| *since);
                visitor.waits_for.insert(part.into(), (command.clone(), since));
                waits = true;
            }
        }
        if waits {
            let home = self.clone();
            tokio::spawn(async move {
                sleep(SETTLES_WITHIN).await;
                home.settle(None);
            });
        }
    }

    /// Looks at the appliances again that have waited long enough, or whose part `failed`.
    pub(crate) fn settle(&self, failed: Option<&str>) {
        let mut guests = self.0.guests.all.lock();
        let mut heard = Vec::new();
        for visitor in guests.values_mut().filter(|visitor| !visitor.waits_for.is_empty()) {
            failed.and_then(|part| visitor.waits_for.remove(part));
            if visitor.is_settled() && self.see_appliance(visitor, Timestamp::now()) {
                heard.extend(visitor.told());
            }
        }
        drop(guests);
        self.0.rules.hear(heard);
    }

    /// When the program starts. Nobody knows yet how the parts are.
    pub(crate) fn assemble(&self) {
        let devices = self.0.devices.lock();
        let mut guests = self.0.guests.all.lock();
        let of =
            |visitor: &Visitor| visitor.known.appliance.iter().flat_map(|one| one.parts.clone()).collect::<Vec<_>>();
        let keys: BTreeSet<String> = guests.values().flat_map(of).collect();
        let rows: Vec<Row> = keys.iter().filter_map(|key| row_of(key, &devices, &guests)).collect();
        self.parts_are_now(&mut guests, &rows, &[], Timestamp::now());
    }

    /// Somebody wants something from an appliance. None if this is the row of something else.
    pub(crate) async fn order_appliance(
        &self,
        row: &str,
        command: &Command,
        by: &'static str,
    ) -> Option<Result<(), SmartHomeError>> {
        let (now, later) = {
            let guests = self.0.guests.all.lock();
            let visitor =
                part_of(row).and_then(|(id, _)| guests.get(&id)).filter(|one| one.known.appliance.is_some())?;
            let (row, parts) = (&visitor.known.guest.row, visitor.made_of());
            let Some(all) = appliance::split_now(row, &parts, command, true) else {
                let why = if parts.is_empty() { "isn't controlled by any device" } else { "can't do this" };
                return Some(refused(format!("{} {why}", row.name)));
            };
            all.into_iter().partition::<Vec<_>, _>(|(key, _)| !visitor.starts(key))
        };
        // A plug before the bulbs behind it, which aren't there yet.
        let mut done: Vec<Result<(), SmartHomeError>> = Vec::new();
        if later.is_empty() {
            done.extend(join_all(now.iter().map(|(part, command)| self.order_by(part, command, false, by))).await);
        } else {
            for (part, command) in &now {
                done.push(self.order_by(part, command, false, by).await);
            }
            if done.iter().all(Result::is_ok) {
                let home = self.clone();
                tokio::spawn(async move {
                    join_all(later.iter().map(|(part, command)| home.order_by(part, command, false, by))).await
                });
            }
        }
        let is_done = done.is_empty() || done.iter().any(Result::is_ok);
        let done = if is_done { Ok(()) } else { done.into_iter().next().unwrap_or(Ok(())) };
        self.remember(row, command, by, done.as_ref().err().map(ToString::to_string).as_deref());
        if done.is_ok() {
            self.0.rules.by_hand(row, command);
        }
        Some(done)
    }

    /// Returns when a part has had the time to start after its plug was turned on.
    pub(crate) async fn wait_for_power(&self, row: &str) {
        let until = Instant::now() + STARTS_WITHIN;
        while self.0.guests.all.lock().values().any(|visitor| visitor.starts(row)) && Instant::now() < until {
            sleep(LOOK_EVERY).await;
        }
    }
}

/// The device that an appliance is made of, if that is a single one and nothing else is in it.
fn only_part(one: Option<&Appliance>, devices: &Devices, guests: &Guests) -> Option<Uuid> {
    let [key] = &one?.parts[..] else { return None };
    let (id, _) = part_of(key)?;
    match devices.get(&id) {
        Some(device) => (device.rows.len() == 1).then_some(id),
        None => guests.get(&id).filter(|guest| guest.known.appliance.is_none()).map(|_| id),
    }
}

/// Gives a device another name in code.
fn call(id: Uuid, name: Option<String>, devices: &mut Devices, guests: &mut Guests) {
    if let Some(device) = devices.get_mut(&id) {
        device.known.in_code = name;
    } else if let Some(guest) = guests.get_mut(&id) {
        guest.known.in_code = name;
    }
}
