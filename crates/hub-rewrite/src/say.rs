//! Says what an automation does, for people who never look at its code.

use crate::{
    home::{Home, Thing},
    plan::{Plan, WhileMoving},
    steps::{Act, Condition, Event, Rule, Step, Target},
    time::Time,
};

pub fn say(plan: &Plan, home: &Home) -> String {
    let speaker = Speaker { home, plan };
    match plan {
        Plan::WhileMoving(moving) => speaker.while_moving(moving),
        Plan::Each(rules, _) => rules.iter().map(|rule| speaker.rule(rule)).collect::<Vec<_>>().join(" "),
    }
}

struct Speaker<'a> {
    home: &'a Home,
    plan: &'a Plan,
}

impl Speaker<'_> {
    /// Which of several equal parts it is matters only if they don't all do the same.
    fn button(&self, button: &Thing) -> String {
        let Plan::Each(rules, _) = self.plan else { return thing(button) };
        let is_any = |rule: &Rule| {
            self.home
                .alike(button)
                .all(|other| rule.when.iter().any(|event| matches!(event, Event::Pressed(of) if of == other)))
        };
        if rules.iter().any(is_any) { quoted(&button.device) } else { thing(button) }
    }

    fn while_moving(&self, moving: &WhileMoving) -> String {
        let WhileMoving { sensor, target, acts, after, only } = moving;
        let acts: Vec<String> = acts.iter().map(|one| act(*one, target)).collect();
        let only = match only {
            Condition::Known(_) => String::new(),
            only => format!("If {}: ", condition(only, true)),
        };
        let (acts, sensor) = (joined(&acts, "and"), thing(sensor));
        let off = match after.is_none() {
            true => "when it notices no more motion".into(),
            false => format!("after {} without motion", after.in_words()),
        };
        sentence(&format!("{only}{acts} when {sensor} notices motion, and off {off}"))
    }

    fn rule(&self, rule: &Rule) -> String {
        let mut events: Vec<String> = Vec::new();
        for event in &rule.when {
            let event = self.event(event);
            if !events.contains(&event) {
                events.push(event);
            }
        }
        let when = joined(&events, "or");
        let when =
            if rule.when.iter().all(|event| matches!(event, Event::At { .. })) { when } else { format!("when {when}") };
        match &rule.steps[..] {
            [Step::If(only, then, other)] if other.is_empty() => {
                sentence(&format!("{} {when}, if {}", steps(then), condition(only, true)))
            }
            // Otherwise it would sound as if only the last of them happens then.
            all if all.iter().any(|step| !matches!(step, Step::Do(..))) => sentence(&format!("{when}: {}", steps(all))),
            all => sentence(&format!("{} {when}", steps(all))),
        }
    }

    fn event(&self, event: &Event) -> String {
        match event {
            Event::Pressed(button) => format!("someone presses {}", self.button(button)),
            Event::PressedTwice(button) => format!("someone presses {} twice", thing(button)),
            Event::HeldDown(button) => format!("someone holds {} down", thing(button)),
            Event::Becomes { of, state, is, after } => becomes(of, state, *is, *after),
            Event::At { time, on } => match on.is_empty() {
                true => format!("at {time}"),
                false => format!("at {time} on {}", joined(&days(on), "and")),
            },
            Event::SunRises => "the sun rises".into(),
            Event::SunSets => "the sun sets".into(),
        }
    }
}

fn becomes(of: &Thing, state: &str, is: bool, after: Time) -> String {
    let of = thing(of);
    if !after.is_none() {
        let time = after.in_words();
        return match (state, is) {
            ("hasMotion", true) => format!("{of} has noticed motion for {time}"),
            ("hasMotion", false) => format!("{of} hasn't noticed motion for {time}"),
            _ => format!("{of} has been {} for {time}", side(state, is)),
        };
    }
    match (state, is) {
        ("hasMotion", true) => format!("{of} notices motion"),
        ("hasMotion", false) => format!("{of} notices no more motion"),
        ("hasSmoke", true) => format!("{of} notices smoke"),
        ("isOn", _) => format!("{of} turns {}", side(state, is)),
        ("isOpen", true) => format!("{of} opens"),
        ("isOpen", false) => format!("{of} closes"),
        _ => format!("{of} is {}", side(state, is)),
    }
}

fn side(state: &str, is: bool) -> &'static str {
    match (state, is) {
        ("isOn", true) => "on",
        ("isOn", false) => "off",
        ("isOpen", true) => "open",
        ("isOpen", false) => "closed",
        ("isLocked", true) => "locked",
        ("isLocked", false) => "unlocked",
        ("isWet" | "isRaining", true) => "wet",
        ("isWet" | "isRaining", false) => "dry",
        (_, true) => "active",
        (_, false) => "quiet",
    }
}

fn steps(all: &[Step]) -> String {
    let mut text = String::new();
    let count = all.len();
    for (index, step) in all.iter().enumerate() {
        text += match index {
            0 => "",
            _ if matches!(all[index - 1], Step::Wait(_) | Step::Until { .. }) => ", then ",
            _ if index + 1 == count => " and ",
            _ => ", ",
        };
        text += &match step {
            Step::Unclear(_) => String::new(),
            Step::Do(what, target) => act(*what, target),
            Step::Wait(time) => format!("waits {}", time.in_words()),
            Step::Until { of, state, is, after } => format!("waits until {}", becomes(of, state, *is, *after)),
            Step::If(only, then, other) => {
                let only = format!("{} if {}", steps(then), condition(only, true));
                if other.is_empty() { only } else { format!("{only}, otherwise {}", steps(other)) }
            }
        };
    }
    text
}

fn act(act: Act, target: &Target) -> String {
    let of = match &target.things[..] {
        [one] => thing(one),
        _ => quoted(&target.called),
    };
    match act {
        Act::TurnOn => format!("turns on {of}"),
        Act::TurnOff => format!("turns off {of}"),
        Act::Toggle => format!("turns {of} on or off"),
        Act::Dim(level) => format!("turns on {of} at {level}%"),
        Act::Whiten(white) => format!("sets {of} to {white} K"),
        Act::Open => format!("opens {of}"),
        Act::Close => format!("closes {of}"),
        Act::Stop => format!("stops {of}"),
        Act::Move(to) => format!("moves {of} to {to}%"),
        Act::Lock => format!("locks {of}"),
    }
}

fn condition(only: &Condition, is: bool) -> String {
    let all =
        |all: &[Condition], word: &str| joined(&all.iter().map(|one| condition(one, is)).collect::<Vec<_>>(), word);
    let its = if is { "it's" } else { "it isn't" };
    match only {
        Condition::Known(always) => if *always == is { "it can" } else { "it can't" }.into(),
        // Not (this and that) is not this or not that.
        Condition::All(both) => all(both, if is { "and" } else { "or" }),
        Condition::Any(one) => all(one, if is { "or" } else { "and" }),
        Condition::Not(one) => condition(one, !is),
        Condition::Is { of, state, is: wanted } => {
            let (of, is) = (thing(of), *wanted == is);
            match *state {
                "hasMotion" if is => format!("{of} notices motion"),
                "hasMotion" => format!("{of} notices no motion"),
                state => format!("{of} is {}", side(state, is)),
            }
        }
        Condition::Between(from, to) => format!("{its} between {from} and {to}"),
        Condition::SunIsUp(up) => format!("the sun is {}", if *up == is { "up" } else { "down" }),
        Condition::On(on) => match &on[..] {
            ["Saturday", "Sunday"] => format!("{its} the weekend"),
            ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"] => format!("{its} a weekday"),
            on => format!("{its} {}", joined(&on.iter().map(|day| (*day).to_owned()).collect::<Vec<_>>(), "or")),
        },
    }
}

fn days(on: &[&str]) -> Vec<String> {
    match on {
        ["Saturday", "Sunday"] => vec!["weekends".into()],
        ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"] => vec!["weekdays".into()],
        on => on.iter().map(|day| format!("{day}s")).collect(),
    }
}

fn thing(thing: &Thing) -> String {
    match &thing.part {
        Some(part) => format!("{part} of {}", quoted(&thing.device)),
        None => quoted(&thing.device),
    }
}

fn quoted(name: &str) -> String {
    format!("“{name}”")
}

fn joined(all: &[String], word: &str) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} {word} {last}", most.join(", ")),
    }
}

fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    let first = letters.next().map(char::to_uppercase).into_iter().flatten();
    format!("{}{}.", first.collect::<String>(), letters.as_str())
}
