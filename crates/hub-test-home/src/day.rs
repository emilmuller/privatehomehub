//! What the pretend AI says about a day.

/// Words in a plan, and the letters that the hub wants for it.
const NATURES: &[(&str, &str)] = &[
    ("football", "O"),
    ("skating", "O"),
    ("zoo", "O"),
    ("run", "O"),
    ("plumber", "VH"),
    ("boiler", "VH"),
    ("mountains", "OA"),
    ("lisbon", "A"),
    ("holiday", "A"),
    ("cabin", "A"),
    ("sleepover", "A"),
    ("ill", "I"),
    ("class trip", "H"),
    ("movie night", "H"),
    ("pizza night", "H"),
];

/// One line of letters for each numbered line.
pub fn natures(question: &str) -> String {
    let line = |line: &str| {
        let (number, plan) = line.split_once(' ')?;
        let is_it = |word: &str| plan.split(|letter: char| !letter.is_alphabetic()).any(|other| other == word);
        let known = NATURES.iter().find(|(words, _)| is_it(words) || (words.contains(' ') && plan.contains(words)));
        number.parse::<usize>().ok().map(|number| format!("{number} {}\n", known.map_or("-", |(_, letters)| letters)))
    };
    question.lines().filter_map(line).collect()
}

/// One or two sentences about the facts of a day, a little nicer than what the hub says without an AI.
pub fn line(facts: &str) -> String {
    let day = if facts.lines().next().is_some_and(|line| line.contains("tomorrow")) { "tomorrow" } else { "today" };
    // Such as `[2] 14:15 to 15:00: Dentist with Leo, at the clinic`.
    let plan = |line: &str| {
        let (number, rest) = line.strip_prefix('[')?.split_once("] ")?;
        let (when, title) = rest.split_once(": ")?;
        let (from, _) = when.split_once(" to ")?;
        let title = title.split(", at ").next()?.trim_end_matches(", on now");
        Some(format!("[{title}]({number}) at {from}"))
    };
    let plans: Vec<String> = facts.lines().filter_map(plan).collect();
    // Such as `Their child Leo, without them: [3] 16:30 to 17:45: Football with Leo`.
    let child = facts.lines().find_map(|line| {
        let (name, rest) = line.strip_prefix("Their child ")?.split_once(", without them: ")?;
        Some((name, plan(rest)?))
    });
    let others = child.is_some() || facts.contains("Others at home have events");
    let mut said = match plans.as_slice() {
        [] if others => format!("Nothing planned for you {day}."),
        [] => format!("Nothing planned {day}."),
        [only] if others => format!("{only} is your only event {day}."),
        [only] => format!("{only} is the only event {day}."),
        [first, last] => format!("{first} {day}, then {last}."),
        [first, .., last] => format!("{first} is the first event {day}, and {last} is the last."),
    };
    if let Some((name, plan)) = child {
        // Many plans already say whose they are.
        said += &match plan.to_lowercase().contains(&name.to_lowercase()) {
            true => format!(" {}.", plan.replacen(") at ", ") is at ", 1)),
            false => format!(" {name} has {plan}."),
        };
    }
    let weather = facts.lines().find_map(|line| line.strip_prefix("Weather: ")).unwrap_or_default();
    if weather.contains("snow") {
        said += " Snow is forecast, so dress warmly.";
    } else if weather.contains("rain") {
        said += " Rain is forecast, so bring an umbrella.";
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_only_what_is_in_the_facts() {
        let facts = "Wednesday, 6 January. That is today.\n[1] 12:00 to 13:00: Lunch with Priya\n[2] 14:15 to 15:00: Dentist \
                     with Leo, at Main Street, on now\nWeather: light rain, 2 to 4 degrees\n";
        assert_eq!(
            line(facts),
            "[Lunch with Priya](1) at 12:00 today, then [Dentist with Leo](2) at 14:15. Rain is forecast, so bring an \
             umbrella."
        );
        let facts =
            "Thursday, 7 January. That is today.\nTheir child Leo, without them: [1] 16:30 to 17:45: Football\n";
        assert_eq!(line(facts), "Nothing planned for you today. Leo has [Football](1) at 16:30.");
        let facts =
            "Thursday, 7 January. That is today.\nTheir child Leo, without them: [1] 17:00 to 18:00: Judo with Leo\n";
        assert_eq!(line(facts), "Nothing planned for you today. [Judo with Leo](1) is at 17:00.");
        let facts = "Thursday, 7 January. That is today.\n[1] 13:00 to 14:00: Lunch\nTheir child Leo, without them: [2] \
                     16:30 to 17:45: Football\n";
        assert_eq!(line(facts), "[Lunch](1) at 13:00 is your only event today. Leo has [Football](2) at 16:30.");
        assert_eq!(natures("1 football with leo\n2 lunch\n3 leo's class trip"), "1 O\n2 -\n3 H\n");
    }
}
