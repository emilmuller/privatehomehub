//! What there is at home, as code sees it: the module `devices`, which the smart home writes for the check of the types.

use std::collections::BTreeMap;

/// A device, or one of several equal parts of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    /// How code gets at it, such as `powerStrip.plug1`.
    pub path: String,
    /// What people call the device.
    pub device: String,
    /// Which part it is, in words.
    pub part: Option<String>,
    kinds: Vec<String>,
}

impl Thing {
    pub fn is(&self, kind: &str) -> bool {
        self.kinds.iter().any(|own| own == kind || parents(own).contains(&kind))
    }

    /// The name that code imports.
    pub fn root(&self) -> &str {
        self.path.split('.').next().unwrap_or_default()
    }

    /// What is either so or not so about something that Home Assistant has in this domain.
    pub fn yes_or_no(&self, domain: &str) -> Option<&'static str> {
        let all: &[(&str, &str)] = match domain {
            "light" | "switch" | "fan" => &[("Switch", "isOn")],
            "binary_sensor" => &[
                ("MotionSensor", "hasMotion"),
                ("ContactSensor", "isOpen"),
                ("WaterSensor", "isWet"),
                ("SmokeAlarm", "hasSmoke"),
                ("RainSensor", "isRaining"),
            ],
            "motion" | "occupancy" => &[("MotionSensor", "hasMotion")],
            "door" | "window" | "opening" => &[("ContactSensor", "isOpen")],
            "cover" => &[("Cover", "isOpen")],
            "lock" => &[("Lock", "isLocked")],
            _ => &[],
        };
        let mut found = all.iter().filter(|(kind, _)| self.is(kind)).map(|(_, state)| *state);
        // If it measures two of them, nobody knows which one was meant.
        found.next().filter(|_| found.next().is_none())
    }
}

/// See `kinds.ts` in `packages/home`.
fn parents(kind: &str) -> &'static [&'static str] {
    match kind {
        "WhiteLight" | "ColorLight" => &["DimmableLight", "Light", "Switch"],
        "DimmableLight" => &["Light", "Switch"],
        "Light" | "Plug" | "Heater" | "Fan" => &["Switch"],
        "AdjustableBlind" => &["Blind", "Cover"],
        "Television" => &["Speaker", "MediaPlayer"],
        "Speaker" => &["MediaPlayer"],
        "Blind" | "Gate" => &["Cover"],
        _ => &[],
    }
}

#[derive(Debug, Default)]
pub struct Home(BTreeMap<String, Thing>);

impl Home {
    /// Reads what `describeDevices` in `packages/home` has written.
    pub fn read(types: &str) -> Self {
        let mut all = BTreeMap::new();
        let mut called = "";
        for line in types.lines() {
            if let Some(name) = line.strip_prefix("/** ").and_then(|line| line.strip_suffix(" */")) {
                called = name;
            }
            let Some((name, kinds)) = line.strip_prefix("export declare const ").and_then(|line| line.split_once(": "))
            else {
                continue;
            };
            let (own, parts) =
                kinds.trim_end_matches(';').split_once(" & { ").unwrap_or((kinds.trim_end_matches(';'), ""));
            let split = |kinds: &str| kinds.split(" & ").map(str::to_owned).collect();
            let thing = |path: String, part, kinds: &str| {
                (path.clone(), Thing { path, device: called.to_owned(), part, kinds: split(kinds) })
            };
            all.extend([thing(name.into(), None, own)]);
            for (part, kinds) in parts
                .trim_end_matches(" }")
                .split("; ")
                .filter_map(|part| part.strip_prefix("readonly ")?.split_once(": "))
            {
                all.extend([thing(format!("{name}.{part}"), Some(in_words(part)), kinds)]);
            }
        }
        Self(all)
    }

    pub fn thing(&self, path: &str) -> Option<&Thing> {
        self.0.get(path)
    }

    /// The parts of the same device that are like this one, with itself.
    pub fn alike<'a>(&'a self, thing: &'a Thing) -> impl Iterator<Item = &'a Thing> {
        self.0.values().filter(move |other| other.root() == thing.root() && other.kinds == thing.kinds)
    }
}

/// `colorLight2` is “color light 2”.
fn in_words(part: &str) -> String {
    let mut words = String::new();
    for letter in part.chars() {
        let begins = letter.is_ascii_digit() && !words.ends_with(|last: char| last.is_ascii_digit());
        if letter.is_uppercase() || begins {
            words.push(' ');
        }
        words.extend(letter.to_lowercase());
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_and_their_parts_are_known_from_the_types() {
        let types = "import type { Button, Device } from \"home\";\n\n/** Hall remote */\nexport declare const hallRemote: \
                     BatteryPowered & { readonly button1: Button; readonly button2: Button };\n/** Sofa lamp */\nexport declare \
                     const sofaLamp: ColorLight & PowerMeter;\n";
        let home = Home::read(types);
        let second = home.thing("hallRemote.button2").unwrap();
        assert_eq!(
            (&*second.device, second.part.as_deref(), second.root()),
            ("Hall remote", Some("button 2"), "hallRemote")
        );
        assert!(second.is("Button") && home.alike(second).count() == 2);
        let lamp = home.thing("sofaLamp").unwrap();
        assert!(lamp.is("Light") && lamp.is("PowerMeter") && !lamp.is("WhiteLight"));
        assert_eq!((lamp.yes_or_no("light"), lamp.yes_or_no("binary_sensor")), (Some("isOn"), None));
    }
}
