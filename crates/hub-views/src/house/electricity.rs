//! What electricity costs hour by hour, in words and as what a graph shows.

use hub_protocol::electricity::{Contract, Days, ElectricityUse, FeeAt, MarketArea, Pays, PriceSpan, UsualContract};
use hub_words::{Region, day_name, money, planned_day};
use jiff::{
    SignedDuration, Timestamp, ToSpan,
    civil::{Date, DateTime, Time, time},
    tz::TimeZone,
};
use uuid::Uuid;

/// How an hour compares with the rest of its day. Automations see it the same way, in `packages/home/src/electricity.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Cheap,
    Normal,
    Expensive,
}

impl Level {
    pub const ALL: [Self; 3] = [Self::Cheap, Self::Normal, Self::Expensive];

    pub fn name(self) -> &'static str {
        match self {
            Self::Cheap => "Cheap",
            Self::Normal => "Normal",
            Self::Expensive => "Expensive",
        }
    }
}

/// As many hours of a day can be cheap, and as many can be expensive. More of them only if they cost the same.
const MOST_HOURS: usize = 6;
/// And each of them has to differ by this much from the day's average.
const MUCH: f64 = 0.1;

#[derive(Debug, Clone, PartialEq)]
pub struct PriceHour {
    /// What it costs on average, from its start until its end.
    pub all: PriceSpan,
    pub level: Level,
    /// The cheapest and the most expensive part of it. The market can change it every 15 minutes.
    pub between: (f64, f64),
}

impl PriceHour {
    pub fn price(&self) -> f64 {
        self.all.price()
    }

    pub fn has(&self, moment: Timestamp) -> bool {
        self.all.from <= moment && moment < self.all.until
    }
}

/// The hours of a day whose price is known.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceDay {
    pub date: Date,
    pub hours: Vec<PriceHour>,
}

fn start_of(day: Date, zone: &TimeZone) -> Timestamp {
    zone.to_timestamp(day.at(0, 0, 0, 0)).unwrap_or_default()
}

/// From the beginning of today until the end of tomorrow, on the clocks there.
pub fn today_and_tomorrow(now: Timestamp, zone: &TimeZone) -> (Timestamp, Timestamp) {
    let today = zone.to_datetime(now).date();
    (start_of(today, zone), start_of(today.saturating_add(2.days()), zone))
}

/// The average of what is known between two moments, and the cheapest and most expensive part.
fn average(prices: &[PriceSpan], from: Timestamp, until: Timestamp) -> Option<(PriceSpan, (f64, f64))> {
    let mut all = PriceSpan { from, until, electricity: 0., markup: 0., grid: 0., support: 0. };
    let (mut known, mut low, mut high) = (0., f64::MAX, f64::MIN);
    for span in prices {
        let time = span.until.min(until).duration_since(span.from.max(from)).as_secs_f64();
        if time <= 0. {
            continue;
        }
        all.electricity += span.electricity * time;
        all.markup += span.markup * time;
        all.grid += span.grid * time;
        all.support += span.support * time;
        known += time;
        (low, high) = (low.min(span.price()), high.max(span.price()));
    }
    for part in [&mut all.electricity, &mut all.markup, &mut all.grid, &mut all.support] {
        *part /= known;
    }
    (known > 0.).then_some((all, (low, high)))
}

/// The prices by day and hour, on the clocks there. They are in the order of the time.
pub fn price_days(prices: &[PriceSpan], zone: &TimeZone) -> Vec<PriceDay> {
    let Some((first, last)) = prices.first().zip(prices.last()) else { return Vec::new() };
    let mut days = Vec::new();
    let mut date = zone.to_datetime(first.from).date();
    loop {
        let (mut at, end) = (start_of(date, zone), start_of(date.saturating_add(1.day()), zone));
        if at >= last.until || end <= at {
            return days;
        }
        let mut hours = Vec::new();
        while at < end {
            let next = (at + SignedDuration::from_hours(1)).min(end);
            // All that come later begin later.
            let first = prices.partition_point(|span| span.until <= at);
            let of_hour = prices[first..].iter().take_while(|span| span.from < next).copied().collect::<Vec<_>>();
            hours.extend(average(&of_hour, at, next).map(|(all, between)| PriceHour {
                all,
                level: Level::Normal,
                between,
            }));
            at = next;
        }
        set_levels(&mut hours);
        if !hours.is_empty() {
            days.push(PriceDay { date, hours });
        }
        date = date.saturating_add(1.day());
    }
}

fn set_levels(hours: &mut [PriceHour]) {
    let prices: Vec<f64> = hours.iter().map(PriceHour::price).collect();
    let usual = prices.iter().sum::<f64>() / prices.len() as f64;
    for (hour, price) in hours.iter_mut().zip(&prices) {
        if (price - usual).abs() < usual.abs() * MUCH || (price - usual).abs() < 1e-9 {
            continue;
        }
        let (side, level) = if *price < usual { (-1., Level::Cheap) } else { (1., Level::Expensive) };
        if prices.iter().filter(|one| (*one - price) * side > 1e-9).count() < MOST_HOURS {
            hour.level = level;
        }
    }
}

impl PriceDay {
    /// The day in words, and how it is as a whole, such as `0.71 to 1.92 NOK`.
    pub fn about(&self, today: Date, currency: &str) -> (String, String) {
        let prices = || self.hours.iter().map(PriceHour::price);
        let (low, high) = (prices().fold(f64::MAX, f64::min), prices().fold(f64::MIN, f64::max));
        let (low, high) = (price(low, currency), price(high, currency));
        let range = if low == high { high } else { format!("{} to {high}", without_currency(&low, currency)) };
        (planned_day(self.date, today), range)
    }
}

/// Whether nothing differs from hour to hour, so that there is nothing to see in a graph.
pub fn is_flat(days: &[PriceDay]) -> bool {
    let mut prices = days.iter().flat_map(|day| &day.hours).map(|hour| hour.between);
    let Some((first, _)) = prices.next() else { return true };
    let is_same = |(low, high): (f64, f64)| (low - first).abs() < 1e-4 && (high - first).abs() < 1e-4;
    prices.all(is_same) && days.iter().flat_map(|day| &day.hours).next().is_some_and(|hour| is_same(hour.between))
}

/// What a kilowatt-hour costs, such as `0.83 NOK` or `€0.284`. In large currencies, it takes three digits to see a
/// difference.
pub fn price(amount: f64, currency: &str) -> String {
    let digits = if matches!(currency, "EUR" | "USD" | "GBP" | "CHF" | "BGN" | "BAM") { 3 } else { 2 };
    let text = format!("{:.digits$}", amount.abs());
    let is_nothing = text.bytes().all(|digit| matches!(digit, b'0' | b'.'));
    let sign = if amount < 0. && !is_nothing { "−" } else { "" };
    match currency {
        "USD" => format!("{sign}${text}"),
        "EUR" => format!("{sign}€{text}"),
        "GBP" => format!("{sign}£{text}"),
        other => format!("{sign}{text} {other}"),
    }
}

fn without_currency<'a>(words: &'a str, currency: &str) -> &'a str {
    words.strip_suffix(currency).map_or(words, str::trim_end)
}

/// What was used, such as `3.2 kWh`. Always in the same unit, because people compare it.
pub fn used(amount: f64) -> String {
    match amount {
        0. => "0 kWh".into(),
        ..0.01 => "< 0.01 kWh".into(),
        ..1. => format!("{amount:.2} kWh"),
        ..100. => format!("{amount:.1} kWh"),
        _ => format!("{} kWh", hub_words::count(amount.round() as u64)),
    }
}

/// What the price is now, and what comes next.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceNow {
    /// Such as `0.83 NOK`.
    pub price: String,
    pub level: Level,
    /// Such as `Expensive until 20:00. Cheap from 23:00.`
    pub about: String,
}

impl PriceNow {
    /// The first sentence of what it says about the next hours, without a full stop. Empty if there is none.
    pub fn in_short(&self) -> &str {
        self.about.split(". ").next().unwrap_or_default().trim_end_matches('.')
    }
}

/// Hours after each other that are on the same level.
struct Run {
    level: Level,
    from: Timestamp,
    until: Timestamp,
}

fn runs(days: &[PriceDay], from: Timestamp) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for hour in days.iter().flat_map(|day| &day.hours).filter(|hour| hour.all.until > from) {
        match runs.last_mut() {
            Some(run) if run.level == hour.level && run.until == hour.all.from => run.until = hour.all.until,
            _ => runs.push(Run { level: hour.level, from: hour.all.from, until: hour.all.until }),
        }
    }
    runs
}

/// What it costs now and how that goes on. Nothing if nobody knows it.
pub fn price_now(
    days: &[PriceDay],
    spans: &[PriceSpan],
    currency: &str,
    now: Timestamp,
    zone: &TimeZone,
    region: &Region,
) -> Option<PriceNow> {
    let hour = days.iter().flat_map(|day| &day.hours).find(|hour| hour.has(now))?;
    let exact = spans.iter().find(|span| span.from <= now && now < span.until).unwrap_or(&hour.all);
    let today = zone.to_datetime(now).date();
    let at = |moment: Timestamp| {
        let moment = zone.to_datetime(moment);
        let time = region.time(moment.time());
        // Midnight is the end of today, and not a time tomorrow.
        let is_today = moment.date() == today || moment == today.saturating_add(1.day()).at(0, 0, 0, 0);
        if is_today { time } else { format!("{time} tomorrow") }
    };
    let runs = runs(days, now);
    let (here, later) = runs.split_first()?;
    let mut about = match here.level {
        Level::Normal => String::new(),
        level => format!("{} until {}.", level.name(), at(here.until)),
    };
    // The end of what is expensive says all that there is to wait for, if it isn't cheap then.
    let next =
        later.iter().find(|run| run.level == Level::Cheap || here.level == Level::Normal && run.level != Level::Normal);
    if let Some(next) = next {
        let words = format!("{} from {} to {}.", next.level.name(), at(next.from), at(next.until));
        // `from 22:00 tomorrow to 02:00 tomorrow` says it twice.
        let words = match words.matches(" tomorrow").count() {
            2 => words.replacen(" tomorrow", "", 1),
            _ => words,
        };
        about = [about, words].into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" ");
    }
    Some(PriceNow { price: price(exact.price(), currency), level: hour.level, about })
}

/// What a price is made of, line by line, and then all of it. Each line that one of `all` has is there, so that the lines
/// stay where they are while somebody goes from hour to hour.
pub fn made_of(span: &PriceSpan, all: &[PriceSpan], currency: &str) -> Vec<(&'static str, String)> {
    type Part = (&'static str, fn(&PriceSpan) -> f64);
    const PARTS: [Part; 4] = [
        ("Electricity", |span| span.electricity),
        ("Markup", |span| span.markup),
        ("Grid fee", |span| span.grid),
        ("Government support", |span| -span.support),
    ];
    let is_there = |(_, part): &Part| all.iter().chain([span]).any(|span| part(span) != 0.);
    let mut lines: Vec<_> =
        PARTS.into_iter().filter(is_there).map(|(name, part)| (name, price(part(span), currency))).collect();
    // One part is the whole price.
    if lines.len() > 1 {
        lines.push(("Total", price(span.price(), currency)));
    }
    lines
}

/// How much of the time people look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Day,
    Week,
    Month,
}

/// A day, a week or a month, and what is in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stretch {
    pub period: Period,
    pub first: Date,
    pub from: Timestamp,
    pub until: Timestamp,
    /// Where each bar begins and the last one ends: hours of a day, or days.
    pub bars: Vec<Timestamp>,
}

impl Period {
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    pub fn name(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
        }
    }

    /// The one that a day is in.
    pub fn around(self, day: Date, zone: &TimeZone, region: &Region) -> Stretch {
        let first = match self {
            Self::Day => day,
            Self::Week => day.saturating_sub(i64::from(day.weekday().since(region.first_weekday)).days()),
            Self::Month => day.first_of_month(),
        };
        let next = self.after(first, 1);
        let (from, until) = (start_of(first, zone), start_of(next, zone));
        let mut bars = Vec::new();
        match self {
            Self::Day => {
                let mut at = from;
                while at < until {
                    bars.push(at);
                    at += SignedDuration::from_hours(1);
                }
            }
            Self::Week | Self::Month => {
                bars.extend(first.series(1.day()).take_while(|day| *day < next).map(|day| start_of(day, zone)))
            }
        }
        bars.push(until);
        Stretch { period: self, first, from, until, bars }
    }

    fn after(self, first: Date, times: i64) -> Date {
        match self {
            Self::Day => first.saturating_add(times.days()),
            Self::Week => first.saturating_add(times.weeks()),
            Self::Month => first.saturating_add(times.months()),
        }
    }
}

impl Stretch {
    /// The one that is this many later, or earlier.
    pub fn moved(&self, by: i64, zone: &TimeZone, region: &Region) -> Self {
        self.period.around(self.period.after(self.first, by), zone, region)
    }

    /// Such as `Today`, `This week`, `21 to 27 December` or `December 2026`.
    pub fn name(&self, today: Date) -> String {
        let last = self.period.after(self.first, 1).saturating_sub(1.day());
        let is_now = self.first <= today && today <= last;
        match self.period {
            Period::Day => day_name(self.first, today),
            Period::Week if is_now => "This week".into(),
            Period::Week if last.saturating_add(1.day()) <= today && today <= last.saturating_add(1.week()) => {
                "Last week".into()
            }
            Period::Week => {
                let from = if self.first.month() == last.month() { "%-d" } else { "%-d %B" };
                format!("{} to {}", self.first.strftime(from), last.strftime("%-d %B"))
            }
            Period::Month if is_now => "This month".into(),
            Period::Month => self.first.strftime("%B %Y").to_string(),
        }
    }

    /// In how many parts of the same length the hub has to count, so that each bar is some of them. Where the clocks
    /// change, a day is longer or shorter than others.
    pub fn columns(&self) -> u32 {
        let lengths = self.bars.windows(2).map(|ends| ends[1].duration_since(ends[0]));
        let hours = self.until.duration_since(self.from).as_hours() as u32;
        let first = self.bars[1].duration_since(self.bars[0]);
        if lengths.into_iter().all(|length| length == first) { self.bars.len() as u32 - 1 } else { hours }
    }

    /// The name of a bar, such as `14:00 to 15:00` or `Monday 4 January`.
    pub fn of_bar(&self, bar: usize, zone: &TimeZone, region: &Region) -> String {
        let at = |bar: usize| zone.to_datetime(self.bars[bar]);
        match self.period {
            Period::Day => format!("{} to {}", region.time(at(bar).time()), region.time(at(bar + 1).time())),
            _ => at(bar).strftime("%A %-d %B").to_string(),
        }
    }

    /// What is written below a bar, if there is room for it.
    pub fn below_bar(&self, bar: usize, zone: &TimeZone, region: &Region) -> String {
        let at: DateTime = zone.to_datetime(self.bars[bar]);
        match self.period {
            Period::Day => region.hour(at.hour()),
            Period::Week => at.strftime("%a").to_string(),
            Period::Month => at.day().to_string(),
        }
    }
}

/// What a device used in each of the bars, and what that cost.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceUse {
    pub device: Uuid,
    pub used: f64,
    /// Nothing if nobody knows it for most of the time.
    pub cost: Option<f64>,
    pub bars: Vec<(f64, Option<f64>)>,
}

/// What the home used.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HomeUse {
    /// Those that used nothing are left out.
    pub devices: Vec<DeviceUse>,
    /// What the meter for the whole home measured, if there is one.
    pub home: Option<DeviceUse>,
    /// What of that none of the devices says, as [`HomeUse::REST`].
    pub rest: Option<DeviceUse>,
}

impl HomeUse {
    /// What is everything else has no id.
    pub const REST: Uuid = Uuid::nil();

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty() && self.home.is_none()
    }

    /// One of the devices, or everything else.
    pub fn get(&self, id: Uuid) -> Option<&DeviceUse> {
        self.devices.iter().chain(&self.rest).find(|one| one.device == id)
    }

    /// All of it: how much, and what that cost if it's known.
    pub fn sum(&self) -> (f64, Option<f64>) {
        match &self.home {
            Some(home) => (home.used, home.cost),
            None => together(self.devices.iter().map(|one| (one.used, one.cost))),
        }
    }

    pub fn of_bar(&self, bar: usize) -> (f64, Option<f64>) {
        match &self.home {
            Some(home) => home.bars[bar],
            None => together(self.devices.iter().map(|one| one.bars[bar])),
        }
    }
}

/// What is left of all without its parts. A meter and a plug don't say it at the same moment, so that can be a little less
/// than nothing.
fn without(all: (f64, Option<f64>), parts: impl Iterator<Item = (f64, Option<f64>)>) -> (f64, Option<f64>) {
    let mut left = all;
    for (used, cost) in parts {
        left.0 -= used;
        if used > 0. {
            left.1 = left.1.zip(cost).map(|(all, cost)| all - cost);
        }
    }
    (left.0.max(0.), left.1.map(|cost| cost.max(0.)))
}

/// What everything at home used, by bar.
pub fn by_bar(all: &ElectricityUse, stretch: &Stretch) -> HomeUse {
    let bars = stretch.bars.len() - 1;
    let length = stretch.until.duration_since(stretch.from).as_secs_f64();
    let of_device = |device: &hub_protocol::electricity::UsedBy| {
        let mut sums = vec![(0., 0., 0.); bars];
        let columns = device.used.len().max(1) as f64;
        for (column, used) in device.used.iter().enumerate() {
            let Some(used) = used else { continue };
            let middle = (column as f64 + 0.5) / columns * length;
            let begins = |bar: &Timestamp| bar.duration_since(stretch.from).as_secs_f64() <= middle;
            let bar = stretch.bars.partition_point(begins).clamp(1, bars) - 1;
            let (sum, priced, cost) = &mut sums[bar];
            *sum += used;
            if let Some(Some(amount)) = device.cost.get(column) {
                (*priced, *cost) = (*priced + used, *cost + amount);
            }
        }
        let bars = sums.into_iter().map(|(sum, priced, cost)| (sum, (priced > sum * 0.5).then_some(cost))).collect();
        DeviceUse { device: device.device, used: device.all_used(), cost: device.all_cost(), bars }
    };
    let used = |device: &DeviceUse| device.used > 0.;
    let devices: Vec<DeviceUse> = all.devices.iter().map(of_device).filter(used).collect();
    let home = all.home.as_ref().map(of_device).filter(used);
    let rest = home.as_ref().filter(|_| !devices.is_empty()).map(|home| {
        let (used, cost) = without((home.used, home.cost), devices.iter().map(|one| (one.used, one.cost)));
        let bars = home.bars.iter().enumerate();
        let bars = bars.map(|(bar, all)| without(*all, devices.iter().map(|one| one.bars[bar]))).collect();
        DeviceUse { device: HomeUse::REST, used, cost, bars }
    });
    HomeUse { devices, home, rest: rest.filter(used) }
}

/// All of it together: how much, and what it cost if that is known for most of it.
pub fn together<'a>(parts: impl IntoIterator<Item = (f64, Option<f64>)> + 'a) -> (f64, Option<f64>) {
    let (mut used, mut priced, mut cost) = (0., 0., 0.);
    for (amount, costs) in parts {
        used += amount;
        if let Some(costs) = costs {
            (priced, cost) = (priced + amount, cost + costs);
        }
    }
    (used, (priced > used * 0.5).then_some(cost))
}

/// How much and what it cost, such as `3.2 kWh · 4.10 NOK`.
pub fn used_and_cost((amount, cost): (f64, Option<f64>), currency: Option<&str>) -> String {
    let cost = cost.zip(currency).map(|(cost, currency)| money(cost, currency));
    [Some(used(amount)), cost].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// Round amounts from nothing, or from below it, to above the highest one.
pub fn levels(lowest: f64, highest: f64) -> Vec<f64> {
    let (lowest, highest) = (lowest.min(0.), highest.max(0.));
    let raw = ((highest - lowest) / 4.).max(1e-4);
    let power = 10_f64.powf(raw.log10().floor());
    let steps = [1., 2., 2.5, 5., 10.].into_iter().map(|times| times * power);
    let step = steps.into_iter().find(|step| *step >= raw * 0.999).unwrap_or(10. * power);
    let (first, last) = ((lowest / step + 1e-6).floor() as i64, (highest / step - 1e-6).ceil() as i64);
    (first..=last.max(first + 1)).map(|times| times as f64 * step).collect()
}

/// A level beside the graph, with as many digits as its steps need.
pub fn level_name(level: f64, levels: &[f64]) -> String {
    let step = levels.windows(2).next().map_or(1., |two| two[1] - two[0]);
    let digits = (0..4).find(|digits| ((step * 10_f64.powi(*digits)).fract() - 0.5).abs() > 0.499).unwrap_or(4);
    let text = format!("{:.*}", digits as usize, level.abs());
    if level < -1e-9 { format!("−{text}") } else { text }
}

fn days_in_words(days: Days) -> &'static str {
    match days {
        Days::Every => "",
        Days::Workdays => " on weekdays",
        Days::Weekend => " on weekends",
    }
}

/// When another grid fee counts, such as `22:00 to 06:00 on weekdays`.
pub fn fee_times(fee: &FeeAt, region: &Region) -> String {
    let days = days_in_words(fee.days);
    match fee.from == fee.until {
        true if fee.days == Days::Every => "Always".into(),
        true => hub_words::capital(days.trim_start().trim_start_matches("on ")),
        false => format!("{} to {}{days}", region.time(fee.from), region.time(fee.until)),
    }
}

/// What the home pays, line by line.
pub fn about_contract(contract: &Contract, areas: &[MarketArea], region: &Region) -> Vec<(&'static str, Vec<String>)> {
    let price = |amount: f64| price(amount, &contract.currency);
    let mut lines = Vec::new();
    match &contract.pays {
        Pays::Market { area, tax } => {
            let name = areas.iter().find(|one| one.id == *area).map(|one| format!("{} ({area})", one.name));
            let words = format!("Market price in {}", name.unwrap_or_else(|| area.clone()));
            let tax = (*tax != 0.).then(|| format!("Plus {}% tax", hub_words::plain(*tax)));
            lines.push(("Electricity", [words].into_iter().chain(tax).collect()));
        }
        Pays::Fixed { price: amount } => {
            lines.push(("Electricity", vec![format!("Fixed price of {}", price(*amount))]));
        }
    }
    if contract.markup != 0. {
        lines.push(("Markup", vec![price(contract.markup)]));
    }
    if contract.grid.usual != 0. || !contract.grid.at_times.is_empty() {
        let others =
            contract.grid.at_times.iter().map(|fee| format!("{}: {}", fee_times(fee, region), price(fee.price)));
        lines.push(("Grid fee", [price(contract.grid.usual)].into_iter().chain(others).collect()));
    }
    if let (Some(support), Pays::Market { .. }) = (contract.support, &contract.pays) {
        let words = format!("{}% of the price above {}", hub_words::plain(support.share), price(support.above));
        lines.push(("Government support", vec![words]));
    }
    lines
}

/// What people can pay in, for what the hub doesn't guess right.
pub const CURRENCIES: [&str; 20] = [
    "AUD", "CAD", "CHF", "CZK", "DKK", "EUR", "GBP", "HUF", "INR", "ISK", "JPY", "NOK", "NZD", "PLN", "RON", "RSD",
    "SEK", "TRY", "USD", "ZAR",
];

/// What somebody has typed. Nothing typed is nothing to pay, and what isn't a number is a mistake.
pub fn amount(text: &str) -> Option<f64> {
    let text: String = text.chars().filter(|letter| !letter.is_whitespace()).collect();
    let text = text.trim_end_matches('%').replace(',', ".").replace('−', "-");
    if text.is_empty() { Some(0.) } else { text.parse().ok().filter(|number: &f64| number.is_finite()) }
}

/// The same for a field that somebody can change. Nothing to pay is an empty field.
pub fn amount_text(amount: f64) -> String {
    let rounded = (amount * 10_000.).round() / 10_000.;
    if rounded == 0. { String::new() } else { rounded.to_string() }
}

/// Which of the usual contracts one is the most like.
pub fn closest(contract: &Contract, usual: &[UsualContract]) -> usize {
    let is_same = |one: &UsualContract| match (&one.contract.pays, &contract.pays) {
        (Pays::Market { .. }, Pays::Market { .. }) => true,
        (Pays::Fixed { price: one }, Pays::Fixed { price: other }) => (one - other).abs() < 1e-6,
        _ => false,
    };
    let is_kind = |one: &UsualContract| matches!(one.contract.pays, Pays::Market { .. }) == contract.area().is_some();
    usual.iter().position(is_same).or_else(|| usual.iter().rposition(is_kind)).unwrap_or_default()
}

/// Each half hour of a day, and these in between.
pub fn times_of_day(also: &[Time]) -> Vec<Time> {
    let half = |half: i8| time(half / 2, half % 2 * 30, 0, 0);
    let mut all: Vec<Time> = (0..48).map(half).chain(also.iter().copied()).collect();
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use hub_protocol::electricity::{GridFee, Support, UsedBy};
    use jiff::civil::date;

    use super::*;

    fn oslo() -> TimeZone {
        TimeZone::get("Europe/Oslo").unwrap()
    }

    fn norwegian() -> Region {
        Region::from_locale("nb-NO")
    }

    /// From midnight on, one price for each hour.
    fn hourly(day: Date, prices: &[f64]) -> Vec<PriceSpan> {
        let start = start_of(day, &oslo());
        let hour = |index: usize| start + SignedDuration::from_hours(index as i64);
        let span = |(index, price): (usize, &f64)| PriceSpan {
            from: hour(index),
            until: hour(index + 1),
            electricity: *price,
            markup: 0.,
            grid: 0.,
            support: 0.,
        };
        prices.iter().enumerate().map(span).collect()
    }

    /// Cheap at night, and expensive in the morning and in the evening.
    fn usual_day() -> Vec<f64> {
        let mut day = vec![1.; 24];
        day[1..5].fill(0.5);
        day[7..9].fill(1.6);
        day[17..20].fill(1.8);
        day
    }

    #[test]
    fn hours_are_cheap_or_expensive_for_their_day() {
        let day = date(2027, 1, 2);
        let days = price_days(&hourly(day, &usual_day()), &oslo());
        assert_eq!((days.len(), days[0].date, days[0].hours.len()), (1, day, 24));
        let of =
            |level| days[0].hours.iter().enumerate().filter(move |(_, hour)| hour.level == level).map(|(at, _)| at);
        assert_eq!(of(Level::Cheap).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(of(Level::Expensive).collect::<Vec<_>>(), [7, 8, 17, 18, 19]);
        let flat = price_days(&hourly(day, &[0.7; 24]), &oslo());
        assert!(is_flat(&flat) && !is_flat(&days));
        assert!(flat[0].hours.iter().all(|hour| hour.level == Level::Normal));
    }

    #[test]
    fn it_says_what_to_wait_for() {
        let day = date(2027, 1, 2);
        let (spans, zone, region) = (hourly(day, &usual_day()), oslo(), norwegian());
        let days = price_days(&spans, &zone);
        let now = |hour: i8| {
            let now = zone.to_timestamp(day.at(hour, 20, 0, 0)).unwrap();
            let now = price_now(&days, &spans, "NOK", now, &zone, &region).unwrap();
            (now.price, now.level, now.about)
        };
        assert_eq!(now(2), ("0.50 NOK".into(), Level::Cheap, "Cheap until 05:00.".into()));
        assert_eq!(now(8).2, "Expensive until 09:00.");
        assert_eq!(now(12), ("1.00 NOK".into(), Level::Normal, "Expensive from 17:00 to 20:00.".into()));
        assert_eq!(now(22).2, "");
        let both = [spans.clone(), hourly(date(2027, 1, 3), &usual_day())].concat();
        let days = price_days(&both, &zone);
        let evening = zone.to_timestamp(day.at(18, 0, 0, 0)).unwrap();
        let now = price_now(&days, &both, "NOK", evening, &zone, &region).unwrap();
        assert_eq!(now.about, "Expensive until 20:00. Cheap from 01:00 to 05:00 tomorrow.");
    }

    #[test]
    fn a_price_is_as_exact_as_people_need_it() {
        assert_eq!(price(0.834, "NOK"), "0.83 NOK");
        assert_eq!(price(0.2836, "EUR"), "€0.284");
        assert_eq!(price(-0.031, "NOK"), "−0.03 NOK");
        assert_eq!(price(-0.0001, "NOK"), "0.00 NOK");
        assert_eq!(
            [0., 0.004, 0.25, 3.24, 1234.].map(used).join(", "),
            "0 kWh, < 0.01 kWh, 0.25 kWh, 3.2 kWh, 1,234 kWh"
        );
        let days = price_days(&hourly(date(2027, 1, 2), &usual_day()), &oslo());
        assert_eq!(days[0].about(date(2027, 1, 1), "NOK"), ("Tomorrow".into(), "0.50 to 1.80 NOK".into()));
    }

    #[test]
    fn a_price_says_what_it_is_made_of() {
        let from = Timestamp::UNIX_EPOCH;
        let span = PriceSpan { from, until: from, electricity: 2.5, markup: 0., grid: 0.45, support: 1.35 };
        let lines = made_of(&span, &[], "NOK");
        let lines: Vec<_> = lines.iter().map(|(name, words)| format!("{name} {words}")).collect();
        assert_eq!(
            lines,
            ["Electricity 2.50 NOK", "Grid fee 0.45 NOK", "Government support −1.35 NOK", "Total 1.60 NOK"]
        );
    }

    #[test]
    fn a_month_with_another_clock_is_counted_by_the_hour() {
        let (zone, region) = (oslo(), norwegian());
        let january = Period::Month.around(date(2027, 1, 2), &zone, &region);
        assert_eq!((january.columns(), january.bars.len()), (31, 32));
        assert_eq!(january.name(date(2027, 1, 2)), "This month");
        // The clocks go forward on the 28th.
        let march = january.moved(2, &zone, &region);
        assert_eq!((march.columns(), march.bars.len(), march.name(date(2027, 1, 2))), (743, 32, "March 2027".into()));
        assert_eq!(Period::Day.around(date(2027, 3, 28), &zone, &region).columns(), 23);
        let week = Period::Week.around(date(2027, 1, 2), &zone, &region);
        assert_eq!((week.first, week.name(date(2027, 1, 2))), (date(2026, 12, 28), "This week".into()));
        assert_eq!(week.moved(-1, &zone, &region).name(date(2027, 1, 2)), "Last week");
        assert_eq!(week.moved(-3, &zone, &region).name(date(2027, 1, 2)), "7 to 13 December");

        let all = ElectricityUse {
            devices: vec![UsedBy { device: Uuid::nil(), used: vec![Some(1.); 743], cost: vec![Some(0.5); 743] }],
            home: None,
        };
        let bars = by_bar(&all, &march).devices.remove(0).bars;
        assert_eq!([bars[0], bars[27], bars[30]], [(24., Some(12.)), (23., Some(11.5)), (24., Some(12.))]);
    }

    #[test]
    fn a_meter_for_the_whole_home_says_what_everything_else_used() {
        let day = Period::Day.around(date(2027, 1, 2), &oslo(), &norwegian());
        let of = |id: u128, used: f64, cost: Option<f64>| UsedBy {
            device: Uuid::from_u128(id),
            used: vec![Some(used); 24],
            cost: vec![cost; 24],
        };
        let mut all =
            ElectricityUse { devices: vec![of(1, 1., Some(2.)), of(2, 0., None)], home: Some(of(3, 1.5, Some(3.))) };
        let known = by_bar(&all, &day);
        assert_eq!((known.devices.len(), known.sum(), known.of_bar(3)), (1, (36., Some(72.)), (1.5, Some(3.))));
        let rest = known.get(HomeUse::REST).unwrap();
        assert_eq!((rest.used, rest.cost, rest.bars[3]), (12., Some(24.), (0.5, Some(1.))));
        // The devices never say more than the meter.
        all.home = Some(of(3, 0.9, Some(1.8)));
        assert_eq!(by_bar(&all, &day).rest, None);
        all.home = None;
        assert_eq!((by_bar(&all, &day).sum(), by_bar(&all, &day).rest), ((24., Some(48.)), None));
    }

    #[test]
    fn what_was_used_says_what_it_cost_only_if_that_is_known() {
        let (used, cost) = together([(2., Some(3.)), (1., None)]);
        assert_eq!(used_and_cost((used, cost), Some("NOK")), "3.0 kWh · 3.00 NOK");
        assert_eq!(used_and_cost(together([(2., None), (1., Some(1.))]), Some("NOK")), "3.0 kWh");
    }

    #[test]
    fn levels_begin_at_nothing() {
        let names = |low, high| {
            let all = levels(low, high);
            all.iter().map(|level| level_name(*level, &all)).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(names(0.5, 1.8), "0.0 0.5 1.0 1.5 2.0");
        assert_eq!(names(-0.1, 0.9), "−0.25 0.00 0.25 0.50 0.75 1.00");
        assert_eq!(names(3., 90.), "0 25 50 75 100");
    }

    #[test]
    fn a_contract_reads_like_a_bill() {
        let contract = Contract {
            currency: "NOK".into(),
            pays: Pays::Market { area: "NO2".into(), tax: 25. },
            markup: 0.05,
            grid: GridFee {
                usual: 0.45,
                at_times: vec![
                    FeeAt { price: 0.3, days: Days::Every, from: time(22, 0, 0, 0), until: time(6, 0, 0, 0) },
                    FeeAt { price: 0.3, days: Days::Weekend, from: time(0, 0, 0, 0), until: time(0, 0, 0, 0) },
                ],
            },
            support: Some(Support { above: 0.99, share: 90. }),
        };
        let area = MarketArea { id: "NO2".into(), name: "Southern Norway".into(), country: "NO".into() };
        let lines = about_contract(&contract, &[area], &norwegian());
        let lines: Vec<_> = lines.into_iter().map(|(name, words)| format!("{name}: {}", words.join(" | "))).collect();
        assert_eq!(
            lines,
            [
                "Electricity: Market price in Southern Norway (NO2) | Plus 25% tax",
                "Markup: 0.05 NOK",
                "Grid fee: 0.45 NOK | 22:00 to 06:00: 0.30 NOK | Weekends: 0.30 NOK",
                "Government support: 90% of the price above 0.99 NOK",
            ]
        );
    }

    #[test]
    fn what_people_type_is_understood() {
        assert_eq!(amount(" 0,0495 "), Some(0.0495));
        assert_eq!(
            [amount(""), amount("25 %"), amount("−0.1"), amount("a lot")],
            [Some(0.), Some(25.), Some(-0.1), None]
        );
        assert_eq!([amount_text(0.5625), amount_text(0.), amount_text(25.)], ["0.5625", "", "25"]);
        let half_past = time(0, 45, 0, 0);
        assert_eq!(times_of_day(&[half_past, time(6, 0, 0, 0)]).len(), 49);
    }

    #[test]
    fn a_contract_is_like_a_usual_one() {
        let contract =
            |pays| Contract { currency: "NOK".into(), pays, markup: 0., grid: GridFee::default(), support: None };
        let market = || Pays::Market { area: "NO2".into(), tax: 25. };
        let usual =
            |name: &str, pays| UsualContract { name: name.into(), about: String::new(), contract: contract(pays) };
        let all = [
            usual("Market", market()),
            usual("State", Pays::Fixed { price: 0.5625 }),
            usual("Fixed", Pays::Fixed { price: 0. }),
        ];
        let at = |pays| all[closest(&contract(pays), &all)].name.as_str().to_owned();
        assert_eq!(at(Pays::Market { area: "NO1".into(), tax: 0. }), "Market");
        assert_eq!([at(Pays::Fixed { price: 0.5625 }), at(Pays::Fixed { price: 0.9 })], ["State", "Fixed"]);
    }
}
