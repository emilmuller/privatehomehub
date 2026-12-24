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
    let mut said = match plans.as_slice() {
        [] if child.is_some() => format!("Nothing {day} is for you alone."),
        [] => format!("Nobody expects you anywhere {day}, so take it slowly."),
        [only] => format!("Most of {day} is yours. Only {only} wants you somewhere."),
        [first, last] => format!("Two things to think of {day}: {first}, and then {last}."),
        [first, .., last] => format!("It gets busy {day}. It begins with {first}, and {last} is the last thing."),
    };
    if let Some((name, plan)) = child {
        said += &format!(" Only think of {name}: {plan}.");
    }
    let weather = facts.lines().find_map(|line| line.strip_prefix("Weather: ")).unwrap_or_default();
    if weather.contains("snow") {
        said += " Dress warmly, there will be snow.";
    } else if weather.contains("rain") {
        said += " Take something against the rain.";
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
            "Two things to think of today: [Lunch with Priya](1) at 12:00, and then [Dentist with Leo](2) at 14:15. Take \
             something against the rain."
        );
        let facts =
            "Thursday, 7 January. That is today.\nTheir child Leo, without them: [1] 16:30 to 17:45: Football\n";
        assert_eq!(line(facts), "Nothing today is for you alone. Only think of Leo: [Football](1) at 16:30.");
        assert_eq!(natures("1 football with leo\n2 lunch\n3 leo's class trip"), "1 O\n2 -\n3 H\n");
    }
}
