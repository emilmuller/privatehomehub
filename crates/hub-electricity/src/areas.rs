//! Where electricity has which price on the market, and what people there usually pay on top of it.

use hub_protocol::{
    Location,
    electricity::{Contract, GridFee, MarketArea, Pays, Support, UsualContract},
};

/// The areas of Europe's common market, by country: what the market calls each, and what people do.
const AREAS: &[(&str, &[(&str, &str)])] = &[
    ("AT", &[("AT", "Austria")]),
    ("BE", &[("BE", "Belgium")]),
    ("BG", &[("BG", "Bulgaria")]),
    ("CH", &[("CH", "Switzerland")]),
    ("CZ", &[("CZ", "Czechia")]),
    ("DE", &[("DE-LU", "Germany and Luxembourg")]),
    ("DK", &[("DK1", "Denmark west of the Great Belt"), ("DK2", "Denmark east of the Great Belt")]),
    ("EE", &[("EE", "Estonia")]),
    ("ES", &[("ES", "Spain")]),
    ("FI", &[("FI", "Finland")]),
    ("FR", &[("FR", "France")]),
    ("GR", &[("GR", "Greece")]),
    ("HR", &[("HR", "Croatia")]),
    ("HU", &[("HU", "Hungary")]),
    ("IE", &[("IE(SEM)", "Ireland")]),
    (
        "IT",
        &[
            ("IT-North", "Northern Italy"),
            ("IT-Centre-North", "Central Italy, north"),
            ("IT-Centre-South", "Central Italy, south"),
            ("IT-South", "Southern Italy"),
            ("IT-Calabria", "Calabria"),
            ("IT-Sicily", "Sicily"),
            ("IT-Sardinia", "Sardinia"),
        ],
    ),
    ("LT", &[("LT", "Lithuania")]),
    ("LU", &[("DE-LU", "Germany and Luxembourg")]),
    ("LV", &[("LV", "Latvia")]),
    ("ME", &[("ME", "Montenegro")]),
    ("NL", &[("NL", "Netherlands")]),
    (
        "NO",
        &[
            ("NO1", "Eastern Norway"),
            ("NO2", "Southern and southwestern Norway"),
            ("NO3", "Central Norway"),
            ("NO4", "Northern Norway"),
            ("NO5", "Western Norway"),
        ],
    ),
    ("PL", &[("PL", "Poland")]),
    ("PT", &[("PT", "Portugal")]),
    ("RO", &[("RO", "Romania")]),
    ("RS", &[("RS", "Serbia")]),
    (
        "SE",
        &[
            ("SE1", "Northern Sweden (Luleå)"),
            ("SE2", "North central Sweden (Sundsvall)"),
            ("SE3", "South central Sweden (Stockholm)"),
            ("SE4", "Southern Sweden (Malmö)"),
        ],
    ),
    ("SI", &[("SI", "Slovenia")]),
    ("SK", &[("SK", "Slovakia")]),
];

/// What people pay in, and the tax on electricity for homes in percent, as of January 2027.
const MONEY: &[(&str, &str, f64)] = &[
    ("AT", "EUR", 20.),
    ("BE", "EUR", 6.),
    ("BG", "EUR", 20.),
    ("CH", "CHF", 8.1),
    ("CZ", "CZK", 21.),
    ("DE", "EUR", 19.),
    ("DK", "DKK", 25.),
    ("EE", "EUR", 24.),
    ("ES", "EUR", 21.),
    ("FI", "EUR", 25.5),
    ("FR", "EUR", 20.),
    ("GR", "EUR", 6.),
    ("HR", "EUR", 13.),
    ("HU", "HUF", 27.),
    ("IE", "EUR", 9.),
    ("IT", "EUR", 10.),
    ("LT", "EUR", 21.),
    ("LU", "EUR", 8.),
    ("LV", "EUR", 21.),
    ("ME", "EUR", 21.),
    ("NL", "EUR", 21.),
    ("NO", "NOK", 25.),
    ("PL", "PLN", 23.),
    ("PT", "EUR", 23.),
    ("RO", "RON", 21.),
    ("RS", "RSD", 20.),
    ("SE", "SEK", 25.),
    ("SI", "EUR", 22.),
    ("SK", "EUR", 23.),
    // Without a common market, but with prices that go by the clock.
    ("AU", "AUD", 10.),
    ("CA", "CAD", 5.),
    ("GB", "GBP", 5.),
    ("IS", "ISK", 24.),
    ("JP", "JPY", 10.),
    ("NZ", "NZD", 15.),
    ("US", "USD", 0.),
];

/// All of them, each once.
pub fn all() -> Vec<MarketArea> {
    let mut all: Vec<MarketArea> = Vec::new();
    for (country, areas) in AREAS {
        for (id, name) in *areas {
            if !all.iter().any(|area| area.id == *id) {
                all.push(MarketArea { id: (*id).into(), name: (*name).into(), country: (*country).into() });
            }
        }
    }
    all
}

pub fn is_known(area: &str) -> bool {
    AREAS.iter().any(|(_, areas)| areas.iter().any(|(id, _)| *id == area))
}

/// In which area a home is. The borders aren't exact, so people have to check it where a country has several.
fn area_at(home: &Location) -> Option<&'static str> {
    let country = home.country.as_deref()?;
    let (north, east) = (home.latitude, home.longitude);
    Some(match country {
        "DK" if east < 10.95 => "DK1",
        "DK" => "DK2",
        "NO" if north >= 65. => "NO4",
        "NO" if north >= 62. => "NO3",
        "NO" if north >= 59.75 && east < 7.8 => "NO5",
        "NO" if north < 59.75 && east < 9.9 => "NO2",
        "NO" => "NO1",
        "SE" if north >= 65.2 => "SE1",
        "SE" if north >= 61. => "SE2",
        "SE" if north >= 57. => "SE3",
        "SE" => "SE4",
        "IT" if north >= 44.1 => "IT-North",
        "IT" if east < 10. && north < 41.4 => "IT-Sardinia",
        "IT" if north >= 42.8 => "IT-Centre-North",
        "IT" if north >= 41.2 && east < 15. => "IT-Centre-South",
        "IT" if north < 38.4 && east < 15.65 => "IT-Sicily",
        "IT" if north < 40.1 && east > 15.65 && east < 17.25 => "IT-Calabria",
        "IT" => "IT-South",
        _ => AREAS.iter().find(|(known, _)| *known == country)?.1.first()?.0,
    })
}

/// What homes there usually have. People still have to compare it with their bill.
pub fn usual(home: Option<&Location>) -> Vec<UsualContract> {
    let country = home.and_then(|home| home.country.as_deref()).unwrap_or_default();
    let money = MONEY.iter().find(|(known, ..)| *known == country);
    let (currency, mut tax) = money.map_or(("EUR", 20.), |(_, currency, tax)| (*currency, *tax));
    let area = home.and_then(area_at);
    // Homes in the far north pay no such tax.
    if area == Some("NO4") {
        tax = 0.;
    }
    let contract =
        |pays| Contract { currency: currency.into(), pays, markup: 0., grid: GridFee::default(), support: None };
    let mut all = Vec::new();
    if let Some(area) = area {
        let support = (country == "NO").then(|| Support { above: with_tax(0.79, tax), share: 90. });
        let about = match support {
            Some(_) => "The price changes every hour, and the state pays 90% of what is above its limit",
            None => "The price changes every hour, or every 15 minutes",
        };
        let market = Contract { support, ..contract(Pays::Market { area: area.into(), tax }) };
        all.push(UsualContract { name: "Market price".into(), about: about.into(), contract: market });
        if country == "NO" {
            let about = "The same price all year, from the state";
            let contract = contract(Pays::Fixed { price: with_tax(0.45, tax) });
            all.push(UsualContract { name: "Norgespris".into(), about: about.into(), contract });
        }
    }
    // Nobody knows where the home is, so somebody has to choose the area.
    if home.is_none() {
        let about = "The price changes every hour, or every 15 minutes";
        let market = contract(Pays::Market { area: String::new(), tax });
        all.push(UsualContract { name: "Market price".into(), about: about.into(), contract: market });
    }
    let about = "The same price all the time, or one that only depends on the time of day";
    let contract = contract(Pays::Fixed { price: 0. });
    all.push(UsualContract { name: "Fixed price".into(), about: about.into(), contract });
    all
}

/// Rounded to a hundredth of an øre, because 0.45 and a quarter of it aren't exact in a computer.
fn with_tax(price: f64, tax: f64) -> f64 {
    (price * (1. + tax / 100.) * 10_000.).round() / 10_000.
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(country: &str, latitude: f64, longitude: f64) -> Location {
        Location { address: String::new(), latitude, longitude, country: Some(country.into()) }
    }

    #[test]
    fn each_city_has_its_area() {
        for (country, latitude, longitude, area) in [
            ("NO", 59.91, 10.75, "NO1"),
            ("NO", 61.11, 10.47, "NO1"),
            ("NO", 58.15, 8.0, "NO2"),
            ("NO", 58.97, 5.73, "NO2"),
            ("NO", 63.43, 10.39, "NO3"),
            ("NO", 67.28, 14.40, "NO4"),
            ("NO", 60.39, 5.32, "NO5"),
            ("SE", 65.58, 22.15, "SE1"),
            ("SE", 62.39, 17.31, "SE2"),
            ("SE", 59.33, 18.07, "SE3"),
            ("SE", 55.60, 13.00, "SE4"),
            ("DK", 56.16, 10.20, "DK1"),
            ("DK", 55.68, 12.57, "DK2"),
            ("IT", 45.46, 9.19, "IT-North"),
            ("IT", 43.77, 11.26, "IT-Centre-North"),
            ("IT", 41.90, 12.50, "IT-Centre-South"),
            ("IT", 41.12, 16.87, "IT-South"),
            ("IT", 38.91, 16.59, "IT-Calabria"),
            ("IT", 38.12, 13.36, "IT-Sicily"),
            ("IT", 39.22, 9.12, "IT-Sardinia"),
            ("DE", 52.52, 13.40, "DE-LU"),
            ("LU", 49.61, 6.13, "DE-LU"),
        ] {
            assert_eq!(area_at(&at(country, latitude, longitude)), Some(area), "{latitude} {longitude}");
            assert!(is_known(area));
        }
        assert_eq!(area_at(&at("US", 40., -74.)), None);
    }

    #[test]
    fn the_usual_contracts_are_valid() {
        for country in MONEY.iter().map(|(country, ..)| *country) {
            for usual in usual(Some(&at(country, 60., 10.))) {
                assert_eq!(usual.contract.problem(), None, "{country} {}", usual.name);
            }
        }
        for (country, _) in AREAS {
            assert!(MONEY.iter().any(|(known, ..)| known == country), "{country}");
        }
        let names = |all: Vec<UsualContract>| all.into_iter().map(|one| one.name).collect::<Vec<_>>();
        assert_eq!(names(usual(Some(&at("NO", 60., 10.)))), ["Market price", "Norgespris", "Fixed price"]);
        assert_eq!(names(usual(Some(&at("US", 40., -74.)))), ["Fixed price"]);
        assert_eq!(names(usual(None)), ["Market price", "Fixed price"]);
        let norway = usual(Some(&at("NO", 60., 10.)));
        assert_eq!(norway[0].contract.support, Some(Support { above: 0.9875, share: 90. }));
        assert_eq!(norway[1].contract.pays, Pays::Fixed { price: 0.5625 });
        assert_eq!(usual(Some(&at("NO", 69., 19.)))[1].contract.pays, Pays::Fixed { price: 0.45 });
    }
}
