//! How strongly an air conditioner blows and where to. Each brand has its own words for that, and people see the same
//! pictures for all of them.

use hub_protocol::house::{Device, DeviceKind};

use super::plain;

/// What can be picked, by its place among the modes of the device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Steps {
    /// From quiet to strong, from straight ahead to down, or from left to right.
    pub steps: Vec<usize>,
    /// What is none of them, such as `auto` and `swing`.
    pub others: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Air {
    /// How strong it is.
    Speed,
    /// Seen from the side.
    UpDown,
    /// Seen from above.
    Sides,
}

const SPEEDS: [&[&str]; 7] = [
    &["quiet", "silent", "sleep", "lowest", "min", "minimum", "breeze"],
    &["low"],
    &["low_medium", "medium_low", "mid_low", "low_mid"],
    &["medium", "mid", "middle", "normal"],
    &["medium_high", "high_medium", "mid_high", "high_mid"],
    &["high"],
    &["highest", "max", "maximum", "turbo", "powerful", "strong", "boost"],
];
const UP_DOWN: [&[&str]; 5] = [
    &["top", "highest", "up", "uppermost"],
    &["upper", "middle_top", "upper_middle", "upmid", "up_mid", "up_middle"],
    &["middle", "center", "centre", "mid"],
    &["lower", "middle_bottom", "lower_middle", "downmid", "down_mid", "down_middle"],
    &["bottom", "lowest", "down", "lowermost"],
];
const SIDES: [&[&str]; 5] = [
    &["left", "leftmost"],
    &["left_center", "left_centre", "left_middle", "left_mid", "midleft", "mid_left", "middle_left", "center_left"],
    &["center", "centre", "middle", "mid"],
    &[
        "right_center",
        "right_centre",
        "right_middle",
        "right_mid",
        "midright",
        "mid_right",
        "middle_right",
        "center_right",
    ],
    &["right", "rightmost"],
];
/// More of them than this are too small to hit.
const MOST: usize = 10;

impl Air {
    /// What a setting is about. The fan of an air conditioner is one as well.
    pub fn of(device: &Device) -> Option<Self> {
        match device.what.as_deref() {
            Some("fan_speed") => Some(Self::Speed),
            Some("vertical_airflow") => Some(Self::UpDown),
            Some("horizontal_airflow") => Some(Self::Sides),
            _ => (device.kind == DeviceKind::Fan).then_some(Self::Speed),
        }
    }

    /// The modes of the device in their order. None if there is a word among them that says nothing about where it belongs, or
    /// if there is nothing to choose from.
    pub fn steps(self, device: &Device) -> Option<Steps> {
        let modes = &device.details.modes;
        let known: &[&[&str]] = match self {
            Self::Speed => &SPEEDS,
            Self::UpDown => &UP_DOWN,
            Self::Sides => &SIDES,
        };
        let rank = |mode: &str| {
            let mode = mode.trim().trim_end_matches('%').to_lowercase().replace([' ', '-'], "_");
            let named = || known.iter().position(|words| words.contains(&&*mode));
            mode.parse::<usize>().ok().or_else(named)
        };
        let ranks: Vec<Option<usize>> = modes.iter().map(|mode| rank(mode)).collect();
        let mut steps: Vec<(usize, usize)> =
            ranks.iter().enumerate().filter_map(|(index, rank)| Some(((*rank)?, index))).collect();
        steps.sort_unstable();
        let is_clear = steps.windows(2).all(|pair| pair[0].0 != pair[1].0);
        let others: Vec<usize> = (0..modes.len()).filter(|index| ranks[*index].is_none()).collect();
        // Something between “low” and “high” that nobody knows would be at the wrong place.
        let is_other = |index: &usize| {
            let mode = modes[*index].to_lowercase();
            self != Self::Speed || ["auto", "automatic"].contains(&&*mode)
        };
        ((2..=MOST).contains(&steps.len()) && is_clear && others.iter().all(is_other))
            .then(|| Steps { steps: steps.into_iter().map(|(_, index)| index).collect(), others })
    }
}

/// How it is now, such as `3 of 5`, `Auto` or `Left center`.
pub fn step_now(device: &Device, steps: &Steps) -> String {
    let Some(mode) = &device.mode else { return String::new() };
    let now = device.details.modes.iter().position(|known| known == mode);
    let place = now.and_then(|now| steps.steps.iter().position(|step| *step == now));
    match place {
        Some(place) if mode.parse::<f64>().is_ok() => format!("{} of {}", place + 1, steps.steps.len()),
        _ => plain(mode),
    }
}

/// The icon of a mode of heating and cooling. None for one that only its maker knows.
pub fn mode_icon(mode: &str) -> Option<&'static str> {
    Some(match mode.to_lowercase().as_str() {
        "heat" => "sun",
        "cool" => "snow",
        "dry" => "water",
        "fan_only" | "fan" => "fan",
        "auto" | "heat_cool" => "refresh",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{super::tests::device, *};

    fn of(what: &str, modes: &[&str], mode: &str) -> Device {
        device(json!({ "kind": "setting", "what": what, "mode": mode, "details": { "modes": modes } }))
    }

    fn told(device: &Device) -> Option<(Vec<&str>, Vec<&str>, String)> {
        let steps = Air::of(device)?.steps(device)?;
        let named = |some: &[usize]| some.iter().map(|index| &*device.details.modes[*index]).collect();
        Some((named(&steps.steps), named(&steps.others), step_now(device, &steps)))
    }

    #[test]
    fn steps_are_in_order_for_every_brand() {
        let numbers = of("fan_speed", &["auto", "1", "2", "3"], "2");
        assert_eq!(told(&numbers), Some((vec!["1", "2", "3"], vec!["auto"], "2 of 3".into())));
        let words = of("fan_speed", &["Auto", "High", "Low", "Medium", "Quiet"], "Auto");
        assert_eq!(told(&words), Some((vec!["Quiet", "Low", "Medium", "High"], vec!["Auto"], "Auto".into())));
        let sides = of("horizontal_airflow", &["auto", "right", "left", "left_center", "wide", "swing"], "left_center");
        let expected = (vec!["left", "left_center", "right"], vec!["auto", "wide", "swing"], "Left center".into());
        assert_eq!(told(&sides), Some(expected));
    }

    #[test]
    fn what_nobody_can_put_in_order_stays_a_list() {
        assert_eq!(told(&of("fan_speed", &["auto", "low", "jet", "high"], "jet")), None);
        assert_eq!(told(&of("vertical_airflow", &["on", "off"], "on")), None);
        assert_eq!(told(&of("beep", &["1", "2"], "1")), None);
    }
}
