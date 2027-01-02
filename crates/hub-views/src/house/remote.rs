//! The remote control of a TV, for every app that draws one.

use hub_protocol::house::{Command, Device, HOLD, PRESS};

/// What happens while somebody holds a button down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// It's pressed again and again, as when the volume goes up.
    Repeats,
    /// It means something else, such as a menu instead of the thing itself.
    MeansMore,
    Nothing,
}

/// A button as people see it. The TV says by its name whether it has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteButton {
    pub name: &'static str,
    pub label: &'static str,
    /// None for one with its label on it, such as a digit.
    pub icon: Option<&'static str>,
    pub held: Held,
    /// The key that does the same on a computer, as people call it.
    pub key: Option<&'static str>,
}

const fn button(
    name: &'static str,
    label: &'static str,
    icon: Option<&'static str>,
    held: Held,
    key: Option<&'static str>,
) -> RemoteButton {
    RemoteButton { name, label, icon, held, key }
}

pub const REMOTE: [RemoteButton; 37] = [
    button("up", "Up", Some("chevron-up"), Held::Repeats, Some("↑")),
    button("down", "Down", Some("chevron-down"), Held::Repeats, Some("↓")),
    button("left", "Left", Some("chevron-left"), Held::Repeats, Some("←")),
    button("right", "Right", Some("chevron-right"), Held::Repeats, Some("→")),
    button("ok", "OK", None, Held::MeansMore, Some("Enter")),
    button("back", "Back", Some("back"), Held::MeansMore, Some("Backspace")),
    button("home", "Home", Some("home"), Held::MeansMore, Some("Home")),
    button("exit", "Exit", Some("close"), Held::Nothing, None),
    button("settings", "Settings", Some("settings"), Held::MeansMore, None),
    button("info", "Info", Some("info"), Held::Nothing, Some("I")),
    button("guide", "TV guide", Some("calendar"), Held::Nothing, Some("G")),
    button("source", "Source", Some("sign-in"), Held::Nothing, None),
    button("volume_up", "Volume up", Some("add"), Held::Repeats, Some("+")),
    button("volume_down", "Volume down", Some("minus"), Held::Repeats, Some("−")),
    button("mute", "Mute", Some("mute"), Held::Nothing, Some("M")),
    button("channel_up", "Channel up", Some("chevron-up"), Held::Repeats, Some("Page Up")),
    button("channel_down", "Channel down", Some("chevron-down"), Held::Repeats, Some("Page Down")),
    button("channels", "Channel list", Some("list"), Held::Nothing, None),
    button("1", "1", None, Held::Nothing, None),
    button("2", "2", None, Held::Nothing, None),
    button("3", "3", None, Held::Nothing, None),
    button("4", "4", None, Held::Nothing, None),
    button("5", "5", None, Held::Nothing, None),
    button("6", "6", None, Held::Nothing, None),
    button("7", "7", None, Held::Nothing, None),
    button("8", "8", None, Held::Nothing, None),
    button("9", "9", None, Held::Nothing, None),
    button("0", "0", None, Held::Nothing, None),
    button("red", "Red", None, Held::Nothing, None),
    button("green", "Green", None, Held::Nothing, None),
    button("yellow", "Yellow", None, Held::Nothing, None),
    button("blue", "Blue", None, Held::Nothing, None),
    button("play", "Play", Some("play"), Held::Nothing, Some("Space")),
    button("pause", "Pause", Some("pause"), Held::Nothing, None),
    button("stop", "Stop", Some("stop"), Held::Nothing, None),
    button("rewind", "Rewind", Some("rewind"), Held::Repeats, None),
    button("forward", "Fast forward", Some("fast-forward"), Held::Repeats, None),
];

impl RemoteButton {
    /// None for one that this app doesn't know, or that the device doesn't have.
    pub fn of(device: &Device, name: &str) -> Option<Self> {
        let has = device.details.buttons.iter().any(|one| one == name);
        REMOTE.into_iter().find(|button| button.name == name).filter(|_| has)
    }

    pub fn press(&self) -> Command {
        Command::to(PRESS, self.name)
    }

    /// For somebody who holds it down.
    pub fn hold(&self) -> Command {
        Command::to(HOLD, self.name)
    }

    /// What it is called, with the key that does the same.
    pub fn with_key(&self) -> String {
        self.key.map_or_else(|| self.label.to_owned(), |key| format!("{} ({key})", self.label))
    }
}

/// Whether it can be used with a remote control right now.
pub fn has_remote(device: &Device) -> bool {
    device.reachable && device.can(PRESS) && !device.details.needs_permission && !device.details.buttons.is_empty()
}

/// The button that a key on the keyboard stands for. `has_text` is what it types, if it types something.
pub fn by_key(key: &str, has_text: Option<&str>) -> Option<&'static str> {
    let of_key = match key.to_lowercase().as_str() {
        "up" => "up",
        "down" => "down",
        "left" => "left",
        "right" => "right",
        "enter" => "ok",
        "backspace" => "back",
        "home" => "home",
        "pageup" => "channel_up",
        "pagedown" => "channel_down",
        "space" => "play",
        _ => "",
    };
    if let Some(button) = REMOTE.iter().find(|button| button.name == of_key) {
        return Some(button.name);
    }
    Some(match has_text.unwrap_or(key).to_lowercase().as_str() {
        "+" | "=" => "volume_up",
        "-" => "volume_down",
        "m" => "mute",
        "i" => "info",
        "g" => "guide",
        digit if digit.len() == 1 => return REMOTE.iter().map(|button| button.name).find(|name| *name == digit),
        _ => return None,
    })
}

/// Which button of the ring somebody touches, `x` and `y` away from its middle. `inner` and `outer` say how large the
/// button in the middle and the whole ring are, from the middle to the edge.
pub fn on_ring(x: f32, y: f32, inner: f32, outer: f32) -> Option<&'static str> {
    let away = x.hypot(y);
    Some(match () {
        () if away > outer => return None,
        () if away <= inner => "ok",
        () if x.abs() > y.abs() => if x > 0. { "right" } else { "left" },
        () => if y > 0. { "down" } else { "up" },
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{super::tests::device, *};

    #[test]
    fn the_ring_has_four_sides_and_a_middle() {
        let at = |x, y| on_ring(x, y, 40., 100.);
        assert_eq!([at(0., -70.), at(0., 70.), at(-70., 10.), at(70., -10.)], ["up", "down", "left", "right"].map(Some));
        assert_eq!((at(10., 20.), at(80., 80.)), (Some("ok"), None));
    }

    #[test]
    fn a_keyboard_is_a_remote_control_too() {
        assert_eq!(by_key("up", None), Some("up"));
        assert_eq!(by_key("enter", Some("\n")), Some("ok"));
        assert_eq!(by_key("backspace", None), Some("back"));
        assert_eq!(by_key("=", Some("+")), Some("volume_up"));
        assert_eq!((by_key("7", Some("7")), by_key("m", Some("m"))), (Some("7"), Some("mute")));
        assert_eq!((by_key("x", Some("x")), by_key("tab", None), by_key("f1", None)), (None, None, None));
        // Every key that a button names does it.
        for button in REMOTE {
            let Some(key) = button.key else { continue };
            let (key, text) = match key {
                "↑" => ("up", None),
                "↓" => ("down", None),
                "←" => ("left", None),
                "→" => ("right", None),
                "Page Up" => ("pageup", None),
                "Page Down" => ("pagedown", None),
                "−" => ("-", Some("-")),
                key if key.len() == 1 => (key, Some(key)),
                key => (key, None),
            };
            assert_eq!(by_key(key, text), Some(button.name));
        }
    }

    #[test]
    fn only_what_the_tv_has_is_there() {
        let tv = device(json!({ "kind": "media", "can": ["press"], "details": { "buttons": ["up", "jump"] } }));
        assert!(RemoteButton::of(&tv, "up").is_some() && RemoteButton::of(&tv, "down").is_none());
        assert!(RemoteButton::of(&tv, "jump").is_none());
        assert!(has_remote(&tv));
        assert_eq!(RemoteButton::of(&tv, "up").unwrap().with_key(), "Up (↑)");
    }
}
