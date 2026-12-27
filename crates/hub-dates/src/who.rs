//! Reads who does a task, as in `Clean the bathroom, me and Alice take turns` or `Emma has to empty the dishwasher`.

use std::ops::Range;

use regex::{Regex, RegexBuilder};

/// Somebody who can be meant.
#[derive(Debug, Clone, Copy)]
pub struct Doer<'a> {
    pub name: &'a str,
    /// Whoever writes it, and says `me`.
    pub is_me: bool,
}

/// What a text says about who does it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// Their places among those who were given, in the order in which they are named.
    pub who: Vec<usize>,
    /// Whether they take turns or do it together, if it says so.
    pub in_turn: Option<bool>,
    /// It is something they have to do, and not only for them or with them, such as `Emma: football on Friday`.
    pub is_duty: bool,
    /// The text without that.
    pub rest: String,
}

/// Finds who does it. Nothing if it does not say so: `Buy a present for Emma` is not for Emma to do.
pub fn read_who(text: &str, people: &[Doer]) -> Option<Said> {
    let list = Names::of(people)?;
    let one = &list.pattern;
    let several = format!(r"{one}(?:\s*(?:,|&|\+|\band\b|\bog\b)\s*(?:{one}))*");
    let turns = r"(?:take|takes|taking) (?:it in )?turns?|alternat(?:e|es|ing)|in turns?|by turns|every other time|bytter på(?: det)?|tar det på omgang|på omgang|annenhver gang|annakvar gong";
    let between = r"(?:alternating|alternate|taking turns|take turns|in turn|bytte på|bytter på|på omgang)";
    let has_to =
        r"has to|have to|needs to|need to|must|should|shall|is to|are to|gotta|(?:has|have) got to|skal|må|bør|får";
    let patterns = [
        // Whether they take turns, whether it is their duty, what stands before the names, and what stands after them.
        (
            Some(true),
            true,
            format!(
                r"[\s,;.–-]*(?P<who>{several}) (?:will |can |should |skal |kan |vil )?(?:{turns})\b(?: (?:to|at|with|å|med)\b)?"
            ),
        ),
        (Some(true), true, format!(r"[\s,;.–-]*\b{between} (?P<how>between|among|with|mellom|med) (?P<who>{several})")),
        (
            Some(false),
            false,
            format!(r"[\s,;.–-]*(?P<who>{several}) (?:do it |does it |gjør det )?(?:together|sammen)\b"),
        ),
        (None, true, format!(r"[\s,;.–-]*\b(?:assigned? to|tildelt?(?: til)?) (?P<who>{several})")),
        (None, true, format!(r"^\s*(?P<who>{several}) (?:{has_to})\b")),
        (None, false, format!(r"^\s*(?P<who>{several})\s*:")),
        (None, false, format!(r"(?:^|\s)@(?P<who>{one})")),
    ];
    patterns.into_iter().find_map(|(in_turn, is_duty, pattern)| {
        let found = regex(&pattern)?.captures(text)?;
        let names = found.name("who")?.as_str();
        let mut who = list.find(names);
        // Whoever takes turns with somebody is one of them.
        let me = people.iter().position(|person| person.is_me);
        if matches!(found.name("how").map(|how| how.as_str().to_lowercase()).as_deref(), Some("with" | "med"))
            && let Some(me) = me.filter(|me| !who.contains(me))
        {
            who.insert(0, me);
        }
        let rest = without(text, found.get(0)?.range());
        // Of `Leo should be picked up`, he does nothing.
        let is_done_to = ["be ", "bli "].iter().any(|word| rest.to_lowercase().starts_with(word));
        let is_enough = !who.is_empty() && !rest.is_empty() && !is_done_to && (in_turn.is_none() || who.len() > 1);
        is_enough.then_some(Said { who, in_turn, is_duty, rest })
    })
}

fn regex(pattern: &str) -> Option<Regex> {
    RegexBuilder::new(pattern).case_insensitive(true).build().ok()
}

/// What is left begins like a sentence.
fn without(text: &str, gone: Range<usize>) -> String {
    let (before, after) = (text[..gone.start].trim(), text[gone.end..].trim_start_matches([' ', ',', ';', ':', '.']));
    let rest = [before, after.trim_end()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    let mut letters = rest.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

pub(crate) struct Names {
    /// Any one of them.
    pattern: String,
    /// What each is called, the longest first.
    known: Vec<(String, usize)>,
}

impl Names {
    pub(crate) fn of(people: &[Doer]) -> Option<Self> {
        let first = |person: &Doer| person.name.split_whitespace().next().unwrap_or_default().to_lowercase();
        let mut known = Vec::new();
        for (at, person) in people.iter().enumerate() {
            known.push((person.name.to_lowercase(), at));
            // A first name that two of them have means neither.
            if people.iter().filter(|other| first(other) == first(person)).count() == 1 {
                known.push((first(person), at));
            }
            if person.is_me {
                known.extend(["me", "myself", "i", "jeg", "meg", "eg"].map(|word| (word.to_owned(), at)));
            }
        }
        known.retain(|(name, _)| !name.trim().is_empty());
        known.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        known.dedup();
        let all: Vec<_> = known.iter().map(|(name, _)| regex::escape(name)).collect();
        (!all.is_empty()).then(|| Self { pattern: format!(r"\b(?:{})\b", all.join("|")), known })
    }

    /// Those with whom a text begins, such as `Emma and Leo`, and what comes after them.
    pub(crate) fn leading(&self, text: &str) -> Option<(Vec<usize>, String)> {
        let one = &self.pattern;
        let several = regex(&format!(r"^{one}(?:\s*(?:,|&|\+|\band\b|\bog\b)\s*(?:{one}))*"))?.find(text)?;
        let rest = text[several.end()..].trim_start();
        (!rest.is_empty()).then(|| (self.find(several.as_str()), rest.to_owned()))
    }

    fn find(&self, names: &str) -> Vec<usize> {
        let mut who = Vec::new();
        for found in regex(&self.pattern).iter().flat_map(|pattern| pattern.find_iter(names)) {
            let name = found.as_str().to_lowercase();
            let at = self.known.iter().find(|(known, _)| *known == name).map(|(_, at)| *at);
            who.extend(at.filter(|at| !who.contains(at)));
        }
        who
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: [Doer; 3] = [
        Doer { name: "Bob Berg", is_me: true },
        Doer { name: "Alice Berg", is_me: false },
        Doer { name: "Emma Berg", is_me: false },
    ];

    #[test]
    fn a_sentence_says_who_does_it() {
        for (text, rest, who, in_turn) in [
            (
                "Clean the bathroom every Sunday, me and Alice take turns",
                "Clean the bathroom every Sunday",
                &[0, 1][..],
                Some(true),
            ),
            (
                "Alice and I take turns to clean the bathroom every Sunday",
                "Clean the bathroom every Sunday",
                &[1, 0],
                Some(true),
            ),
            (
                "Take out the bins every Monday, alternating between Emma, Alice and me",
                "Take out the bins every Monday",
                &[2, 1, 0],
                Some(true),
            ),
            ("Cook on Fridays, taking turns with Alice", "Cook on Fridays", &[0, 1], Some(true)),
            ("Vaske badet hver søndag, jeg og Alice bytter på", "Vaske badet hver søndag", &[0, 1], Some(true)),
            (
                "Clear out the attic on Saturday, me and Emma together",
                "Clear out the attic on Saturday",
                &[0, 2],
                Some(false),
            ),
            ("Emma has to empty the dishwasher today", "Empty the dishwasher today", &[2], None),
            ("Emma må tømme oppvaskmaskinen i dag", "Tømme oppvaskmaskinen i dag", &[2], None),
            ("I have to call the dentist tomorrow", "Call the dentist tomorrow", &[0], None),
            ("Alice: water the plants", "Water the plants", &[1], None),
            ("Water the plants @Alice every Monday", "Water the plants every Monday", &[1], None),
            ("Pay the bill, assigned to Alice Berg", "Pay the bill", &[1], None),
        ] {
            let is_duty = !(in_turn == Some(false) || text.contains([':', '@']));
            let expected = Said { who: who.to_vec(), in_turn, is_duty, rest: rest.into() };
            assert_eq!(read_who(text, &FAMILY), Some(expected), "{text}");
        }
    }

    #[test]
    fn a_name_alone_is_part_of_the_task() {
        for text in [
            "Buy a present for Emma",
            "Call Alice",
            "Pick up Emma and Alice at 3",
            "Emma should be picked up at 3",
            "Emma has to",
            "Iron the shirts",
            "Me time",
            "",
        ] {
            assert_eq!(read_who(text, &FAMILY), None, "{text}");
        }
        assert_eq!(read_who("Alice has to call", &[]), None);
        let two = [Doer { name: "Emma Berg", is_me: false }, Doer { name: "Emma Holm", is_me: false }];
        assert_eq!(read_who("Emma has to call", &two), None, "nobody knows which one");
        assert_eq!(read_who("Emma Holm has to call", &two).map(|said| said.who), Some(vec![1]));
    }
}
