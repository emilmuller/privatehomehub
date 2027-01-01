//! What happened to a device lately, the newest last.

use std::collections::VecDeque;

use hub_protocol::house::Happened;
use jiff::SignedDuration;

/// So many are at hand. The history has all of them.
const SHOWN: usize = 50;
/// Somebody who drags a slider or turns a dial sets one thing, in many steps that follow each other so closely.
const ONE_SETTING: SignedDuration = SignedDuration::from_secs(60);

/// Adds what has just happened. A step of a setting takes the place of the step before.
pub fn add(all: &mut VecDeque<Happened>, new: Happened) {
    match all.back_mut() {
        Some(last) if goes_on(last, &new) => *last = new,
        _ => all.push_back(new),
    }
    let too_many = all.len().saturating_sub(SHOWN);
    all.drain(..too_many);
}

fn goes_on(last: &Happened, new: &Happened) -> bool {
    let said = |happened: &Happened, name| happened.value.get(name).and_then(|value| value.as_str()).map(str::to_owned);
    let set = |happened: &Happened| said(happened, "Command").as_deref().and_then(setting).map(str::to_owned);
    last.key == new.key
        && set(new).is_some_and(|new| set(last) == Some(new))
        && said(last, "Started by") == said(new, "Started by")
        && [last, new].iter().all(|happened| happened.value.get("Problem").is_none())
        && new.at.duration_since(last.at) < ONE_SETTING
}

/// What a command such as `Target 21` sets. One like `Turn on` sets nothing step by step.
fn setting(command: &str) -> Option<&str> {
    let (name, to) = command.rsplit_once(' ')?;
    (to.parse::<f64>().is_ok() || to.starts_with('#')).then_some(name)
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use serde_json::json;

    use super::*;

    fn did(second: i64, by: &str, command: &str) -> Happened {
        Happened {
            key: "1/command".into(),
            part: 1,
            group: "Control".into(),
            name: "Command".into(),
            value: json!({ "Command": command, "Started by": by }),
            at: Timestamp::from_second(second).unwrap(),
        }
    }

    #[test]
    fn the_steps_of_a_setting_are_shown_as_one() {
        let mut all = VecDeque::new();
        let steps = [
            (0, "Rose", "Turn on"),
            (1, "Rose", "Turn on"),
            (2, "Rose", "Brightness 40"),
            (3, "Rose", "Brightness 55.5"),
            (4, "Rose", "Brightness 70"),
            (5, "Bob", "Brightness 30"),
            (6, "Bob", "Color #ff7800"),
            (7, "Bob", "Color #ff8200"),
            (90, "Bob", "Color #ff0a00"),
        ];
        for (second, by, command) in steps {
            add(&mut all, did(second, by, command));
        }
        let shown: Vec<_> = all.iter().map(|happened| happened.at.as_second()).collect();
        assert_eq!(shown, [0, 1, 4, 5, 7, 90]);

        let mut failed = did(91, "Bob", "Color #ff1400");
        failed.value["Problem"] = "It doesn't answer".into();
        add(&mut all, failed);
        add(&mut all, did(92, "Bob", "Color #ff1e00"));
        assert_eq!(all.len(), 8);
    }
}
