//! Keys as browsers know them.

use serde_json::{Value, json};

use crate::view::Press;

/// Keys that are held down while another one is pressed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    pub alt: bool,
    pub control: bool,
    pub command: bool,
    pub shift: bool,
}

impl Held {
    fn bits(self) -> u8 {
        u8::from(self.alt) | u8::from(self.control) << 1 | u8::from(self.command) << 2 | u8::from(self.shift) << 3
    }
}

/// What browsers call a key that the app calls `name`, such as `ArrowLeft` for `left`, and what it writes. `text` is what
/// the system says that it writes, where it says something.
pub fn in_browsers<'a>(name: &'a str, text: Option<&'a str>) -> (&'a str, Option<&'a str>) {
    match name {
        "enter" => ("Enter", Some("\r")),
        "space" => (" ", Some(" ")),
        "tab" => ("Tab", None),
        "escape" => ("Escape", None),
        "backspace" => ("Backspace", None),
        "delete" => ("Delete", None),
        "left" => ("ArrowLeft", None),
        "right" => ("ArrowRight", None),
        "up" => ("ArrowUp", None),
        "down" => ("ArrowDown", None),
        "home" => ("Home", None),
        "end" => ("End", None),
        "pageup" => ("PageUp", None),
        "pagedown" => ("PageDown", None),
        name => (text.unwrap_or(name), text),
    }
}

/// The keys that have a name, with the number that older programs know them by.
const NAMED: [(&str, u32); 18] = [
    ("Enter", 13),
    ("Escape", 27),
    ("Tab", 9),
    ("Backspace", 8),
    ("Delete", 46),
    ("ArrowLeft", 37),
    ("ArrowUp", 38),
    ("ArrowRight", 39),
    ("ArrowDown", 40),
    ("PageUp", 33),
    ("PageDown", 34),
    ("Home", 36),
    ("End", 35),
    ("Space", 32),
    ("Shift", 16),
    ("Control", 17),
    ("Alt", 18),
    ("Meta", 91),
];

/// A key as a page hears it.
#[derive(Debug, PartialEq, Eq)]
pub struct Key {
    key: String,
    /// What it writes, if it writes something.
    text: Option<String>,
    held: Held,
}

impl Key {
    /// `key` is what browsers call it, such as `Enter` or `a`.
    pub fn new(key: &str, text: Option<&str>, held: Held) -> Self {
        Self { key: key.into(), text: text.map(Into::into), held }
    }

    /// Reads `Enter`, `a`, `7`, `Space` and `Control+Shift+z`.
    pub fn read(name: &str) -> Option<Self> {
        let mut held = Held::default();
        let (before, key) = match name.rsplit_once('+') {
            Some((before, key)) if !before.is_empty() && !key.is_empty() => (before, key),
            _ => ("", name),
        };
        for modifier in before.split('+').filter(|modifier| !modifier.is_empty()) {
            match modifier.trim().to_ascii_lowercase().as_str() {
                "control" | "ctrl" => held.control = true,
                "shift" => held.shift = true,
                "alt" | "option" => held.alt = true,
                "meta" | "command" | "cmd" => held.command = true,
                _ => return None,
            }
        }
        let writes = !held.control && !held.alt && !held.command;
        let key = if key == " " { key } else { key.trim() };
        let mut letters = key.chars();
        if let (Some(letter), None) = (letters.next(), letters.next()) {
            held.shift |= letter.is_uppercase();
            return Some(Self::new(key, Some(key).filter(|_| writes), held));
        }
        let known = NAMED.iter().map(|(known, _)| *known).find(|known| {
            known.eq_ignore_ascii_case(key)
                || known.strip_prefix("Arrow").is_some_and(|way| way.eq_ignore_ascii_case(key))
        });
        Some(match known? {
            "Enter" => Self::new("Enter", Some("\r").filter(|_| writes), held),
            "Space" => Self::new(" ", Some(" ").filter(|_| writes), held),
            known => Self::new(known, None, held),
        })
    }

    /// What `Input.dispatchKeyEvent` wants to know.
    pub fn event(&self, press: Press) -> Value {
        let text = self.text.as_ref().filter(|_| press == Press::Down);
        let kind = match (press, text) {
            (Press::Up, _) => "keyUp",
            (Press::Down, Some(_)) => "keyDown",
            (Press::Down, None) => "rawKeyDown",
        };
        let (code, number) = self.place();
        let mut event = json!({
            "type": kind, "key": self.key, "code": code, "windowsVirtualKeyCode": number, "modifiers": self.held.bits(),
        });
        if let Some(text) = text {
            event["text"] = text.as_str().into();
        }
        event
    }

    /// Where it is on the keyboard, which programs such as games want to know.
    fn place(&self) -> (String, u32) {
        let name = if self.key == " " { "Space" } else { &self.key };
        if let Some((_, number)) = NAMED.iter().find(|(known, _)| *known == name) {
            // There are two of these.
            let side = if matches!(name, "Shift" | "Control" | "Alt" | "Meta") { "Left" } else { "" };
            return (format!("{name}{side}"), *number);
        }
        let mut letters = self.key.chars();
        match (letters.next(), letters.next()) {
            (Some(letter), None) if letter.is_ascii_alphabetic() => {
                let letter = letter.to_ascii_uppercase();
                (format!("Key{letter}"), letter.into())
            }
            (Some(digit), None) if digit.is_ascii_digit() => (format!("Digit{digit}"), digit.into()),
            _ => (String::new(), 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_as_people_write_them() {
        let key = |name: &str| Key::read(name).map(|key| key.event(Press::Down));
        let digit = key("7").unwrap();
        assert_eq!((&digit["text"], &digit["code"]), (&json!("7"), &json!("Digit7")));
        assert_eq!((&key("A").unwrap()["modifiers"], &key("+").unwrap()["text"]), (&json!(8), &json!("+")));
        assert_eq!(key("up"), key("ArrowUp"));
        assert_eq!((&key("Space").unwrap()["key"], &key("Space").unwrap()["code"]), (&json!(" "), &json!("Space")));
        let undo = key("Ctrl+Shift+z").unwrap();
        assert_eq!((&undo["modifiers"], &undo["text"], &undo["code"]), (&json!(10), &Value::Null, &json!("KeyZ")));
        assert!(key("Banana").is_none() && key("Hyper+a").is_none() && key("").is_none());
    }
}
