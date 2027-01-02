//! What electricity costs at home, and which devices use how much of it.
//!
//! Somebody says once what the home pays, as it is on their bills. From that and from the prices on the market, the hub
//! knows what each hour costs. All amounts are for a kilowatt-hour, in the money of the home and with all taxes.

use jiff::{
    Timestamp,
    civil::{DateTime, Time},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// What a home pays for its electricity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contract {
    /// Three letters (ISO 4217), such as `NOK`.
    pub currency: String,
    pub pays: Pays,
    /// What the supplier adds to it.
    #[serde(default)]
    pub markup: f64,
    /// What it costs to get it home. Where the electricity itself has another price at night, that can be in here, too.
    #[serde(default)]
    pub grid: GridFee,
    /// What the state pays when it's expensive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support: Option<Support>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Pays {
    /// As much as on the market, where the price changes up to four times an hour.
    Market {
        /// The id of a [`MarketArea`], such as `NO2`.
        area: String,
        /// In percent. Prices on the market have none.
        #[serde(default)]
        tax: f64,
    },
    Fixed {
        price: f64,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GridFee {
    pub usual: f64,
    /// At other times. The first one that fits counts.
    #[serde(default)]
    pub at_times: Vec<FeeAt>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeeAt {
    pub price: f64,
    #[serde(default)]
    pub days: Days,
    /// On the clocks at home. It can be over midnight, and is the whole day if both are the same.
    pub from: Time,
    pub until: Time,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Days {
    #[default]
    Every,
    Workdays,
    Weekend,
}

/// The state pays a share of what the price on the market is above a limit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Support {
    pub above: f64,
    /// In percent.
    pub share: f64,
}

/// A part of the world where electricity has the same price on the market.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketArea {
    /// As the markets call it, such as `NO2`.
    pub id: String,
    /// Such as `Southwest Norway`.
    pub name: String,
    /// Two capital letters (ISO 3166-1).
    pub country: String,
}

/// What a kilowatt-hour costs from one moment until another, and what that is made of.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PriceSpan {
    pub from: Timestamp,
    pub until: Timestamp,
    pub electricity: f64,
    #[serde(default, skip_serializing_if = "is_nothing")]
    pub markup: f64,
    #[serde(default, skip_serializing_if = "is_nothing")]
    pub grid: f64,
    /// What the state pays of it.
    #[serde(default, skip_serializing_if = "is_nothing")]
    pub support: f64,
}

fn is_nothing(amount: &f64) -> bool {
    *amount == 0.
}

impl PriceSpan {
    /// Everything together.
    pub fn price(&self) -> f64 {
        self.electricity + self.markup + self.grid - self.support
    }

    /// Whether it costs the same as another one, for the same reasons.
    pub fn is_same(&self, other: &Self) -> bool {
        Self { from: other.from, until: other.until, ..*self } == *other
    }
}

/// What there is to know about the price.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Electricity {
    /// Nothing until somebody has said what the home pays.
    #[serde(default)]
    pub contract: Option<Contract>,
    /// Without gaps and in the order of the time, as far as they are known. Those of tomorrow come in the afternoon.
    #[serde(default)]
    pub prices: Vec<PriceSpan>,
    /// Who says what it costs on the market, and where that is on the web.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PriceSource>,
    /// Why there are no new ones, in words for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceSource {
    pub name: String,
    pub address: String,
}

/// Somebody says what the home pays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveContract {
    pub contract: Contract,
    /// Not only from now on, because it was wrong before.
    #[serde(default)]
    pub also_before: bool,
}

/// What people can choose from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContractChoices {
    pub areas: Vec<MarketArea>,
    /// What is usual where the home is, to begin with. People still have to compare it with their bill.
    #[serde(default)]
    pub usual: Vec<UsualContract>,
}

/// A kind of contract that many homes have.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsualContract {
    /// Such as `Market price`.
    pub name: String,
    pub about: String,
    pub contract: Contract,
}

/// What the devices used from one time until another.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ElectricityUse {
    /// Those that used most are the first. The meter for the whole home isn't one of them.
    pub devices: Vec<UsedBy>,
    /// What everything at home used, also what no device says, if there is a meter that measures that. It has no
    /// columns while that has said nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<UsedBy>,
}

/// The device that measures what the whole home uses, such as a reader on the electricity meter. Otherwise, all of it would
/// count twice: there and at the devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeMeter {
    /// Nothing takes it back.
    pub device: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsedBy {
    pub device: Uuid,
    /// In kilowatt-hours, for each of the columns that were asked for. Nothing where nobody knows it.
    pub used: Vec<Option<f64>>,
    /// What that cost. Nothing where nobody knows the price.
    #[serde(default)]
    pub cost: Vec<Option<f64>>,
}

impl UsedBy {
    pub fn all_used(&self) -> f64 {
        self.used.iter().flatten().sum()
    }

    /// What all of it cost, or nothing if nobody knows that for most of it.
    pub fn all_cost(&self) -> Option<f64> {
        let known: f64 = self.used.iter().zip(&self.cost).filter_map(|(used, cost)| cost.and(*used)).sum();
        (known >= self.all_used() * 0.5 && known > 0.).then(|| self.cost.iter().flatten().sum())
    }
}

impl FeeAt {
    fn fits(&self, at: DateTime) -> bool {
        let is_weekend = at.weekday().to_monday_zero_offset() >= 5;
        let is_day = match self.days {
            Days::Every => true,
            Days::Workdays => !is_weekend,
            Days::Weekend => is_weekend,
        };
        let now = at.time();
        is_day
            && match self.from.cmp(&self.until) {
                std::cmp::Ordering::Less => self.from <= now && now < self.until,
                std::cmp::Ordering::Equal => true,
                std::cmp::Ordering::Greater => self.from <= now || now < self.until,
            }
    }
}

impl GridFee {
    /// At a time on the clocks at home.
    pub fn at(&self, at: DateTime) -> f64 {
        self.at_times.iter().find(|fee| fee.fits(at)).map_or(self.usual, |fee| fee.price)
    }
}

impl Contract {
    /// Where the price comes from, if it's that of the market.
    pub fn area(&self) -> Option<&str> {
        match &self.pays {
            Pays::Market { area, .. } => Some(area),
            Pays::Fixed { .. } => None,
        }
    }

    /// What the home pays from one moment until another, where the clocks at home show `at` when it begins. `market` is the
    /// price there without taxes, in the same money. Nothing if it's needed and nobody knows it.
    pub fn price(&self, from: Timestamp, until: Timestamp, at: DateTime, market: Option<f64>) -> Option<PriceSpan> {
        let electricity = match &self.pays {
            Pays::Market { tax, .. } => market? * (1. + tax / 100.),
            Pays::Fixed { price } => *price,
        };
        let support = match (self.support, &self.pays) {
            (Some(Support { above, share }), Pays::Market { .. }) => (electricity - above).max(0.) * share / 100.,
            _ => 0.,
        };
        let grid = self.grid.at(at);
        Some(PriceSpan { from, until, electricity, markup: self.markup, grid, support })
    }

    /// What is wrong with it, in words for people.
    pub fn problem(&self) -> Option<&'static str> {
        /// Nobody pays as much, in no currency, so it's a mistake.
        const MOST: f64 = 1_000_000.;
        let mut amounts = vec![self.markup, self.grid.usual];
        amounts.extend(self.grid.at_times.iter().map(|fee| fee.price));
        let mut shares = Vec::new();
        match &self.pays {
            Pays::Market { tax, .. } => shares.push(*tax),
            Pays::Fixed { price } => amounts.push(*price),
        }
        if let Some(Support { above, share }) = self.support {
            amounts.push(above);
            shares.push(share);
        }
        if !(self.currency.len() == 3 && self.currency.bytes().all(|letter| letter.is_ascii_uppercase())) {
            Some("Enter the currency with three letters, such as EUR")
        } else if amounts.iter().any(|amount| !(-MOST..=MOST).contains(amount)) {
            Some("One of the prices is too large")
        } else if shares.iter().any(|share| !(0. ..=100.).contains(share)) {
            Some("Enter a percentage from 0 to 100")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::{SignedDuration, civil::time};

    use super::*;

    fn norwegian() -> Contract {
        let cheaper = |days, from, until| FeeAt { price: 0.3, days, from, until };
        Contract {
            currency: "NOK".into(),
            pays: Pays::Market { area: "NO2".into(), tax: 25. },
            markup: 0.05,
            grid: GridFee {
                usual: 0.45,
                at_times: vec![
                    cheaper(Days::Every, time(22, 0, 0, 0), time(6, 0, 0, 0)),
                    cheaper(Days::Weekend, Time::midnight(), Time::midnight()),
                ],
            },
            support: Some(Support { above: 1., share: 90. }),
        }
    }

    fn at(contract: &Contract, moment: &str, market: Option<f64>) -> Option<PriceSpan> {
        let from = Timestamp::UNIX_EPOCH;
        contract.price(from, from + SignedDuration::from_mins(15), moment.parse().unwrap(), market)
    }

    #[test]
    fn a_price_has_everything_that_people_pay() {
        let all = norwegian();
        let day = at(&all, "2027-01-04T12:00", Some(0.4)).unwrap();
        assert_eq!((day.electricity, day.markup, day.grid, day.support), (0.5, 0.05, 0.45, 0.));
        assert!((day.price() - 1.).abs() < 1e-9);
        // 2 on the market are 2.5 with taxes, and the state pays 90% of what is above 1.
        let dear = at(&all, "2027-01-04T23:00", Some(2.)).unwrap();
        assert!((dear.support - 1.35).abs() < 1e-9 && (dear.price() - 1.5).abs() < 1e-9, "{dear:?}");
        assert_eq!(at(&all, "2027-01-04T12:00", None), None);
    }

    #[test]
    fn the_grid_fee_goes_by_the_clocks_at_home() {
        let all = norwegian();
        let grid = |moment: &str| at(&all, moment, Some(0.)).unwrap().grid;
        assert_eq!(grid("2027-01-04T05:45"), 0.3);
        assert_eq!(grid("2027-01-04T06:00"), 0.45);
        assert_eq!(grid("2027-01-04T22:00"), 0.3);
        assert_eq!(grid("2027-01-03T12:00"), 0.3, "a Sunday");
    }

    #[test]
    fn a_fixed_price_needs_no_market() {
        let fixed = Contract { pays: Pays::Fixed { price: 0.56 }, ..norwegian() };
        let day = at(&fixed, "2027-01-04T12:00", None).unwrap();
        assert!((day.price() - 1.06).abs() < 1e-9 && day.support == 0., "{day:?}");
        assert_eq!((fixed.area(), norwegian().area()), (None, Some("NO2")));
    }

    #[test]
    fn mistakes_are_noticed() {
        assert_eq!(norwegian().problem(), None);
        assert!(Contract { currency: "kr".into(), ..norwegian() }.problem().is_some());
        assert!(Contract { markup: f64::NAN, ..norwegian() }.problem().is_some());
        let pays = Pays::Market { area: "NO2".into(), tax: 250. };
        assert!(Contract { pays, ..norwegian() }.problem().is_some());
    }

    #[test]
    fn costs_are_only_said_if_most_of_them_are_known() {
        let used = |cost: [Option<f64>; 3]| UsedBy {
            device: Uuid::nil(),
            used: vec![Some(1.), None, Some(2.)],
            cost: cost.to_vec(),
        };
        assert_eq!(used([Some(0.5), None, Some(3.)]).all_cost(), Some(3.5));
        assert_eq!(used([Some(0.5), None, None]).all_cost(), None);
        assert_eq!(used([None, None, Some(3.)]).all_cost(), Some(3.));
    }
}
