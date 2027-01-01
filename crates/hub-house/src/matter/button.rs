//! What somebody does with a button, in the words that rules have for it.

use hub_matter::{Happened as Event, Value};

use super::{Values, cluster};

/// The bit of buttons that only say in the end what somebody did.
const SAYS_ALL_AT_ONCE: u32 = 5;

/// The words are the names of the events in `packages/home/src/kinds.ts`. A press counts when it begins, so that a lamp
/// doesn't wait for whether there is a second one.
pub fn press(values: &Values, event: &Event) -> &'static [&'static str] {
    const TURNED: u32 = 0;
    const BEGAN: u32 = 1;
    const HELD: u32 = 2;
    const LET_GO: u32 = 3;
    const HELD_AND_LET_GO: u32 = 4;
    const AGAIN: u32 = 5;
    const COUNTED: u32 = 6;
    if event.cluster != cluster::BUTTON {
        return &[];
    }
    let presses = event.fields.field(1).and_then(Value::as_int);
    let is_at_once = values.can(event.endpoint, cluster::BUTTON, SAYS_ALL_AT_ONCE);
    match (event.event, presses) {
        (TURNED | BEGAN, _) => &["pressed"],
        (HELD, _) => &["heldDown"],
        (LET_GO | HELD_AND_LET_GO, _) => &["released"],
        (AGAIN, Some(2)) => &["pressedTwice"],
        (COUNTED, Some(1)) if is_at_once => &["pressed"],
        (COUNTED, Some(2)) if is_at_once => &["pressed", "pressed", "pressedTwice"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use hub_matter::{Clock, Priority};

    use super::*;
    use crate::matter::FEATURES;

    fn said(features: u64, events: &[(u32, u64)]) -> Vec<&'static str> {
        let values = Values::of(&[(1, cluster::BUTTON, FEATURES, Value::Uint(features))]);
        let event = |(number, (event, count)): (usize, &(u32, u64))| Event {
            endpoint: 1,
            cluster: cluster::BUTTON,
            event: *event,
            number: number as u64,
            priority: Priority::Info,
            at: Clock::SinceStart(0),
            fields: Value::Struct(vec![(0, Value::Uint(1)), (1, Value::Uint(*count))]),
        };
        events.iter().enumerate().map(event).flat_map(|event| press(&values, &event)).copied().collect()
    }

    #[test]
    fn a_press_counts_at_once_with_every_kind_of_button() {
        assert_eq!(said(0b10, &[(1, 0)]), ["pressed"]);
        assert_eq!(said(0b110, &[(1, 0), (3, 0)]), ["pressed", "released"]);
        let twice = [(1, 0), (3, 0), (1, 0), (5, 2), (3, 0), (6, 2)];
        assert_eq!(said(0b10110, &twice), ["pressed", "released", "pressed", "pressedTwice", "released"]);
        assert_eq!(said(0b11110, &[(1, 0), (2, 0), (4, 0)]), ["pressed", "heldDown", "released"]);
        assert_eq!(said(0b110_0010, &[(6, 2)]), ["pressed", "pressed", "pressedTwice"]);
        assert_eq!(said(1, &[(0, 0)]), ["pressed"]);
    }
}
