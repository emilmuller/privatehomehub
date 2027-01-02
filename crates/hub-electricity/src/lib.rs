//! What electricity costs at home, and what each device used of it.
//!
//! Somebody says once what the home pays ([`Contract`]). If that follows the market, [`ElectricityService`] asks for its
//! prices: those of a day are known in the afternoon before. With the grid fee, the taxes and what the state pays, they
//! become what the home really pays for each time of the day ([`count`]). Automations in the smart home go by the same
//! prices, and what devices have measured there becomes what they cost.
//!
//! What a time did cost stays as it was when somebody enters a new contract, because that only begins now.

mod areas;
mod count;
mod for_home;
mod market;
mod routes;

pub use market::Services;
pub use routes::router;

use std::{collections::BTreeSet, path::PathBuf, sync::Arc, time::Duration};

use hub_home::{Entry, Home, HomeError, Journal};
use hub_house_line::{Ask, Used};
use hub_live::{Changed, Live, To};
use hub_plugins::{FromRules, Plugins, PluginsError};
use hub_protocol::electricity::{
    Contract, ContractChoices, Electricity, ElectricityUse, HomeMeter, PriceSource, PriceSpan, SaveContract, UsedBy,
};
use jiff::{
    SignedDuration, Timestamp, ToSpan,
    civil::{Date, Time, time},
    tz::TimeZone,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, broadcast::error::RecvError};
use uuid::Uuid;

use count::{begin_of, count};
use market::{Market, MarketSpan, Rates, Trouble, market_zone};

/// Said when the prices or the contract are new.
pub(crate) const ELECTRICITY: &str = "electricity";

/// Prices from before somebody has entered a contract, to see what devices have cost lately.
const DAYS_BEFORE: i32 = 31;
/// Older ones are forgotten.
const KEPT_DAYS: i32 = 93;
/// Automations live through so many days once more to show what they would have done.
const DAYS_FOR_AUTOMATIONS: i32 = 15;
/// On the clocks of the market. The prices of the next day are ready before that, and whoever asks too early may hear for
/// hours that there are none.
const NEW_PRICES: Time = time(14, 0, 0, 0);
/// Not all homes have to ask in the same second.
const SPREAD: u64 = 25 * 60;
/// After it didn't work. Each further time takes twice as long, up to the last one.
const AGAIN: [SignedDuration; 2] = [SignedDuration::from_mins(5), SignedDuration::from_hours(1)];
const FILE: &str = "electricity.json";

#[derive(Clone)]
pub struct ElectricityService(Arc<Inner>);

struct Inner {
    market: Market,
    home: Home,
    live: Live,
    journal: Journal,
    plugins: Plugins,
    file: PathBuf,
    kept: Mutex<Kept>,
    /// There is another contract.
    changed: Notify,
    /// How long after [`NEW_PRICES`] this home asks.
    spread: SignedDuration,
}

/// Everything, as it is in the file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    contract: Option<Contract>,
    /// The device that measures what the whole home uses.
    meter: Option<Uuid>,
    /// What was before this stays as it is, because another contract held then.
    settled: Option<Timestamp>,
    /// What the market said, in the money of the contract, and for which of its days.
    market: Vec<MarketSpan>,
    days: BTreeSet<Date>,
    prices: Vec<PriceSpan>,
    source: Option<PriceSource>,
    rates: Rates,
    #[serde(skip)]
    trouble: Option<String>,
    /// How many times in a row it didn't work.
    #[serde(skip)]
    failed: u32,
}

impl Kept {
    /// Counts again what each time costs, with the contract as it is now.
    fn count(&mut self, zone: &TimeZone, now: Timestamp) {
        let today = zone.to_datetime(now).date();
        let first = begin(today - KEPT_DAYS.days(), zone);
        self.prices.retain(|span| span.until > first);
        let Some(contract) = &self.contract else { return };
        let from = match self.settled {
            Some(settled) => settled.max(first),
            None => begin(today - DAYS_BEFORE.days(), zone),
        };
        let until = match contract.area() {
            Some(_) => self.market.last().map_or(from, |last| last.until),
            None => begin(today + 2.days(), zone),
        };
        self.prices.retain(|span| span.from < from);
        if let Some(last) = self.prices.last_mut() {
            last.until = last.until.min(from);
        }
        self.prices.extend(count(contract, &self.market, (from, until), zone));
    }

    /// Puts the prices of some days in their place.
    fn take(&mut self, new: Vec<MarketSpan>, now: Timestamp) {
        let (Some(first), Some(last)) = (new.first(), new.last()) else { return };
        let (from, until) = (first.from, last.until);
        let zone = market_zone();
        // A day that isn't whole is asked for again.
        let mut day = zone.to_datetime(from).date();
        while begin(market::day_after(day), &zone) <= until {
            self.days.insert(day);
            day = market::day_after(day);
        }
        self.market.retain(|span| span.until <= from || span.from >= until);
        self.market.extend(new);
        self.market.sort_by_key(|span| span.from);
        let oldest = zone.to_datetime(now).date() - KEPT_DAYS.days();
        self.market.retain(|span| span.until > begin(oldest, &zone));
        self.days.retain(|day| *day >= oldest);
    }

    /// Which days are missing, the most important ones first: today, tomorrow once there is something to know, and then
    /// those that are over.
    fn missing(&self, now: Timestamp, spread: SignedDuration) -> Option<(Date, Date)> {
        let zone = market_zone();
        let today = zone.to_datetime(now).date();
        let tomorrow = market::day_after(today);
        if !self.days.contains(&today) {
            return Some((today, today));
        }
        if !self.days.contains(&tomorrow) && now >= new_prices(today, &zone, spread) {
            return Some((tomorrow, tomorrow));
        }
        let wanted = |back: &i32| {
            let day = today - back.days();
            let is_settled = self.settled.is_some_and(|settled| begin(market::day_after(day), &zone) <= settled);
            !self.days.contains(&day) && !is_settled
        };
        // All that are next to each other, because most services answer for several days at once.
        let last = (1..=DAYS_BEFORE).find(wanted)?;
        let first = (last..=DAYS_BEFORE).take_while(wanted).last().unwrap_or(last);
        Some((today - first.days(), today - last.days()))
    }
}

fn begin(day: Date, zone: &TimeZone) -> Timestamp {
    zone.to_timestamp(day.to_datetime(Time::midnight())).unwrap_or(Timestamp::MAX)
}

fn new_prices(today: Date, zone: &TimeZone, spread: SignedDuration) -> Timestamp {
    zone.to_timestamp(today.to_datetime(NEW_PRICES)).map_or(Timestamp::MAX, |at| at + spread)
}

impl ElectricityService {
    pub fn open(
        folder: PathBuf,
        services: Services,
        home: Home,
        plugins: Plugins,
        live: Live,
        journal: Journal,
    ) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&folder)?;
        let file = folder.join(FILE);
        let kept = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|error| {
                tracing::error!(%error, "What is known about electricity can't be read");
                Kept::default()
            }),
            Err(_) => Kept::default(),
        };
        Ok(Self(Arc::new(Inner {
            market: Market::new(services)?,
            home,
            live,
            journal,
            plugins,
            file,
            kept: Mutex::new(kept),
            changed: Notify::new(),
            spread: SignedDuration::from_secs((Uuid::new_v4().as_u64_pair().1 % SPREAD) as i64),
        })))
    }

    /// The contract, and what each time costs between these two moments.
    pub fn prices(&self, from: Timestamp, until: Timestamp) -> Electricity {
        let kept = self.0.kept.lock();
        let is_in = |span: &&PriceSpan| span.until > from && span.from < until;
        let prices: Vec<PriceSpan> = kept.prices.iter().filter(is_in).copied().collect();
        // As long as the prices of now are known, nobody has to care that a service is away for an hour.
        let now = Timestamp::now();
        let is_known = kept.prices.iter().any(|span| span.from <= now && now < span.until);
        Electricity {
            contract: kept.contract.clone(),
            prices,
            source: kept.source.clone().filter(|_| kept.contract.as_ref().is_some_and(|all| all.area().is_some())),
            problem: kept.trouble.clone().filter(|_| !is_known || kept.failed > 3),
        }
    }

    /// What the home pays from now on, or has paid all the time if the last one was wrong.
    pub async fn save(&self, SaveContract { contract, also_before }: SaveContract) -> Result<(), String> {
        if let Some(problem) = contract.problem() {
            return Err(problem.into());
        }
        if contract.area().is_some_and(|area| !areas::is_known(area)) {
            return Err("The hub doesn't know prices for this area".into());
        }
        let zone = self.zone().await;
        self.change(|kept| {
            let now = Timestamp::now();
            let of = |contract: &Contract| (contract.currency.clone(), contract.area().map(str::to_owned));
            let is_same_market = kept.contract.as_ref().is_some_and(|before| of(before) == of(&contract));
            // Nothing held before the first contract, so its prices are those of the last weeks.
            kept.settled = match &kept.contract {
                Some(before) if !also_before && before.currency == contract.currency => Some(begin_of(now)),
                _ => None,
            };
            if !is_same_market {
                kept.market.clear();
                kept.days.clear();
            }
            kept.contract = Some(contract);
            kept.failed = 0;
            kept.trouble = None;
            kept.count(&zone, now);
        });
        self.0.changed.notify_one();
        Ok(())
    }

    /// Forgets the contract and all prices.
    pub fn forget(&self) {
        self.change(|kept| {
            *kept = Kept { meter: kept.meter, rates: std::mem::take(&mut kept.rates), ..Kept::default() };
        });
        self.0.changed.notify_one();
    }

    /// Which device measures what the whole home uses, or that none does.
    pub async fn set_meter(&self, HomeMeter { device }: HomeMeter) -> Result<(), String> {
        if let Some(device) = device {
            let all = self.0.plugins.devices().await.map_err(|error| error.to_string())?;
            if !all.iter().any(|one| one.id == device) {
                return Err("There is no such device".into());
            }
        }
        self.change(|kept| kept.meter = device);
        // What was counted so far is another sum now.
        self.0.live.tell(To::Everyone, ELECTRICITY);
        Ok(())
    }

    pub async fn choices(&self) -> Result<ContractChoices, HomeError> {
        let home = self.0.home.location().await?;
        Ok(ContractChoices { areas: areas::all(), usual: areas::usual(home.as_ref()) })
    }

    /// What each device used and what that cost, those that used most first, and what the whole home did.
    pub async fn used(&self, from: Timestamp, to: Timestamp, columns: u32) -> Result<ElectricityUse, PluginsError> {
        let known = self.0.plugins.devices_by_key().await?;
        if known.is_empty() {
            // Such as in a home without a smart home, where nobody could be asked.
            return Ok(ElectricityUse::default());
        }
        let all: Vec<Used> = self.0.plugins.ask_smart_home(&Ask::Used { from, to, columns }).await?;
        let (prices, meter) = {
            let kept = self.0.kept.lock();
            (kept.prices.clone(), kept.meter)
        };
        let of_device = |Used { key, used }: Used| {
            let (device, _) = known.get(&key)?;
            Some(UsedBy { device: *device, cost: cost(&used, &prices, from, to), used })
        };
        let is_known = |one: &UsedBy| one.used.iter().any(Option::is_some);
        let mut devices: Vec<UsedBy> = all.into_iter().filter_map(of_device).filter(is_known).collect();
        devices.sort_by(|one, other| other.all_used().total_cmp(&one.all_used()));
        let home = meter.map(|device| match devices.iter().position(|one| one.device == device) {
            Some(at) => devices.remove(at),
            None => UsedBy { device, used: Vec::new(), cost: Vec::new() },
        });
        Ok(ElectricityUse { devices, home })
    }

    async fn zone(&self) -> TimeZone {
        let name = self.0.home.time_zone().await.ok().flatten();
        name.and_then(|name| TimeZone::get(&name).ok()).unwrap_or_else(TimeZone::system)
    }

    fn change(&self, change: impl FnOnce(&mut Kept)) {
        let (text, is_new) = {
            let mut kept = self.0.kept.lock();
            let before = (kept.contract.clone(), kept.prices.clone());
            change(&mut kept);
            (serde_json::to_vec(&*kept), before != (kept.contract.clone(), kept.prices.clone()))
        };
        let new = self.0.file.with_extension("new");
        let written = text.map_err(std::io::Error::from).and_then(|text| std::fs::write(&new, text));
        if let Err(error) = written.and_then(|()| std::fs::rename(&new, &self.0.file)) {
            tracing::error!(%error, "What is known about electricity can't be saved");
        }
        if is_new {
            self.0.live.tell(To::Everyone, ELECTRICITY);
        }
    }

    /// Keeps the prices up to date. Never ends.
    pub async fn keep_up(self) {
        loop {
            let wait = self.look().await;
            let wait = Duration::try_from(wait).unwrap_or_default().max(Duration::from_secs(1));
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.0.changed.notified() => {}
            }
        }
    }

    /// Asks for what is missing. Returns after how long it's worth looking again.
    async fn look(&self) -> SignedDuration {
        const A_DAY: SignedDuration = SignedDuration::from_hours(24);
        let (zone, now) = (self.zone().await, Timestamp::now());
        let Some(contract) = self.0.kept.lock().contract.clone() else { return A_DAY };
        let tomorrow = market::day_after(zone.to_datetime(now).date());
        let new_day = begin(tomorrow, &zone).duration_since(now) + SignedDuration::from_secs(1);
        let Some(area) = contract.area() else {
            self.change(|kept| kept.count(&zone, now));
            return new_day;
        };
        let (missing, mut rates) = {
            let kept = self.0.kept.lock();
            (kept.missing(now, self.0.spread), kept.rates.clone())
        };
        let Some(days) = missing else {
            let market = market_zone();
            let next = new_prices(market.to_datetime(now).date(), &market, self.0.spread).duration_since(now);
            return if next > SignedDuration::ZERO { next.min(new_day) } else { new_day };
        };
        let answer = self.0.market.prices(area, &contract.currency, days, &mut rates).await;
        self.say(area, &answer).await;
        // Somebody may have entered another one meanwhile.
        if self.0.kept.lock().contract.as_ref() != Some(&contract) {
            return SignedDuration::ZERO;
        }
        match answer {
            Ok(answer) => {
                self.change(|kept| {
                    kept.take(answer.prices, now);
                    (kept.source, kept.rates, kept.trouble, kept.failed) = (Some(answer.source), rates, None, 0);
                    kept.count(&zone, now);
                });
                // There may be more to ask for. If the answer didn't have all of a day, not at once.
                let is_still_missing = self.0.kept.lock().missing(now, self.0.spread) == Some(days);
                if is_still_missing { AGAIN[1] } else { SignedDuration::from_secs(2) }
            }
            Err(trouble) => {
                let mut kept = self.0.kept.lock();
                kept.failed += 1;
                kept.trouble = Some(match trouble {
                    Trouble::NotYet => "There are no prices for this area yet".into(),
                    Trouble::Problem(words) => words,
                });
                (AGAIN[0] * 2_i32.pow(kept.failed.min(8) - 1)).min(AGAIN[1])
            }
        }
    }

    /// Writes down who was asked, and for what.
    async fn say(&self, area: &str, answer: &Result<market::Answer, Trouble>) {
        const KEY: &str = "electricity";
        let said = match answer {
            Ok(answer) => Entry::hub(KEY, "Updated the electricity prices").sent(answer.source.name.clone(), area),
            Err(Trouble::NotYet) => return,
            Err(Trouble::Problem(words)) => {
                Entry::hub(KEY, "Couldn't update the electricity prices").failed(words.clone())
            }
        };
        self.0.journal.write(None, said.because("The price of electricity at home follows the market").routine()).await;
    }

    /// Keeps the smart home up to date, because automations go by the prices. Never ends.
    pub async fn tell_smart_home(self) {
        let (mut news, mut from_rules) = (self.0.live.listen_for_all(), self.0.plugins.from_rules());
        let mut said = None;
        loop {
            if self.0.plugins.is_smart_home_there() {
                let (currency, prices) = self.for_automations();
                if said.as_ref() != Some(&(currency.clone(), prices.clone())) {
                    let ask = Ask::Electricity { currency: currency.clone(), prices: prices.clone() };
                    match self.0.plugins.ask_smart_home::<serde_json::Value>(&ask).await {
                        Ok(_) => said = Some((currency, prices)),
                        Err(error) => tracing::warn!("The prices can't be told to the smart home: {error}"),
                    }
                }
            }
            loop {
                tokio::select! {
                    changed = news.next() => match changed {
                        None => return,
                        Some(Changed::Topics(topics)) if !topics.contains(ELECTRICITY) => continue,
                        Some(_) => break,
                    },
                    one = from_rules.recv() => match one {
                        // It may be another one than before.
                        Ok(FromRules::Connected) => {
                            said = None;
                            break;
                        }
                        Ok(_) | Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => return,
                    },
                }
            }
        }
    }

    fn for_automations(&self) -> (String, Vec<PriceSpan>) {
        let since = Timestamp::now() - SignedDuration::from_hours(24 * i64::from(DAYS_FOR_AUTOMATIONS));
        let kept = self.0.kept.lock();
        let currency = kept.contract.as_ref().map(|contract| contract.currency.clone()).unwrap_or_default();
        (currency, kept.prices.iter().filter(|span| span.until > since).copied().collect())
    }
}

/// What the energy in each of the columns cost. What was used in one is spread over its time.
fn cost(used: &[Option<f64>], prices: &[PriceSpan], from: Timestamp, to: Timestamp) -> Vec<Option<f64>> {
    let (begin, width) = (from.as_second() as f64, to.duration_since(from).as_secs_f64() / used.len().max(1) as f64);
    let mut first = 0;
    let cost = |(column, used): (usize, &Option<f64>)| {
        let (from, until) = (begin + column as f64 * width, begin + (column + 1) as f64 * width);
        while prices.get(first).is_some_and(|span| span.until.as_second() as f64 <= from) {
            first += 1;
        }
        let (mut sum, mut known) = (0., 0.);
        for span in prices.iter().skip(first).take_while(|span| (span.from.as_second() as f64) < until) {
            let time = (span.until.as_second() as f64).min(until) - (span.from.as_second() as f64).max(from);
            sum += span.price() * time.max(0.);
            known += time.max(0.);
        }
        (known > 0.).then(|| used.map(|used| used * sum / known)).flatten()
    };
    used.iter().enumerate().map(cost).collect()
}

#[cfg(test)]
mod tests {
    use hub_protocol::electricity::{GridFee, Pays};

    use super::*;

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn market(area: &str) -> Contract {
        Contract {
            currency: "NOK".into(),
            pays: Pays::Market { area: area.into(), tax: 0. },
            markup: 0.,
            grid: GridFee::default(),
            support: None,
        }
    }

    /// All hours from one day on, each of which costs the same.
    fn hours(from: &str, count: i64, price: f64) -> Vec<MarketSpan> {
        let begin = begin(day(from), &market_zone());
        let hour = SignedDuration::from_hours(1);
        (0..count)
            .map(|index| MarketSpan {
                from: begin + hour * index as i32,
                until: begin + hour * (index as i32 + 1),
                price,
            })
            .collect()
    }

    #[test]
    fn it_asks_for_today_first_and_for_tomorrow_in_the_afternoon() {
        let (morning, afternoon) = (at("2027-01-02T09:00:00Z"), at("2027-01-02T13:30:00Z"));
        let spread = SignedDuration::from_mins(20);
        let mut kept = Kept { contract: Some(market("NO2")), ..Kept::default() };
        assert_eq!(kept.missing(morning, spread), Some((day("2027-01-02"), day("2027-01-02"))));
        kept.take(hours("2027-01-02", 24, 1.), morning);
        // Then what was before, and all of it at once.
        assert_eq!(kept.missing(morning, spread), Some((day("2026-12-02"), day("2027-01-01"))));
        assert_eq!(kept.missing(afternoon, spread), Some((day("2027-01-03"), day("2027-01-03"))));
        kept.take(hours("2026-12-02", 31 * 24, 1.), morning);
        assert_eq!(kept.missing(morning, spread), None);
        // Half a day isn't enough.
        kept.take(hours("2027-01-03", 12, 1.), afternoon);
        assert_eq!(kept.missing(afternoon, spread), Some((day("2027-01-03"), day("2027-01-03"))));
        kept.take(hours("2027-01-03", 24, 1.), afternoon);
        assert_eq!((kept.missing(afternoon, spread), kept.market.len()), (None, 33 * 24));
    }

    #[test]
    fn another_contract_only_counts_from_now_on() {
        let (zone, now) = (market_zone(), at("2027-01-02T09:00:00Z"));
        let mut kept = Kept { contract: Some(market("NO2")), ..Kept::default() };
        kept.take(hours("2027-01-01", 48, 1.), now);
        kept.count(&zone, now);
        let all = |kept: &Kept| kept.prices.iter().map(|one| (one.from, one.price())).collect::<Vec<_>>();
        assert_eq!(all(&kept), [(at("2026-12-31T23:00:00Z"), 1.)]);
        kept.contract = Some(Contract { markup: 0.5, ..market("NO2") });
        kept.settled = Some(now);
        kept.count(&zone, now);
        assert_eq!(all(&kept), [(at("2026-12-31T23:00:00Z"), 1.), (now, 1.5)]);
        assert_eq!(kept.prices[0].until, now);
        // The days before aren't worth a question then.
        assert_eq!(kept.missing(now, SignedDuration::ZERO), None);
        kept.settled = None;
        kept.count(&zone, now);
        assert_eq!(all(&kept), [(at("2026-12-31T23:00:00Z"), 1.5)]);
    }

    #[test]
    fn what_was_used_costs_what_the_hour_did() {
        let from = at("2027-01-02T00:00:00Z");
        let span = |begin: i64, end: i64, electricity| PriceSpan {
            from: from + SignedDuration::from_mins(begin),
            until: from + SignedDuration::from_mins(end),
            electricity,
            markup: 0.,
            grid: 0.,
            support: 0.,
        };
        let prices = [span(0, 30, 1.), span(30, 60, 2.), span(60, 120, 3.)];
        let used = [Some(2.), Some(1.), None, Some(1.)];
        assert_eq!(cost(&used, &prices, from, from + SignedDuration::from_hours(4)), [Some(3.), Some(3.), None, None]);
    }
}
