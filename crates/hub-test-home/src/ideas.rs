//! What the pretended AI notices by itself: something for the winter break first, then something that turns out to be
//! settled, then nothing more.

use serde_json::json;

use crate::pretend_ai::Say;

const BOOTS: &str = "The family leaves for the mountains in a few weeks, and the ski boots of Emma and Leo are from last \
    winter. Find out whether they still fit, and when there is time to try them on.";
const PLUMBER: &str =
    "The plumber was there on Thursday, and there is no bill yet. Find out whether one has come by mail.";

/// What there is to look into, from everything that is new and coming up.
pub fn noticed(facts: &str) -> Say {
    let text = match () {
        () if !facts.contains("ski boots") => BOOTS,
        () if !facts.contains("plumber was there") => PLUMBER,
        () => "nothing",
    };
    Say { text, ..Say::default() }
}

/// Looks into it: what the AI was told to look into, and how often it was asked since.
pub fn look_into(task: &str, turn: usize) -> Say {
    let is_about_boots = task.contains("ski boots");
    match turn {
        0 => {
            let words = if is_about_boots { "%mountains%" } else { "%plumber%" };
            let sql =
                format!("select name, starts, ends from events join entities using (id) where name ilike '{words}'");
            Say {
                thinking: "First I check that it is true, and that nobody has taken care of it.",
                calls: vec![("query", json!({ "database": "home", "sql": sql }))],
                ..Say::default()
            }
        }
        1 if is_about_boots => Say {
            calls: vec![(
                "suggest",
                json!({
                    "title": "Try on the ski boots this Sunday?",
                    "text": "You leave for the mountains in four weeks. Emma and Leo have grown since last winter, and \
                             changing boots takes the shop about a week. Everybody is at home on Sunday from 10 to 11.",
                    "button": "Put it into the calendar"
                }),
            )],
            ..Say::default()
        },
        _ => Say { text: "The bill came by mail on Friday and is paid, so there is nothing to do.", ..Say::default() },
    }
}

/// They pressed the button.
pub fn wanted(turn: usize) -> Say {
    let add = "with sunday as (select date_trunc('week', now()::timestamp) + interval '6 days' as day),
        thing as (insert into entities (kind, name) values ('event', 'Try on the ski boots') returning id)
        insert into events (id, calendar_id, starts, ends, notes)
        select thing.id, (select c.id from calendars c join entities e using (id) where e.name = 'Family' limit 1),
            day + interval '10 hours', day + interval '11 hours', 'Emma and Leo, before the winter break'
        from thing, sunday";
    match turn {
        0 => Say {
            calls: vec![(
                "change_data",
                json!({ "database": "home", "summary": "Put the ski boots into the calendar", "statements": [add] }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "It's in the family's calendar: **Sunday from 10 to 11**. If something is too small, I'll look up \
                   which shop has the right size.",
            ..Say::default()
        },
    }
}
