//! Adding a device: which code somebody has, how far it is, and what helps when it takes long.

use hub_protocol::house::{Adding, Room, Stage};
use uuid::Uuid;

/// One thing after the other that has to happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddStep {
    pub words: &'static str,
    pub state: StepState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Done,
    Now,
    Next,
}

/// What the smart home does to add it, and how far it is.
pub fn add_steps(stage: Stage) -> [AddStep; 5] {
    let steps = [
        (Stage::Looks, "Find the device"),
        (Stage::Greets, "Check the setup code"),
        (Stage::Joins, "Exchange encryption keys"),
        (Stage::Connects, "Connect it to the network"),
        (Stage::Appears, "Read what it can do"),
    ];
    steps.map(|(step, words)| {
        let state = match step.cmp(&stage) {
            std::cmp::Ordering::Less => StepState::Done,
            std::cmp::Ordering::Equal => StepState::Now,
            std::cmp::Ordering::Greater => StepState::Next,
        };
        AddStep { words, state }
    })
}

/// What the new device is called until somebody gives it a name, such as `IKEA of Sweden TRADFRI bulb`.
pub fn new_device(adding: &Adding) -> String {
    let words = [&adding.maker, &adding.name].into_iter().flatten().map(|words| words.trim());
    let words: Vec<&str> = words.filter(|words| !words.is_empty()).collect();
    if words.is_empty() { "New device".into() } else { words.join(" ") }
}

/// What the app says once a device is there, as a title and a line below it.
pub fn added(adding: &Adding) -> (&'static str, String) {
    let name = new_device(adding);
    if adding.was_here {
        let words =
            format!("{name}. Your home already knew it, so its name, room, history and automations are still there");
        return ("Device added again", words);
    }
    ("Device added", name)
}

/// What a camera has read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeKind {
    Matter,
    /// Many devices have two of them next to each other.
    HomeKit,
    Other,
}

pub fn kind_of_code(code: &str) -> CodeKind {
    let begins = |with: &str| code.trim_start().get(..with.len()).is_some_and(|start| start.eq_ignore_ascii_case(with));
    match () {
        () if begins("MT:") => CodeKind::Matter,
        () if begins("X-HM:") => CodeKind::HomeKit,
        () => CodeKind::Other,
    }
}

/// The digits of a setup code in groups, as they are printed on devices.
pub fn grouped(digits: &str) -> String {
    let only: String = digits.chars().filter(char::is_ascii_digit).collect();
    match only.len() {
        11 => format!("{}-{}-{}", &only[..4], &only[4..7], &only[7..]),
        21 => format!(
            "{}-{}-{}-{}-{}-{}",
            &only[..4],
            &only[4..7],
            &only[7..11],
            &only[11..14],
            &only[14..17],
            &only[17..]
        ),
        _ => digits.to_owned(),
    }
}

/// Who made something and what it's called there, without the maker twice: `Samsung QE65Q77AATXXC`.
pub fn maker_and_model(maker: &str, model: &str) -> String {
    match (maker.trim(), model.trim()) {
        (maker, model) if model.to_lowercase().starts_with(&maker.to_lowercase()) => model.to_owned(),
        (maker, "") => maker.to_owned(),
        (maker, model) => format!("{maker} {model}"),
    }
}

/// The room that a new device's name speaks of: "Living room TV" stands in the living room, and "Kitchen table lamp"
/// at the kitchen table if that is a room too.
pub fn room_in_name(name: &str, rooms: &[Room]) -> Option<Uuid> {
    let words = |text: &str| -> Vec<String> {
        text.split(|sign: char| !sign.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let name = words(name);
    let (_, room) = rooms
        .iter()
        .map(|room| (words(&room.name), room.id))
        .filter(|(room, _)| !room.is_empty() && name.windows(room.len()).any(|part| part == room))
        .max_by_key(|(room, _)| room.len())?;
    Some(room)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_the_room() {
        let rooms = ["Living room", "Kitchen", "Kitchen table", "Stue", "!"].map(|name| Room {
            id: Uuid::new_v4(),
            name: name.into(),
            floor: None,
        });
        let room = |name: &str| {
            let id = room_in_name(name, &rooms)?;
            rooms.iter().find(|room| room.id == id).map(|room| room.name.as_str())
        };
        assert_eq!(room("living-room TV"), Some("Living room"));
        assert_eq!(room("Kitchen table lamp"), Some("Kitchen table"));
        assert_eq!(room("Stue"), Some("Stue"));
        assert_eq!(room("Stuen"), None);
        assert_eq!(room(""), None);
    }

    #[test]
    fn one_step_after_the_other() {
        let states = |stage| add_steps(stage).map(|step| step.state);
        use StepState::{Done, Next, Now};
        assert_eq!(states(Stage::Looks), [Now, Next, Next, Next, Next]);
        assert_eq!(states(Stage::Connects), [Done, Done, Done, Now, Next]);
        assert_eq!(states(Stage::Added), [Done; 5]);
    }

    #[test]
    fn tells_codes_apart() {
        assert_eq!(kind_of_code("MT:Y.K9042C00KA0648G00"), CodeKind::Matter);
        assert_eq!(kind_of_code("X-HM://0023ISYWYQT7B"), CodeKind::HomeKit);
        assert_eq!(kind_of_code("https://example.com"), CodeKind::Other);
        assert_eq!(kind_of_code("Mü"), CodeKind::Other);
        assert_eq!(grouped("34970112332"), "3497-011-2332");
        assert_eq!(grouped("3497-0112332"), "3497-011-2332");
    }

    #[test]
    fn a_new_device_has_a_name() {
        let of = |maker: &str, name: &str| {
            new_device(&Adding { maker: Some(maker.into()), name: Some(name.into()), ..Adding::default() })
        };
        assert_eq!(of("IKEA of Sweden", "TRADFRI bulb"), "IKEA of Sweden TRADFRI bulb");
        assert_eq!(of("", " "), "New device");
        let back = Adding { name: Some("Blind".into()), was_here: true, ..Adding::default() };
        assert_eq!(added(&back).0, "Device added again");
        assert!(added(&back).1.starts_with("Blind. Your home already knew it"));
    }
}
