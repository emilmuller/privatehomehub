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
            // The place is what the last step needs, and this is the only way to take it there.
            let sql =
                format!("select id, '{audience}' as place from people join entities using (id) where name = 'Emma'");
            vec![("query", json!({ "database": "home", "sql": sql }))]
        }
        2 => {
            let words = || last.split(|c: char| !c.is_ascii_alphanumeric() && c != '-');
            let id = words().find(|word| word.len() == 36);
            let place = words().find(|word| ["Parents", "home", "private"].contains(word));
            let input = json!({
                "audience": place, "about": id, "category": "Documents",
                "name": "Personal number for school", "value": "090112 00000",
            });
            vec![(
                "use_people",
                json!({ "what": "Saving Emma's personal number", "action": "facts.add", "input": input }),
            )]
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
