//! Where the sun stands over other places than the earth.

use hub_earth::Spot;
use jiff::Timestamp;

/// Days since noon on the first of January 2000.
fn days(moment: Timestamp) -> f64 {
    moment.as_millisecond() as f64 / 86_400_000. - 10_957.5
}

fn east(longitude: f64) -> f64 {
    (longitude + 180.).rem_euclid(360.) - 180.
}

/// Where on the moon the sun stands overhead, to within a degree or two. At full moon that is the middle of what the earth
/// sees.
pub fn sun_over_moon(moment: Timestamp) -> Spot {
    let centuries = days(moment) / 36_525.;
    let elongation = 297.850 + 445_267.1115 * centuries;
    let [d, sun, moon] = [elongation, 357.529 + 35_999.0503 * centuries, 134.963 + 477_198.8676 * centuries]
        .map(|degrees| degrees.to_radians());
    // The largest three of many reasons why the moon is early or late.
    let phase = elongation + 6.289 * moon.sin() + 1.274 * (2. * d - moon).sin() + 0.658 * (2. * d).sin() - 2.10 * sun.sin();
    Spot { latitude: 0., longitude: east(180. - phase) }
}

/// The same for Mars (Allison and McEwen 2000, as NASA's Mars24 does it).
pub fn sun_over_mars(moment: Timestamp) -> Spot {
    let days = days(moment);
    let anomaly = (19.3870 + 0.524_020_75 * days).to_radians();
    let ahead = 10.691 * anomaly.sin()
        + 0.623 * (2. * anomaly).sin()
        + 0.050 * (3. * anomaly).sin()
        + 0.005 * (4. * anomaly).sin();
    let season = (270.3863 + 0.524_038_40 * days + ahead).to_radians();
    let clock = 2.861 * (2. * season).sin() - 0.071 * (4. * season).sin() - ahead;
    // Hours at the meridian of Airy, for a day that is a little longer than ours.
    let hours = 24. * (((days - 4.5) / 1.027_491_251_7 + 44_796.0 - 0.000_962_6).rem_euclid(1.));
    Spot { latitude: (0.42565 * season.sin()).asin().to_degrees(), longitude: east(-(hours * 15. + clock + 180.)) }
}

/// How far north the sun stands over Saturn. That changes in years, and the hour there says nobody anything.
pub fn sun_over_saturn(moment: Timestamp) -> f64 {
    // The sun crossed the rings in May 2025, on its way south.
    let years = (days(moment) - 9_257.) / 365.25;
    -(26.73_f64.to_radians().sin() * (years / 29.457 * std::f64::consts::TAU).sin()).asin().to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_is_where_it_belongs() {
        // Full moon on 24 December 2026 at 01:28 UTC, new moon on 9 December at 00:52.
        let full = sun_over_moon("2026-12-24T01:28:00Z".parse().unwrap()).longitude;
        assert!(full.abs() < 2., "{full}");
        let new = sun_over_moon("2026-12-09T00:52:00Z".parse().unwrap()).longitude;
        assert!(new.abs() > 178., "{new}");
        // The example of Mars24: 6 January 2000, 00:00 UTC, with the season 277.19 and 174.72 degrees west.
        let mars = sun_over_mars("2000-01-06T00:00:00Z".parse().unwrap());
        assert!((mars.longitude + 174.72).abs() < 0.5, "{mars:?}");
        assert!((mars.latitude + 24.98).abs() < 0.2, "{mars:?}");
        // South of the rings since 2025, and furthest seven years later.
        assert!((-10. ..-7.).contains(&sun_over_saturn("2026-12-24T00:00:00Z".parse().unwrap())));
    }
}
