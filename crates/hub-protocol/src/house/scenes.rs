//! Scenes that people make in the app: several devices that are set together, such as "Movie night". An automation does it.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Command, Device, DeviceKind};

/// A scene of this home with the automation that has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeScene {
    /// It makes the device that people start the scene with.
    pub automation: Uuid,
    /// Left out if its code does more than what can be set here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetScene>,
}

/// What people choose for it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetScene {
    pub name: String,
    /// Where it shows up, such as only in the living room.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<Uuid>,
    /// In the order in which they are set.
    pub devices: Vec<InScene>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InScene {
    pub device: Uuid,
    /// How the device will be, as in [`Device::in_scene`].
    pub to: Vec<Command>,
}

/// So much can be different, because a lamp with 254 steps rounds what it gets.
const ABOUT: f64 = 1.5;

impl Device {
    /// The commands that bring it back to how it is now, for a scene. None if scenes can't set it, or if nobody knows how
    /// it is. What could hurt somebody is never in there, such as opening a garage door.
    pub fn in_scene(&self) -> Option<Vec<Command>> {
        // Whoever sets a lamp doesn't set its plug as well.
        if self.part_of.is_some() || !self.reachable {
            return None;
        }
        let only = |command: &str| self.may(command).then(|| vec![Command::new(command)]);
        let state = self.state.as_deref();
        match self.kind {
            DeviceKind::Light | DeviceKind::Switch | DeviceKind::Fan => match self.is_on? {
                false => only("off"),
                true if self.kind == DeviceKind::Switch => only("on"),
                true => self.shines(),
            },
            DeviceKind::Cover => match (self.level, self.is_on?) {
                (_, false) => only("close"),
                (Some(level), true) if self.may("level") && level < 100. => Some(vec![Command::to("level", level)]),
                (_, true) => only("open"),
            },
            DeviceKind::Climate => {
                let mode = self.mode.as_deref().filter(|_| self.may("mode"));
                let target = self.target.filter(|_| self.may("target") && mode != Some("off"));
                let mode = mode.map(|mode| Command::to("mode", mode));
                let all: Vec<_> = mode.into_iter().chain(target.map(|target| Command::to("target", target))).collect();
                (!all.is_empty()).then_some(all)
            }
            DeviceKind::Lock => (state == Some("locked")).then(|| only("lock")).flatten(),
            DeviceKind::Media if self.may("on") && self.may("off") => self.shows(),
            DeviceKind::Media => {
                if state != Some("playing") {
                    return only("pause");
                }
                let volume = self.level.filter(|_| self.may("level")).map(|level| Command::to("level", level));
                Some(volume.into_iter().chain(only("play")?).collect())
            }
            DeviceKind::Vacuum => {
                if self.is_on? {
                    only("start")
                } else {
                    only("dock")
                }
            }
            DeviceKind::Setting => match (&self.mode, self.is_on) {
                (Some(mode), _) => self.may("mode").then(|| vec![Command::to("mode", mode.as_str())]),
                (None, is_on) => only(if is_on? { "on" } else { "off" }),
            },
            _ => None,
        }
    }

    /// A TV, with what is on the screen. Opening an app also turns it on.
    fn shows(&self) -> Option<Vec<Command>> {
        if !self.is_on? {
            return Some(vec![Command::new("off")]);
        }
        let app = self.details.app.as_deref().filter(|app| self.may("app") && self.details.apps.iter().any(|has| has == app));
        let source = self.mode.as_deref().filter(|_| app.is_none() && self.may("mode"));
        let first = match (app, source) {
            (Some(app), _) => Command::to("app", app),
            (None, Some(source)) => Command::to("mode", source),
            _ => Command::new("on"),
        };
        let volume = self.level.filter(|_| self.may("level")).map(|level| Command::to("level", level));
        Some([first].into_iter().chain(volume).collect())
    }

    /// A lamp or a fan that is on. The color comes first, so that a lamp doesn't flash in the one it had.
    fn shines(&self) -> Option<Vec<Command>> {
        let color = self.details.color.as_deref().filter(|_| self.may("color"));
        let warmth = self.details.warmth.filter(|_| color.is_none() && self.may("warmth"));
        let color = color.map(|color| Command::to("color", color));
        let warmth = warmth.map(|warmth| Command::to("warmth", warmth));
        let level = self.level.filter(|level| *level > 0. && self.may("level"));
        let on = match level {
            Some(level) => Command::to("level", level),
            None if self.may("on") => Command::new("on"),
            None => return None,
        };
        Some(color.into_iter().chain(warmth).chain([on]).collect())
    }

    /// Without what a person has to confirm.
    fn may(&self, command: &str) -> bool {
        self.can(command) && !self.is_careful(command)
    }

    /// Whether it is the way a scene would set it.
    pub fn is_like(&self, scene: &[Command]) -> bool {
        let Some(now) = self.in_scene() else { return false };
        scene.iter().all(|wanted| {
            // Whatever is on the screen then, a TV is on. And not every TV says which of its inputs it shows.
            let is_shown = wanted.name == "on" || (wanted.name == "mode" && self.mode.is_none());
            if self.kind == DeviceKind::Media && self.is_on == Some(true) && is_shown && self.can(&wanted.name) {
                return true;
            }
            // All the way open is also 100 %.
            let is_open = |command: &Command| command.name == "open" || command.to.as_f64().is_some_and(|to| to > 98.);
            now.iter().any(|is| match (is.to.as_f64(), wanted.to.as_f64()) {
                (Some(is_now), Some(to)) => is.name == wanted.name && (is_now - to).abs() <= near(&wanted.name),
                _ => is == wanted || (self.kind == DeviceKind::Cover && is_open(is) && is_open(wanted)),
            })
        })
    }
}

fn near(command: &str) -> f64 {
    match command {
        "target" => 0.05,
        "warmth" => 60.,
        _ => ABOUT,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn device(about: serde_json::Value) -> Device {
        let mut all = json!({
            "id": Uuid::nil(), "plugin": Uuid::nil(), "name": "It", "reachable": true,
            "changed_at": "2027-01-02T08:00:00Z",
        });
        about.as_object().unwrap().iter().for_each(|(name, value)| all[name] = value.clone());
        serde_json::from_value(all).unwrap()
    }

    #[test]
    fn a_scene_keeps_how_devices_are() {
        let of = |about| device(about).in_scene().map(|all| json!(all));
        let lamp = ["on", "off", "level", "color", "warmth"];
        let warm = json!({ "kind": "light", "is_on": true, "level": 40, "details": { "warmth": 2700 }, "can": lamp });
        assert_eq!(of(warm), Some(json!([{ "do": "warmth", "to": 2700.0 }, { "do": "level", "to": 40.0 }])));
        let off =
            json!({ "kind": "light", "is_on": false, "level": 40, "details": { "color": "#ff0000" }, "can": lamp });
        assert_eq!(of(off), Some(json!([{ "do": "off" }])));
        let blind = |level: f64| json!({ "kind": "cover", "is_on": level > 0., "level": level, "can": ["open", "close", "level"] });
        assert_eq!(of(blind(100.)), Some(json!([{ "do": "open" }])));
        assert_eq!(of(blind(30.)), Some(json!([{ "do": "level", "to": 30.0 }])));
        let pump = json!({ "kind": "climate", "target": 21, "mode": "heat", "can": ["mode", "target"] });
        assert_eq!(of(pump), Some(json!([{ "do": "mode", "to": "heat" }, { "do": "target", "to": 21.0 }])));
        let rests = json!({ "kind": "climate", "target": 21, "mode": "off", "can": ["mode", "target"] });
        assert_eq!(of(rests), Some(json!([{ "do": "mode", "to": "off" }])));
    }

    #[test]
    fn nothing_dangerous_gets_into_a_scene() {
        let door = |state: &str| {
            device(json!({ "kind": "lock", "state": state, "is_on": state != "locked",
            "can": ["lock", "unlock"], "careful": ["unlock"] }))
        };
        assert_eq!(door("locked").in_scene(), Some(vec![Command::new("lock")]));
        assert_eq!(door("unlocked").in_scene(), None);
        let gate = device(
            json!({ "kind": "cover", "what": "garage", "is_on": true, "can": ["open", "close"], "careful": ["open"] }),
        );
        assert_eq!(gate.in_scene(), None);
    }

    #[test]
    fn it_knows_whether_everything_is_as_in_the_scene() {
        let can = ["on", "off", "level"];
        let at = |level: f64| device(json!({ "kind": "light", "is_on": true, "level": level, "can": can }));
        let scene = at(40.).in_scene().unwrap();
        assert!(at(40.4).is_like(&scene) && !at(45.).is_like(&scene));
        let off = device(json!({ "kind": "light", "is_on": false, "can": can }));
        assert!(!off.is_like(&scene) && off.is_like(&[Command::new("off")]));
        let open = device(json!({ "kind": "cover", "is_on": true, "level": 99, "can": ["open", "close", "level"] }));
        assert!(open.is_like(&[Command::new("open")]));
    }

    #[test]
    fn a_scene_knows_what_a_tv_shows() {
        let tv = |more: serde_json::Value, is_on: bool| {
            let can = ["on", "off", "app", "mode", "level", "play", "pause"];
            device(json!({ "kind": "media", "is_on": is_on, "level": 12, "can": can, "details": more }))
        };
        let apps = json!({ "apps": ["Netflix", "YouTube"], "app": "Netflix" });
        let scene = tv(apps.clone(), true).in_scene().unwrap();
        assert_eq!(scene, [Command::to("app", "Netflix"), Command::to("level", 12.)]);
        let other = tv(json!({ "apps": ["Netflix", "YouTube"], "app": "YouTube" }), true);
        assert!(tv(apps.clone(), true).is_like(&scene) && !other.is_like(&scene));
        assert!(other.is_like(&[Command::new("on")]) && other.is_like(&[Command::to("mode", "HDMI")]));
        let off = tv(apps, false);
        assert!(!off.is_like(&[Command::new("on")]) && off.in_scene() == Some(vec![Command::new("off")]));
        assert_eq!(tv(json!({}), true).in_scene(), Some(vec![Command::new("on"), Command::to("level", 12.)]));
    }
}
