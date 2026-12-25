//! What the whole country is told at once: the warnings of the Meteorological Institute, and how restless the sun is. The
//! hub finds out by itself what of it matters to a place, so nobody hears which places it follows.

use hub_astronomy::{aurora, magnetic_latitude};
use hub_protocol::weather::{Lights, Warning, WarningLevel};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};

use crate::{
    area::Area,
    met::{Met, Part},
};

const EVERY_FEW_MINUTES: SignedDuration = SignedDuration::from_mins(10);
/// The sun is measured every three hours.
const HOURLY: SignedDuration = SignedDuration::from_hours(1);

/// Whatever is in force anywhere, as it is in its file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Alerts {
    warnings: Part<Vec<Somewhere>>,
    sun: Part<Vec<Restless>>,
}

/// A warning with the places that it is for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Somewhere {
    warning: Warning,
    /// Outlines, with the holes that some of them have. East comes first.
    outlines: Vec<Vec<Vec<[f64; 2]>>>,
}

/// How restless the magnetic field is for three hours.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Restless {
    from: Timestamp,
    kp: f64,
}

impl Alerts {
    /// Whether it is time to ask for something that matters to one of these places.
    pub fn is_due(&self, places: &[Area], now: Timestamp) -> bool {
        let is_due = |next: Timestamp, matters: fn(&Area) -> bool| next <= now && places.iter().any(matters);
        is_due(self.warnings.next, is_covered) || is_due(self.sun.next, sees_lights)
    }

    /// Asks again for what is due and matters to one of these places. Says whether there is anything new.
    pub async fn renew(&mut self, met: &Met, places: &[Area]) -> bool {
        let Self { warnings, sun } = self;
        let warnings = async {
            let address = format!("{}/metalerts/2.0/current.json?lang=en", met.services.met);
            places.iter().any(is_covered) && warnings.renew(met, address, None, EVERY_FEW_MINUTES, read_warnings).await
        };
        let sun = async {
            let address = format!("{}/products/noaa-planetary-k-index-forecast.json", met.services.noaa);
            places.iter().any(sees_lights) && sun.renew(met, address, None, HOURLY, read_sun).await
        };
        let (warnings, sun) = tokio::join!(warnings, sun);
        warnings || sun
    }

    /// The ones for a place that have not ended, the worst first.
    pub fn warnings(&self, area: Area, now: Timestamp) -> Vec<Warning> {
        let all = self.warnings.value.iter().flatten();
        let mut here: Vec<Warning> = all
            .filter(|somewhere| somewhere.warning.until.is_none_or(|until| until > now))
            .filter(|somewhere| somewhere.outlines.iter().any(|outline| is_inside(outline, area)))
            .map(|somewhere| somewhere.warning.clone())
            .collect();
        here.sort_by_key(|warning| (std::cmp::Reverse(warning.level), warning.from));
        here
    }

    /// The lights over a place from now on. Empty where nobody ever sees them.
    pub fn lights(&self, area: Area, now: Timestamp) -> Vec<Lights> {
        if !sees_lights(&area) {
            return vec![];
        }
        let seen = |kp| aurora(kp, area.latitude(), area.longitude());
        let hours = self.sun.value.iter().flatten().filter(|hours| hours.from + Lights::LONG > now);
        let south = magnetic_latitude(area.latitude(), area.longitude()) < 0.0;
        hours.map(|Restless { from, kp }| Lights { from: *from, kp: *kp, strength: seen(*kp), south }).collect()
    }
}

/// Whether anybody ever sees northern or southern lights there.
fn sees_lights(area: &Area) -> bool {
    aurora(9.0, area.latitude(), area.longitude()) > 0.0
}

/// Norway with its islands and the sea around it.
fn is_covered(area: &Area) -> bool {
    (53.0..=84.0).contains(&area.latitude()) && (-15.0..=40.0).contains(&area.longitude())
}

/// Whether a place is inside an outline and not in one of its holes.
fn is_inside(outline: &[Vec<[f64; 2]>], area: Area) -> bool {
    let (x, y) = (area.longitude(), area.latitude());
    let is_in = |ring: &Vec<[f64; 2]>| {
        // A line from the place to the east crosses the edge of what it is inside of an odd number of times.
        let edges = ring.iter().zip(ring.iter().cycle().skip(1));
        let crosses = |([x1, y1], [x2, y2]): &(&[f64; 2], &[f64; 2])| {
            (y1 > &y) != (y2 > &y) && x < (x2 - x1) * (y - y1) / (y2 - y1) + x1
        };
        edges.filter(crosses).count() % 2 == 1
    };
    outline.first().is_some_and(is_in) && !outline.iter().skip(1).any(is_in)
}

#[derive(Deserialize)]
struct Collection {
    #[serde(default)]
    features: Vec<Feature>,
}

#[derive(Deserialize)]
struct Feature {
    geometry: Geometry,
    properties: Properties,
    when: When,
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "coordinates")]
enum Geometry {
    Polygon(Vec<Vec<Vec<f64>>>),
    MultiPolygon(Vec<Vec<Vec<Vec<f64>>>>),
}

#[derive(Deserialize)]
struct When {
    interval: Vec<Timestamp>,
}

#[derive(Deserialize)]
struct Properties {
    id: String,
    area: String,
    event: String,
    #[serde(default)]
    awareness_level: String,
    #[serde(rename = "eventAwarenessName", default)]
    name: Option<String>,
    #[serde(rename = "eventEndingTime", default)]
    ends: Option<Timestamp>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    consequences: Option<String>,
    #[serde(default)]
    instruction: Option<String>,
    #[serde(default)]
    web: Option<String>,
    #[serde(default)]
    status: Option<String>,
}

fn read_warnings(all: Collection) -> Option<Vec<Somewhere>> {
    let read = |Feature { geometry, properties, when }: Feature| {
        // They practise now and then.
        if properties.status.is_some_and(|status| status != "Actual") {
            return None;
        }
        let level = match properties.awareness_level.split("; ").nth(1)? {
            "yellow" => WarningLevel::Yellow,
            "orange" => WarningLevel::Orange,
            "red" => WarningLevel::Red,
            _ => return None,
        };
        let tidy = |text: Option<String>| text.map(|text| text.trim().to_owned()).unwrap_or_default();
        let warning = Warning {
            id: properties.id,
            level,
            title: properties.name.map_or_else(|| properties.event.clone(), |name| name.trim().to_owned()),
            event: properties.event,
            area: properties.area,
            from: *when.interval.first()?,
            until: properties.ends.or(when.interval.get(1).copied()),
            text: tidy(properties.description),
            consequences: tidy(properties.consequences),
            advice: tidy(properties.instruction),
            // Nothing else belongs behind a button that opens the browser.
            link: properties.web.filter(|link| link.starts_with("https://")),
        };
        let point = |point: &Vec<f64>| Some([*point.first()?, *point.get(1)?]);
        let outline = |rings: Vec<Vec<Vec<f64>>>| -> Vec<Vec<[f64; 2]>> {
            rings.iter().map(|ring| ring.iter().filter_map(point).collect()).collect()
        };
        let outlines = match geometry {
            Geometry::Polygon(one) => vec![outline(one)],
            Geometry::MultiPolygon(many) => many.into_iter().map(outline).collect(),
        };
        Some(Somewhere { warning, outlines })
    };
    Some(all.features.into_iter().filter_map(read).collect())
}

#[derive(Deserialize)]
struct Measured {
    /// In Greenwich, without saying so.
    time_tag: jiff::civil::DateTime,
    kp: f64,
}

fn read_sun(all: Vec<Measured>) -> Option<Vec<Restless>> {
    let read = |Measured { time_tag, kp }| Some(Restless { from: TimeZone::UTC.to_timestamp(time_tag).ok()?, kp });
    let all: Vec<Restless> = all.into_iter().filter_map(read).collect();
    // Only what is ahead matters to anybody, and today.
    let first = all.last()?.from - SignedDuration::from_hours(5 * 24);
    Some(all.into_iter().filter(|hours| hours.from >= first).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warning_is_for_those_inside_its_outline() {
        let feature = |status: &str, colour: &str| {
            format!(
                r#"{{"type":"Feature","geometry":{{"type":"Polygon","coordinates":[
                    [[10.0,59.0],[12.0,59.0],[12.0,61.0],[10.0,61.0],[10.0,59.0]],
                    [[10.4,60.4],[10.6,60.4],[10.6,60.6],[10.4,60.6],[10.4,60.4]]]}},
                "properties":{{"id":"2.49.{colour}","area":"Østlandet","event":"snow","awareness_level":"3; {colour}; Severe",
                    "eventAwarenessName":"Heavy snow","description":"40 cm of snow ","instruction":"Stay at home",
                    "status":"{status}","county":["03"],"web":"https://www.met.no/snow"}},
                "when":{{"interval":["2026-12-25T12:00:00+00:00","2026-12-25T21:00:00+00:00"]}}}}"#
            )
        };
        let all = [feature("Actual", "yellow"), feature("Actual", "orange"), feature("Test", "red")].join(",");
        let all = format!(r#"{{"type":"FeatureCollection","lang":"en","features":[{all}]}}"#);
        let mut alerts = Alerts::default();
        alerts.warnings.value = read_warnings(serde_json::from_str(&all).unwrap());
        let at =
            |latitude, longitude, now: &str| alerts.warnings(Area::around(latitude, longitude), now.parse().unwrap());
        let oslo = at(59.91, 10.75, "2026-12-25T10:00:00Z");
        assert_eq!(
            oslo.iter().map(|warning| warning.level).collect::<Vec<_>>(),
            [WarningLevel::Orange, WarningLevel::Yellow]
        );
        assert_eq!((oslo[0].title.as_str(), oslo[0].text.as_str()), ("Heavy snow", "40 cm of snow"));
        assert!(at(59.91, 10.75, "2026-12-25T21:00:00Z").is_empty());
        assert!(at(63.43, 10.4, "2026-12-25T10:00:00Z").is_empty());
        // In the hole.
        assert!(at(60.5, 10.5, "2026-12-25T10:00:00Z").is_empty());
    }

    #[test]
    fn a_restless_sun_brings_lights() {
        let all = r#"[{"time_tag":"2026-12-24T21:00:00","kp":1.33,"observed":"observed","noaa_scale":null},
            {"time_tag":"2026-12-25T00:00:00","kp":6.67,"observed":"predicted","noaa_scale":"G2"}]"#;
        let mut alerts = Alerts::default();
        alerts.sun.value = read_sun(serde_json::from_str(all).unwrap());
        let at = |latitude, longitude| {
            alerts.lights(Area::around(latitude, longitude), "2026-12-24T22:00:00Z".parse().unwrap())
        };
        let oslo = at(59.91, 10.75);
        assert_eq!((oslo.len(), oslo[0].strength, oslo[1].kp), (2, 0.0, 6.67));
        assert!(oslo[1].strength > 0.6);
        assert!(at(28.1, -15.4).is_empty());
    }
}
