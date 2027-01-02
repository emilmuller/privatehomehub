//! What electricity costs at home, for the automations, and how much of it each device used.
//!
//! The hub knows what the home pays, and says what each hour costs and did cost. How much a device used is in the history:
//! either it has a meter that counts, or it says how much it takes right now.

use std::collections::BTreeMap;

use hub_automations::{PriceSpan as Span, Prices};
use hub_history::{HistoryError, Series};
use hub_house_line::Used;
use hub_matter::Attribute;
use hub_protocol::{electricity::PriceSpan, house::MOST_COLUMNS};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{SmartHome, SmartHomeError, home::symbol, store::Store};

const ELECTRICITY: &str = "electricity";
/// Automations compare the hours of a day. What was before only counts for those that live through last week once more.
const LATELY: SignedDuration = SignedDuration::from_hours(48);

/// As it is in the store.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    currency: String,
    prices: Vec<PriceSpan>,
}

impl From<&Kept> for Prices {
    fn from(kept: &Kept) -> Self {
        let span = |one: &PriceSpan| Span {
            from: one.from.as_millisecond(),
            until: one.until.as_millisecond(),
            price: one.price(),
        };
        Self { currency: kept.currency.clone(), prices: kept.prices.iter().map(span).collect() }
    }
}

/// What the hub said last.
pub(crate) fn kept(store: &Store) -> Result<Prices, SmartHomeError> {
    Ok((&store.rules::<Kept>(ELECTRICITY)?.unwrap_or_default()).into())
}

/// Those that matter to automations now.
pub(crate) fn lately(all: &Prices) -> Prices {
    let since = (Timestamp::now() - LATELY).as_millisecond();
    let prices = all.prices.iter().filter(|span| span.until > since).copied().collect();
    Prices { currency: all.currency.clone(), prices }
}

/// How a device says what it uses.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Says {
    /// It counts, and a kilowatt-hour is so many of what it counts.
    Counts(f64),
    /// What it takes right now, and a kilowatt is so many of that.
    Takes(f64),
}

/// What a series says about the use of electricity, and for which part of the device. What goes back into the grid, and
/// what was used lately, have the same units and don't count.
fn says(series: &Series) -> Option<(u16, Says)> {
    const USED: (u32, u32) = (0x91, 1);
    const ACTIVE_POWER: (u32, u32) = (0x90, 8);
    let unit = series.unit.as_deref()?;
    let says = match symbol(unit).as_deref().unwrap_or(unit) {
        "Wh" => Says::Counts(1000.),
        "kWh" => Says::Counts(1.),
        "MWh" => Says::Counts(0.001),
        "mW" => Says::Takes(1_000_000.),
        "W" => Says::Takes(1000.),
        "kW" => Says::Takes(1.),
        _ => return None,
    };
    let Some(at) = attribute(&series.name) else {
        // A guest has one part, with names instead of numbers.
        return ["value", "power"].contains(&series.name.as_str()).then_some((1, says));
    };
    let is_it = (at.cluster, at.attribute) == if matches!(says, Says::Counts(_)) { USED } else { ACTIVE_POWER };
    is_it.then_some((at.endpoint, says))
}

/// A Matter value is called `1/145/1.0`: part, cluster, attribute, and the piece of it.
fn attribute(name: &str) -> Option<Attribute> {
    let mut parts = name.split('/');
    let (endpoint, cluster, attribute) = (parts.next()?, parts.next()?, parts.next()?);
    let attribute = attribute.split('.').next()?;
    Some(Attribute {
        endpoint: endpoint.parse().ok()?,
        cluster: cluster.parse().ok()?,
        attribute: attribute.parse().ok()?,
    })
}

/// The best that each part has: a meter that counts is more exact than what it takes now and then. If a device also says it
/// for all of its parts together, that is enough.
fn best(all: Vec<Series>) -> Vec<(Series, Says)> {
    let mut parts: BTreeMap<u16, (Series, Says)> = BTreeMap::new();
    for series in all {
        let Some((part, says)) = says(&series) else { continue };
        if matches!(says, Says::Counts(_)) || !parts.contains_key(&part) {
            parts.insert(part, (series, says));
        }
    }
    match parts.remove(&0) {
        Some(whole) => vec![whole],
        None => parts.into_values().collect(),
    }
}

impl SmartHome {
    /// What electricity costs from now on, and what it did cost. Without prices, nobody knows.
    pub fn set_electricity(&self, currency: &str, prices: &[PriceSpan]) -> Result<(), SmartHomeError> {
        let kept = Kept { currency: currency.into(), prices: prices.to_vec() };
        let all = Prices::from(&kept);
        // It holds while the hub is gone.
        self.0.store.keep_rules(ELECTRICITY, &kept)?;
        self.run()?.electricity(lately(&all));
        *self.0.rules.electricity.write() = all;
        Ok(())
    }

    /// How much electricity each device used. Those that an automation has made use what their plugs do.
    pub fn used(&self, from: Timestamp, to: Timestamp, columns: u32) -> Result<Vec<Used>, SmartHomeError> {
        let mut devices: Vec<Uuid> = self.0.devices.lock().keys().copied().collect();
        devices.extend(
            self.0.guests.all.lock().iter().filter(|(_, one)| one.known.appliance.is_none()).map(|(id, _)| *id),
        );
        let columns = columns.min(MOST_COLUMNS) as usize;
        let mut all = Vec::new();
        for device in devices {
            let series = best(self.0.history.series(&device.to_string()));
            if series.is_empty() {
                continue;
            }
            let mut used: Vec<Option<f64>> = vec![None; columns];
            for (series, says) in series {
                for (sum, more) in used.iter_mut().zip(self.used_in(&series, says, from, to, columns)?) {
                    *sum = match (*sum, more) {
                        (Some(sum), Some(more)) => Some(sum + more),
                        (one, other) => one.or(other),
                    };
                }
            }
            all.push(Used { device, used });
        }
        Ok(all)
    }

    fn used_in(
        &self,
        series: &Series,
        says: Says,
        from: Timestamp,
        to: Timestamp,
        columns: usize,
    ) -> Result<Vec<Option<f64>>, HistoryError> {
        let history = &self.0.history;
        match says {
            Says::Counts(in_one) => {
                let rises = history.rises(series, from, to, columns)?;
                Ok(rises.into_iter().map(|rise| rise.map(|rise| rise / in_one)).collect())
            }
            Says::Takes(in_one) => {
                let hours = to.duration_since(from).as_secs_f64() / 3600. / columns.max(1) as f64;
                let all = history.graph(series, from, to, columns)?;
                // What goes back into the grid, such as from solar panels on the balcony, wasn't used.
                let used = all
                    .into_iter()
                    .map(|one| one.numbers.map(|numbers| numbers.average.max(0.) * one.known * hours / in_one));
                Ok(used.collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use hub_history::Kind;

    use super::*;

    fn series(name: &str, unit: &str) -> Series {
        Series { device: "plug".into(), name: name.into(), unit: Some(unit.into()), kind: Kind::Holds }
    }

    #[test]
    fn what_a_device_used_comes_from_its_meter() {
        let of = |all: &[(&str, &str)]| {
            let all = best(all.iter().map(|(name, unit)| series(name, unit)).collect());
            all.into_iter().map(|(series, says)| (series.name, says)).collect::<Vec<_>>()
        };
        let plug = [
            ("1/144/8", "watt"),
            ("1/144/4", "volt"),
            ("1/145/1.0", "kilowatt_hour"),
            ("1/145/2.0", "kilowatt_hour"),
            ("1/145/3.0", "kilowatt_hour"),
        ];
        assert_eq!(of(&plug), [("1/145/1.0".into(), Says::Counts(1.))]);
        assert_eq!(of(&plug[..2]), [("1/144/8".into(), Says::Takes(1000.))]);
        // Two sockets in one, and one that also says it for both.
        let two = [("1/144/8", "watt"), ("2/145/1.0", "kilowatt_hour")];
        assert_eq!(of(&two).len(), 2);
        assert_eq!(of(&[two[0], two[1], ("0/145/1.0", "kilowatt_hour")]), [("0/145/1.0".into(), Says::Counts(1.))]);
        // A heat pump that is connected with a plugin, and its thermometer.
        assert_eq!(of(&[("value", "kWh")]), [("value".into(), Says::Counts(1.))]);
        assert_eq!(of(&[("power", "W"), ("value", "°C")]), [("power".into(), Says::Takes(1000.))]);
        assert_eq!(of(&[("value", "°C"), ("target", "°C")]), []);
    }
}
