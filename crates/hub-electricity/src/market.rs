//! Asks the services that know what electricity costs on the market. They only hear about the area, never about the home.
//!
//! Where a country has a service of its own that is free for everybody, it comes first. The one that knows all of Europe is
//! there for the others, and for when the first one doesn't answer.

use std::{collections::BTreeMap, time::Duration};

use hub_protocol::electricity::PriceSource;
use jiff::{
    SignedDuration, Timestamp, ToSpan,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// Says what kind of program asks, and nothing about whose home it is.
const NAME: &str = concat!("home-electricity/", env!("CARGO_PKG_VERSION"));
/// Whoever gives each day a file of its own gets some time between two of them.
const BETWEEN: Duration = Duration::from_millis(400);

/// Where the services are, without a slash at the end.
#[derive(Debug, Clone)]
pub struct Services {
    pub norway: String,
    pub sweden: String,
    pub baltic: String,
    pub denmark: String,
    pub europe: String,
    pub rates: String,
}

impl Default for Services {
    fn default() -> Self {
        Self {
            norway: "https://www.hvakosterstrommen.no/api/v1/prices".into(),
            sweden: "https://www.elprisetjustnu.se/api/v1/prices".into(),
            baltic: "https://dashboard.elering.ee/api/nps/price".into(),
            denmark: "https://api.energidataservice.dk/dataset/DayAheadPrices".into(),
            europe: "https://api.energy-charts.info/price".into(),
            rates: "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml".into(),
        }
    }
}

impl Services {
    /// One that answers for all of them, for trying things out.
    pub fn all_at(address: &str) -> Self {
        let at = |name: &str| format!("{}/{name}", address.trim_end_matches('/'));
        Self {
            norway: at("norway"),
            sweden: at("sweden"),
            baltic: at("baltic"),
            denmark: at("denmark"),
            europe: at("europe"),
            rates: at("rates"),
        }
    }
}

/// The clocks by which the market divides its days, everywhere in Europe.
pub fn market_zone() -> TimeZone {
    TimeZone::get("Europe/Brussels").unwrap_or(TimeZone::UTC)
}

/// What a kilowatt-hour costs on the market from one moment until another, without taxes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketSpan {
    pub from: Timestamp,
    pub until: Timestamp,
    /// In the money that the home pays in.
    pub price: f64,
}

/// The same as a service says it.
#[derive(Debug, Clone, PartialEq)]
struct Said {
    from: Timestamp,
    until: Timestamp,
    euros: f64,
    /// In the money of its country, if it says that.
    own: Option<(&'static str, f64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// It has nothing about this time yet.
    NotYet,
    /// In words for people.
    Problem(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Service {
    Norway,
    Sweden,
    Baltic,
    Denmark,
    Europe,
}

impl Service {
    /// Those that know an area, the best first.
    fn of(area: &str) -> Vec<Self> {
        let own = match area {
            "NO1" | "NO2" | "NO3" | "NO4" | "NO5" => Some(Self::Norway),
            "SE1" | "SE2" | "SE3" | "SE4" => Some(Self::Sweden),
            "EE" | "FI" | "LV" | "LT" => Some(Self::Baltic),
            "DK1" | "DK2" => Some(Self::Denmark),
            _ => None,
        };
        own.into_iter().chain([Self::Europe]).collect()
    }

    fn name(self) -> PriceSource {
        let (name, address) = match self {
            Self::Norway => ("Hva koster strømmen.no", "https://www.hvakosterstrommen.no"),
            Self::Sweden => ("Elpriset just nu.se", "https://www.elprisetjustnu.se"),
            Self::Baltic => ("Elering", "https://dashboard.elering.ee"),
            Self::Denmark => ("Energi Data Service", "https://www.energidataservice.dk"),
            Self::Europe => ("Energy-Charts", "https://www.energy-charts.info"),
        };
        PriceSource { name: name.into(), address: address.into() }
    }
}

/// How much of each money a euro is, as the European Central Bank says it once on each workday.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    pub asked_at: Timestamp,
    of: BTreeMap<String, f64>,
}

pub struct Market {
    http: Client,
    services: Services,
}

/// What a service said about some days, and which one it was.
pub struct Answer {
    pub prices: Vec<MarketSpan>,
    pub source: PriceSource,
}

impl Market {
    pub fn new(services: Services) -> anyhow::Result<Self> {
        let http = Client::builder()
            .user_agent(NAME)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(40))
            .build()?;
        Ok(Self { http, services })
    }

    /// The prices of all days from the first one until the last one, in the money that the home pays in. Asks the next
    /// service if one doesn't answer.
    pub async fn prices(
        &self,
        area: &str,
        currency: &str,
        days: (Date, Date),
        rates: &mut Rates,
    ) -> Result<Answer, Trouble> {
        let mut trouble = Trouble::NotYet;
        for service in Service::of(area) {
            let said = match self.ask(service, area, days).await {
                Ok(said) if !said.is_empty() => said,
                Ok(_) => continue,
                Err(Trouble::NotYet) => continue,
                Err(problem) => {
                    trouble = problem;
                    continue;
                }
            };
            let price: Box<dyn Fn(&Said) -> f64 + Send> = match &said[0].own {
                _ if currency == "EUR" => Box::new(|said| said.euros),
                Some((own, _)) if *own == currency => Box::new(|said| said.own.map_or(said.euros, |(_, price)| price)),
                _ => {
                    let rate = self.rate(currency, rates).await?;
                    Box::new(move |said| said.euros * rate)
                }
            };
            let span = |said: &Said| MarketSpan { from: said.from, until: said.until, price: price(said) };
            return Ok(Answer { prices: said.iter().map(span).collect(), source: service.name() });
        }
        Err(trouble)
    }

    async fn rate(&self, currency: &str, rates: &mut Rates) -> Result<f64, Trouble> {
        let now = Timestamp::now();
        if now.duration_since(rates.asked_at) > SignedDuration::from_hours(20) || !rates.of.contains_key(currency) {
            match self.ask_rates().await {
                Ok(of) => *rates = Rates { asked_at: now, of },
                // They change little from day to day.
                Err(problem) if rates.of.contains_key(currency) => tracing::warn!("{problem:?}"),
                Err(problem) => return Err(problem),
            }
        }
        let rate = rates.of.get(currency).copied();
        rate.ok_or_else(|| Trouble::Problem(format!("The European Central Bank has no exchange rate for {currency}")))
    }

    async fn ask_rates(&self) -> Result<BTreeMap<String, f64>, Trouble> {
        let answer = self.http.get(&self.services.rates).send().await;
        let text = match answer.and_then(Response::error_for_status) {
            Ok(answer) => answer.text().await.map_err(|error| silent("European Central Bank", &error))?,
            Err(error) => return Err(silent("European Central Bank", &error)),
        };
        read_rates(&text).ok_or_else(|| strange("European Central Bank"))
    }

    async fn ask(&self, service: Service, area: &str, (first, last): (Date, Date)) -> Result<Vec<Said>, Trouble> {
        let (zone, services) = (market_zone(), &self.services);
        let begin = |day: Date| zone.to_timestamp(day.to_datetime(Time::midnight())).unwrap_or(Timestamp::MAX);
        let after = last.tomorrow().unwrap_or(last);
        match service {
            Service::Norway | Service::Sweden => {
                let (address, own) = match service {
                    Service::Norway => (&services.norway, "NOK"),
                    _ => (&services.sweden, "SEK"),
                };
                let mut all = Vec::new();
                let mut day = first;
                while day <= last {
                    if day > first {
                        tokio::time::sleep(BETWEEN).await;
                    }
                    let address = format!("{address}/{}_{area}.json", day.strftime("%Y/%m-%d"));
                    match self.get::<Vec<ByDay>>(service, &address, &[]).await {
                        Ok(hours) => all.extend(hours.iter().map(|hour| hour.said(own))),
                        // The days before it are worth having.
                        Err(Trouble::NotYet) if !all.is_empty() => break,
                        Err(trouble) => return Err(trouble),
                    }
                    day = day.tomorrow().unwrap_or(Date::MAX);
                }
                Ok(all)
            }
            Service::Baltic => {
                let until = begin(after) - SignedDuration::from_secs(1);
                let times = [("start", begin(first).to_string()), ("end", until.to_string())];
                let Baltic { mut data } = self.get(service, &services.baltic, &times).await?;
                let all = data.remove(&area.to_lowercase()).unwrap_or_default();
                let all = all.into_iter().filter_map(|one| Some((at(one.timestamp)?, one.price / 1000., None)));
                Ok(until_the_next(all.collect()))
            }
            Service::Denmark => {
                let day = |day: Date| day.strftime("%Y-%m-%dT00:00").to_string();
                let query = [
                    ("start", day(first)),
                    ("end", day(after)),
                    ("filter", serde_json::json!({ "PriceArea": [area] }).to_string()),
                ];
                let Denmark { records } = self.get(service, &services.denmark, &query).await?;
                let all = records.into_iter().filter_map(|one| {
                    let at = TimeZone::UTC.to_timestamp(one.at).ok()?;
                    Some((at, one.euros? / 1000., one.kroner.map(|price| ("DKK", price / 1000.))))
                });
                Ok(until_the_next(all.collect()))
            }
            Service::Europe => {
                let query = [("bzn", area.to_owned()), ("start", first.to_string()), ("end", last.to_string())];
                let Europe { times, prices } = self.get(service, &services.europe, &query).await?;
                let all =
                    times.into_iter().zip(prices).filter_map(|(time, price)| Some((at(time)?, price? / 1000., None)));
                Ok(until_the_next(all.collect()))
            }
        }
    }

    async fn get<T: DeserializeOwned>(
        &self,
        service: Service,
        address: &str,
        query: &[(&str, String)],
    ) -> Result<T, Trouble> {
        let name = service.name().name;
        let answer = self.http.get(address).query(query).send().await.map_err(|error| silent(&name, &error))?;
        match answer.status() {
            StatusCode::NOT_FOUND => return Err(Trouble::NotYet),
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
                return Err(Trouble::Problem(format!("{name} rejected the request")));
            }
            _ => {}
        }
        let answer = answer.error_for_status().map_err(|error| silent(&name, &error))?;
        let text = answer.bytes().await.map_err(|error| silent(&name, &error))?;
        serde_json::from_slice(&text).map_err(|error| {
            tracing::warn!(%error, name, "A service for electricity prices says something else than before");
            strange(&name)
        })
    }
}

fn silent(name: &str, error: &reqwest::Error) -> Trouble {
    tracing::warn!(%error, name, "A service for electricity prices isn't responding");
    Trouble::Problem(format!("{name} isn't responding"))
}

fn strange(name: &str) -> Trouble {
    Trouble::Problem(format!("The hub can't read the answer from {name}"))
}

fn at(seconds: i64) -> Option<Timestamp> {
    Timestamp::from_second(seconds).ok()
}

/// Where a service only says when each price begins, it holds until the next one. The last one is as long as the one before.
fn until_the_next(mut all: Vec<(Timestamp, f64, Option<(&'static str, f64)>)>) -> Vec<Said> {
    /// Longer than that, and something is missing in between.
    const LONGEST: SignedDuration = SignedDuration::from_hours(1);
    all.sort_by_key(|(from, ..)| *from);
    all.dedup_by_key(|(from, ..)| *from);
    let mut length = LONGEST;
    let mut said = Vec::with_capacity(all.len());
    for (index, (from, euros, own)) in all.iter().enumerate() {
        if let Some((next, ..)) = all.get(index + 1) {
            length = next.duration_since(*from).min(LONGEST);
        }
        said.push(Said { from: *from, until: *from + length, euros: *euros, own: *own });
    }
    said
}

/// Hva koster strømmen.no and Elpriset just nu.se answer in the same way.
#[derive(Deserialize)]
struct ByDay {
    #[serde(rename = "NOK_per_kWh", alias = "SEK_per_kWh")]
    own: f64,
    #[serde(rename = "EUR_per_kWh")]
    euros: f64,
    time_start: Timestamp,
    time_end: Timestamp,
}

impl ByDay {
    fn said(&self, own: &'static str) -> Said {
        Said { from: self.time_start, until: self.time_end, euros: self.euros, own: Some((own, self.own)) }
    }
}

#[derive(Deserialize)]
struct Baltic {
    data: BTreeMap<String, Vec<BalticPrice>>,
}

#[derive(Deserialize)]
struct BalticPrice {
    timestamp: i64,
    /// For a megawatt-hour.
    price: f64,
}

#[derive(Deserialize)]
struct Denmark {
    records: Vec<DanishPrice>,
}

#[derive(Deserialize)]
struct DanishPrice {
    #[serde(rename = "TimeUTC")]
    at: DateTime,
    #[serde(rename = "DayAheadPriceEUR")]
    euros: Option<f64>,
    #[serde(rename = "DayAheadPriceDKK")]
    kroner: Option<f64>,
}

#[derive(Deserialize)]
struct Europe {
    #[serde(rename = "unix_seconds")]
    times: Vec<i64>,
    #[serde(rename = "price")]
    prices: Vec<Option<f64>>,
}

fn read_rates(text: &str) -> Option<BTreeMap<String, f64>> {
    let document = roxmltree::Document::parse(text).ok()?;
    let rate = |node: roxmltree::Node<'_, '_>| {
        Some((node.attribute("currency")?.to_owned(), node.attribute("rate")?.parse::<f64>().ok()?))
    };
    let all: BTreeMap<_, _> = document.descendants().filter_map(rate).collect();
    (!all.is_empty()).then_some(all)
}

/// The day after another one.
pub fn day_after(day: Date) -> Date {
    day.checked_add(1.day()).unwrap_or(day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn hours_and_quarters_are_read() {
        let norway = r#"[{"NOK_per_kWh":1.58927,"EUR_per_kWh":0.15003,"EXR":10.593,
            "time_start":"2027-01-02T00:00:00+01:00","time_end":"2027-01-02T01:00:00+01:00"}]"#;
        let read: Vec<ByDay> = serde_json::from_str(norway).unwrap();
        let hour = Said {
            from: time("2027-01-01T23:00:00Z"),
            until: time("2027-01-02T00:00:00Z"),
            euros: 0.15003,
            own: Some(("NOK", 1.58927)),
        };
        assert_eq!(read[0].said("NOK"), hour);
        let sweden = r#"[{"SEK_per_kWh":1.04938,"EUR_per_kWh":0.09339,"EXR":11.236572,
            "time_start":"2027-01-02T00:00:00+01:00","time_end":"2027-01-02T00:15:00+01:00"}]"#;
        let read: Vec<ByDay> = serde_json::from_str(sweden).unwrap();
        assert_eq!(read[0].said("SEK").own, Some(("SEK", 1.04938)));
    }

    #[test]
    fn prices_hold_until_the_next_one() {
        let text = r#"{"success":true,"data":{"ee":[{"timestamp":1798840800,"price":55.0100},
            {"timestamp":1798841700,"price":62.7700}],"fi":[]}}"#;
        let mut read: Baltic = serde_json::from_str(text).unwrap();
        let all = read.data.remove("ee").unwrap();
        let all = all.iter().map(|one| (at(one.timestamp).unwrap(), one.price, None)).collect();
        let said = until_the_next(all);
        let times = said.iter().map(|one| (one.from.to_string(), one.until.to_string())).collect::<Vec<_>>();
        let of = |from: &str, until: &str| (from.to_owned(), until.to_owned());
        assert_eq!(
            times,
            [of("2027-01-01T22:00:00Z", "2027-01-01T22:15:00Z"), of("2027-01-01T22:15:00Z", "2027-01-01T22:30:00Z")]
        );
        // The newest comes first there.
        let text = r#"{"records":[
            {"TimeUTC":"2027-01-02T22:45:00","TimeDK":"2027-01-02T23:45:00","PriceArea":"DK1","DayAheadPriceEUR":114.010002,"DayAheadPriceDKK":852.315973},
            {"TimeUTC":"2027-01-02T22:30:00","TimeDK":"2027-01-02T23:30:00","PriceArea":"DK1","DayAheadPriceEUR":null,"DayAheadPriceDKK":null}]}"#;
        let read: Denmark = serde_json::from_str(text).unwrap();
        assert_eq!((read.records[0].kroner, read.records[1].euros), (Some(852.315973), None));
        let text =
            r#"{"license_info":"…","unix_seconds":[1798840800,1798844400],"price":[55.5,null],"unit":"EUR / MWh"}"#;
        let read: Europe = serde_json::from_str(text).unwrap();
        assert_eq!((read.times.len(), read.prices[1]), (2, None));
    }

    #[test]
    fn rates_of_the_central_bank_are_read() {
        let text = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
            <gesmes:Envelope xmlns:gesmes=\"http://www.gesmes.org/xml/2002-08-01\" xmlns=\"http://www.ecb.int/vocabulary/2002-08-01/eurofxref\">
            <gesmes:subject>Reference rates</gesmes:subject><Cube><Cube time='2026-12-31'>
            <Cube currency='USD' rate='1.0585'/><Cube currency='NOK' rate='10.5930'/></Cube></Cube></gesmes:Envelope>";
        assert_eq!(read_rates(text).unwrap()["NOK"], 10.593);
        assert_eq!(read_rates("<html></html>"), None);
    }

    #[test]
    fn a_country_with_its_own_service_has_another_one_to_ask() {
        assert_eq!(Service::of("NO2"), [Service::Norway, Service::Europe]);
        assert_eq!(Service::of("DE-LU"), [Service::Europe]);
    }
}
