//! What each time costs at home.

use hub_protocol::electricity::{Contract, Pays, PriceSpan};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};

use crate::market::MarketSpan;

/// Prices on the market and grid fees begin at these, everywhere in the world.
pub const PIECE: SignedDuration = SignedDuration::from_mins(15);

/// The piece that a moment is in begins then.
pub fn begin_of(at: Timestamp) -> Timestamp {
    let (seconds, piece) = (at.as_second(), PIECE.as_secs());
    Timestamp::from_second(seconds - seconds.rem_euclid(piece)).unwrap_or(at)
}

/// What a home pays between two moments, as far as it's known. Times that follow each other and cost the same are one.
pub fn count(
    contract: &Contract,
    market: &[MarketSpan],
    (from, until): (Timestamp, Timestamp),
    zone: &TimeZone,
) -> Vec<PriceSpan> {
    let mut all: Vec<PriceSpan> = Vec::new();
    let needs_market = matches!(contract.pays, Pays::Market { .. });
    let mut left = market.iter().skip_while(|span| span.until <= from).peekable();
    let mut at = begin_of(from);
    while at < until {
        while left.peek().is_some_and(|span| span.until <= at) {
            left.next();
        }
        let price = left.peek().filter(|span| span.from <= at).map(|span| span.price);
        // Far from what is known, each piece would be looked at for nothing.
        if needs_market && price.is_none() {
            match left.peek() {
                Some(next) => at = begin_of(next.from).max(at + PIECE),
                None => break,
            }
            continue;
        }
        let end = at + PIECE;
        if let Some(span) = contract.price(at, end, zone.to_datetime(at), price) {
            match all.last_mut().filter(|last| last.until == at && last.is_same(&span)) {
                Some(last) => last.until = end,
                None => all.push(span),
            }
        }
        at = end;
    }
    all
}

#[cfg(test)]
mod tests {
    use hub_protocol::electricity::{Days, FeeAt, GridFee};
    use jiff::civil::time;

    use super::*;

    fn contract(pays: Pays) -> Contract {
        let night = FeeAt { price: 0.2, days: Days::Every, from: time(22, 0, 0, 0), until: time(6, 0, 0, 0) };
        Contract {
            currency: "NOK".into(),
            pays,
            markup: 0.,
            grid: GridFee { usual: 0.5, at_times: vec![night] },
            support: None,
        }
    }

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn shown(all: &[PriceSpan]) -> Vec<(String, f64)> {
        all.iter().map(|one| (one.from.strftime("%d %H:%M").to_string(), one.price())).collect()
    }

    #[test]
    fn a_day_with_a_fixed_price_has_as_many_prices_as_the_grid_fee() {
        let oslo = TimeZone::get("Europe/Oslo").unwrap();
        let day = (at("2027-01-01T23:00:00Z"), at("2027-01-02T23:00:00Z"));
        let all = count(&contract(Pays::Fixed { price: 1. }), &[], day, &oslo);
        let of = |from: &str, price: f64| (from.to_owned(), price);
        assert_eq!(shown(&all), [of("01 23:00", 1.2), of("02 05:00", 1.5), of("02 21:00", 1.2)]);
        assert_eq!(all[2].until, day.1);
    }

    #[test]
    fn an_hour_of_the_market_can_have_two_grid_fees_and_gaps_stay() {
        let pays = Pays::Market { area: "NO2".into(), tax: 0. };
        let hour = |from: &str, price| {
            let from = at(from);
            MarketSpan { from, until: from + SignedDuration::from_hours(1), price }
        };
        let market =
            [hour("2027-01-02T04:00:00Z", 1.), hour("2027-01-02T05:00:00Z", 1.), hour("2027-01-02T09:00:00Z", 2.)];
        let day = (at("2027-01-01T23:00:00Z"), at("2027-01-02T23:00:00Z"));
        let oslo = TimeZone::get("Europe/Oslo").unwrap();
        let all = count(&contract(pays.clone()), &market, day, &oslo);
        let of = |from: &str, price: f64| (from.to_owned(), price);
        assert_eq!(shown(&all), [of("02 04:00", 1.2), of("02 05:00", 1.5), of("02 09:00", 2.5)]);
        assert_eq!((all[1].until, all[2].until), (at("2027-01-02T06:00:00Z"), at("2027-01-02T10:00:00Z")));
        // From the middle of an hour on.
        let rest = count(&contract(pays), &market, (at("2027-01-02T05:20:00Z"), day.1), &oslo);
        assert_eq!(rest[0].from, at("2027-01-02T05:15:00Z"));
    }
}
