//! Where on Earth the northern and southern lights can be seen. They follow the magnetic field and not the compass, so
//! people in Minneapolis see them more often than people in London, who live further north.

/// How far north every place lies in the magnetic field, in hundredths of a degree: a line for every 5 degrees from the
/// South Pole to the North Pole, with a number for every 10 degrees eastwards from 180° west. They were worked out with
/// AACGM-v2 for 110 km above the ground in the middle of 2026. The field moves by about a tenth of a degree each year.
static MAGNETIC: &[u8; ROWS * COLUMNS * 2] = include_bytes!("magnetic.bin");
const ROWS: usize = 37;
const COLUMNS: usize = 36;

/// Where the edge of the lights is on the side of the equator when the sun is calm, and how far it moves for each step of
/// the Kp index. After the visibility tables of NOAA.
const CALM: f64 = 66.5;
const EACH_STEP: f64 = 2.05;
/// They are 100 to 250 km high, so whoever stands this many degrees closer to the equator still sees them low in the sky.
const FROM_AFAR: f64 = 5.0;
/// How wide the ring of lights is. Inside of it, close to the magnetic pole, there are few.
const WIDE: f64 = 9.0;

/// The latitude of a place in the magnetic field of the Earth, in degrees.
pub fn magnetic_latitude(latitude: f64, longitude: f64) -> f64 {
    let (row, column) = ((latitude.clamp(-90., 90.) + 90.) / 5., (longitude + 180.).rem_euclid(360.) / 10.);
    let (top, left) = ((row as usize).min(ROWS - 2), column as usize % COLUMNS);
    let at = |row: usize, column: usize| {
        let index = (row * COLUMNS + column % COLUMNS) * 2;
        f64::from(i16::from_le_bytes([MAGNETIC[index], MAGNETIC[index + 1]])) / 100.
    };
    let (down, right) = (row - top as f64, column.fract());
    let across = |row| at(row, left) * (1. - right) + at(row, left + 1) * right;
    across(top) * (1. - down) + across(top + 1) * down
}

/// How strong the lights look from a place while the Kp index is this high, from 0 to 1, if the sky is dark and clear
/// there. Below 0.3 they are low in the sky, and only a camera sees them well.
pub fn aurora(kp: f64, latitude: f64, longitude: f64) -> f64 {
    let place = magnetic_latitude(latitude, longitude).abs();
    let edge = CALM - EACH_STEP * kp.clamp(0., 9.);
    let inside = place - edge;
    if inside < -FROM_AFAR {
        return 0.;
    }
    // Low over the horizon at first, and overhead from the edge on.
    let near = ((inside + FROM_AFAR) / (FROM_AFAR + 1.5)).clamp(0., 1.);
    let past = ((inside - WIDE) / 6.).clamp(0., 1.);
    // Even a calm sun gives the places below the ring some light.
    let lively = 0.45 + 0.55 * (kp / 6.).clamp(0., 1.);
    near.powf(1.3) * lively * (1. - 0.75 * past)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OSLO: (f64, f64) = (59.91, 10.75);
    const TROMSO: (f64, f64) = (69.65, 18.96);

    #[test]
    fn the_magnetic_field_leans() {
        for ((latitude, longitude), magnetic) in
            [(OSLO, 57.1), (TROMSO, 67.3), ((44.98, -93.27), 54.2), ((-42.88, 147.33), -53.7), ((38.72, -9.14), 30.9)]
        {
            let found = magnetic_latitude(latitude, longitude);
            assert!((found - magnetic).abs() < 0.3, "{found} is not {magnetic}");
        }
        // On both sides of the line where the days begin, it is the same.
        assert!((magnetic_latitude(60., 179.99) - magnetic_latitude(60., -179.99)).abs() < 0.1);
        assert!(magnetic_latitude(90., 0.) > 80. && magnetic_latitude(-90., 0.) < -70.);
    }

    #[test]
    fn the_lights_come_south_in_a_storm() {
        let seen = |kp, (latitude, longitude)| aurora(kp, latitude, longitude);
        assert!(seen(1., TROMSO) > 0.3, "{}", seen(1., TROMSO));
        assert_eq!(seen(1., OSLO), 0.);
        assert!(seen(4., OSLO) > 0.1 && seen(4., OSLO) < 0.6, "{}", seen(4., OSLO));
        assert!(seen(7., OSLO) > 0.8);
        assert_eq!(seen(6., (38.72, -9.14)), 0.);
        // The southern lights.
        assert!(seen(6., (-42.88, 147.33)) > 0.2);
    }
}
