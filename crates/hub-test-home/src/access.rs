//! What the pretended AI does so that the right people see something: it asks when it cannot tell, and has a second look at
//! what somebody shares.

use serde_json::json;

use crate::pretend_ai::Say;

/// Saves the personal number of Emma for whoever they choose. `last` is what the hub answered to the last step.
pub fn personal_number(turn: usize, last: &str) -> Say {
    let calls = match turn {
        0 => vec![(
            "ask_who_sees",
            json!({
                "question": "Who can see Emma's personal number?",
                "why": "You keep Leo's for the two of you, and Emma may want to look up her own.",
                "best": "Parents",
                "others": ["home", "private"],
            }),
        )],
        1 => {
            let audience = match () {
                () if last.contains("Parents") => "Parents",
                () if last.to_lowercase().contains("everyone") => "home",
                () => "private",
            };
            let field = json!({
                "about": "Emma", "field": "Personal number for school", "value": "090112 00000", "visible_to": audience,
            });
            vec![("save_field", field)]
        }
        _ => return Say { text: "Done. It's on Emma's page.", ..Say::default() },
    };
    Say { calls, ..Say::default() }
}

/// Whether something fits those whom somebody is about to show it to.
pub fn second_look(shared: &str) -> Say {
    let text = match shared.contains("at the store") {
        true => "slip a\nThis sounds like it's for the people you live with, and other homes would see it too.",
        false => "fits",
    };
    Say { text, ..Say::default() }
}
