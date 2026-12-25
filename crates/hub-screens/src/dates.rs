//! When something is due that repeats, for programs. They repeat like events, so nobody has to work out a calendar in
//! JavaScript or in SQL.

use hub_protocol::calendar::TaskRepeat;
use jiff::civil::Date;
use serde::Deserialize;
use serde_json::json;

/// More days than these are too many to show.
const MOST: usize = 1000;

#[derive(Deserialize)]
struct Ask {
    repeat: TaskRepeat,
    /// The day that the repeats are counted from.
    first: Date,
    zone: String,
    #[serde(flatten)]
    what: What,
}

#[derive(Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
enum What {
    /// The next day after one, or the first one of all.
    Next {
        after: Option<Date>,
    },
    /// All from one day to another, both included.
    Days {
        from: Date,
        to: Date,
    },
    Text,
}

/// Answers with JSON, or with words for whoever wrote the program.
pub fn answer(input: &str) -> Result<String, String> {
    let Ask { repeat, first, zone, what } =
        serde_json::from_str(input).map_err(|error| format!("this repeat is not valid: {error}"))?;
    let zone = hub_dates::time_zone(&zone).map_err(|error| error.to_string())?;
    let answer = match what {
        What::Next { after: None } => hub_dates::first_due(&repeat, first, &zone).map(|day| json!(day)),
        What::Next { after: Some(after) } => hub_dates::next_due(&repeat, first, after, &zone).map(|day| json!(day)),
        What::Days { from, to } => hub_dates::days_due(&repeat.repeat, first, from, to, &zone).map(|mut days| {
            days.truncate(MOST);
            json!(days)
        }),
        What::Text => Ok(json!(hub_dates::describe_task(&repeat, first))),
    };
    answer.map(|answer| answer.to_string()).map_err(|error| error.to_string())
}
