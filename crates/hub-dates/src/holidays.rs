//! Public holidays, from the open source project `holidays`. `tools/update_holidays.py` refreshes them.

use std::{collections::BTreeMap, io::Read, sync::LazyLock};

use hub_protocol::calendar::Country;
use jiff::civil::Date;
use serde::Deserialize;

#[derive(Deserialize)]
struct Entry {
    name: String,
    days: Vec<Holiday>,
    #[serde(default)]
    regions: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Holiday {
    pub day: Date,
    /// In the language of the country.
    pub local_name: String,
    pub english_name: String,
}

static COUNTRIES: LazyLock<BTreeMap<String, Entry>> = LazyLock::new(|| {
    let mut text = String::new();
    let packed = include_bytes!("../data/holidays.json.gz");
    let unpacked = flate2::read::GzDecoder::new(packed.as_slice()).read_to_string(&mut text);
    unpacked.ok().and_then(|_| serde_json::from_str(&text).ok()).unwrap_or_default()
});

pub fn countries() -> Vec<Country> {
    let mut countries: Vec<_> = COUNTRIES
        .iter()
        .map(|(code, entry)| Country {
            code: code.clone(),
            name: entry.name.clone(),
            regions: entry.regions.iter().map(|(code, region)| (code.clone(), region.name.clone())).collect(),
        })
        .collect();
    countries.sort_by(|a, b| a.name.cmp(&b.name));
    countries
}

pub fn exists(country: &str, region: Option<&str>) -> bool {
    COUNTRIES.get(country).is_some_and(|entry| region.is_none_or(|region| entry.regions.contains_key(region)))
}

/// The holidays from `from` up to but not including `to`, in order.
pub fn between(country: &str, region: Option<&str>, from: Date, to: Date) -> Vec<Holiday> {
    let Some(entry) = COUNTRIES.get(country) else { return vec![] };
    let region = region.and_then(|region| entry.regions.get(region));
    let days = entry.days.iter().chain(region.iter().flat_map(|region| &region.days));
    let mut found: Vec<_> = days.filter(|holiday| holiday.day >= from && holiday.day < to).cloned().collect();
    found.sort_by_key(|holiday| holiday.day);
    found
}
