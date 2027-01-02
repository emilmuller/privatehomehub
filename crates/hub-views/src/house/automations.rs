//! What the house does by itself, in words: what a rule is doing, and why.

use hub_protocol::house::{
    Automation, AutomationState, ByHand, Command, FailedTest, Reason, RuleDid, RuleKind, RuleNow,
};
use hub_words::{Region, capital};
use jiff::Timestamp;
use serde_json::Value;

use super::{exactly, plain};

/// How one is, next to its name.
pub fn state_of(automation: &Automation) -> &'static str {
    match automation.state {
        AutomationState::On => "On",
        AutomationState::Off => "Off",
        AutomationState::Broken => "Not working",
        AutomationState::Unknown => "Unknown",
    }
}

/// What went wrong in a test, such as `Failed at 21:05, in line 12`. The assistant reads the rest.
pub fn failed(problem: &FailedTest) -> String {
    let at = if problem.clock.is_empty() { String::new() } else { format!(" at {}", problem.clock) };
    let line = problem.line.map(|line| format!(", in line {line}")).unwrap_or_default();
    format!("Failed{at}{line}: {}", problem.words)
}

/// A name in code as people would write it, such as “Is night” for `isNight`.
fn spaced(name: &str) -> String {
    if name.contains(' ') {
        return capital(name);
    }
    let mut text = String::new();
    for letter in name.chars() {
        if letter.is_uppercase() && text.chars().last().is_some_and(|last| !last.is_uppercase()) {
            text.push(' ');
            text.extend(letter.to_lowercase());
        } else {
            text.push(if letter == '_' { ' ' } else { letter });
        }
    }
    capital(&text)
}

/// The states that people have words of their own for, when they are true and when they aren't.
const EITHER: &[(&str, &str, &str)] = &[
    ("isOn", "On", "Off"),
    ("isOpen", "Open", "Closed"),
    ("isLocked", "Locked", "Unlocked"),
    ("hasMotion", "Motion", "No motion"),
    ("isReachable", "Online", "Offline"),
    ("isHeating", "Heating", "Not heating"),
    ("isCooling", "Cooling", "Not cooling"),
    ("isRunning", "Running", "Not running"),
    ("isPlaying", "Playing", "Not playing"),
    ("isWet", "Wet", "Dry"),
    ("hasSmoke", "Smoke", "No smoke"),
    ("isRaining", "Raining", "Not raining"),
];

/// A state of a device that says enough by itself, because its unit does.
const CLEAR: &[&str] = &["temperature", "humidity", "power", "illuminance", "level", "position", "value"];

/// What a rule looks at or sets, such as “Hall lamp”, and how that is, such as “On”.
pub fn reason(reason: &Reason, region: &Region) -> (String, String) {
    let state = reason.state.as_deref().unwrap_or_default();
    let says = match (&reason.value, EITHER.iter().find(|(name, ..)| *name == state)) {
        _ if reason.is_event => String::new(),
        (Value::Bool(is_so), Some((_, yes, no))) => (if *is_so { yes } else { no }).to_string(),
        (Value::String(word), _) => plain(word),
        (value, _) => exactly(value, reason.unit.as_deref(), region),
    };
    let known = EITHER.iter().any(|(name, ..)| *name == state) || CLEAR.contains(&state) || state.is_empty();
    let what = match (&reason.device_name, &reason.label) {
        (Some(device), _) if known => device.clone(),
        (Some(device), _) => format!("{device}, {}", spaced(state).to_lowercase()),
        (None, Some(label)) => spaced(label),
        (None, None) => "A value".into(),
    };
    (what, says)
}

/// What a rule is called: the name that it has, or what it is about.
pub fn rule(rule: &RuleNow, region: &Region) -> String {
    if let Some(label) = &rule.label {
        return spaced(label);
    }
    if let Some(keeps) = &rule.keeps {
        return self::reason(keeps, region).0;
    }
    let mut names: Vec<String> = Vec::new();
    for reason in rule.because.iter().flat_map(named) {
        let (name, _) = self::reason(reason, region);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    match (&names[..], rule.line) {
        // A time or a press of a button says it all.
        ([_, ..], _) if rule.because.iter().all(|reason| reason.is_event) => names.join(" or "),
        ([_, ..], _) => format!("When something changes: {}", names.join(", ")),
        ([], Some(line)) => format!("Rule in line {line}"),
        ([], None) => "Rule".into(),
    }
}

/// The reasons with a name. A calculation without one is only a step on the way to what it depends on.
pub fn named(reason: &Reason) -> Vec<&Reason> {
    let is_named = reason.device_name.is_some() || reason.label.is_some();
    if is_named || reason.because.is_empty() { vec![reason] } else { reason.because.iter().flat_map(named).collect() }
}

/// What it wants or does right now, in a few words.
pub fn doing(rule: &RuleNow, region: &Region) -> String {
    match (&rule.keeps, rule.kind, rule.is_running) {
        (Some(keeps), ..) if keeps.value.is_null() => "Leaves it as it is".into(),
        (Some(keeps), ..) => reason(keeps, region).1,
        (None, _, true) => "Running".into(),
        (None, RuleKind::Once, false) => "Waiting, runs once".into(),
        (None, _, false) => "Waiting".into(),
    }
}

/// Why it has no effect, if another automation decides.
pub fn decided_by(rule: &RuleNow) -> Option<String> {
    Some(match rule.decided_by.as_deref()? {
        "" => "No effect now: an automation that you can't see has priority".into(),
        name => format!("No effect now: “{name}” has priority"),
    })
}

/// When it runs the next time, if that is only a matter of time.
pub fn next_run(rule: &RuleNow) -> Option<Timestamp> {
    rule.because.iter().filter(|reason| reason.is_event).filter_map(|reason| reason.changes_at).min()
}

/// What a rule will want next, and when, such as `Next change: Today at 22:00, Off`.
pub fn next_change(rule: &RuleNow, region: &Region, when: impl Fn(Timestamp) -> String) -> Option<String> {
    let keeps = rule.keeps.as_ref()?;
    let Some(next) = &rule.next else {
        return keeps.changes_at.map(|at| format!("Next change: {}", when(at)));
    };
    let then = Reason { value: next.value.clone(), unit: next.unit.clone(), because: Vec::new(), ..keeps.clone() };
    let becomes = if next.value.is_null() { "Leaves it as it is".into() } else { reason(&then, region).1 };
    Some(format!("Next change: {}, {becomes}", when(next.at)))
}

/// What a command takes, such as `40%`.
fn amount(Command { name, to }: &Command, region: &Region) -> String {
    match (to, &**name) {
        (Value::String(to), _) => plain(to),
        (to, "level") => exactly(to, Some("%"), region),
        (to, "target") => exactly(to, Some("°"), region),
        (to, _) => exactly(to, None, region),
    }
}

/// That a device isn't as its automation wants, and until when. The name is that of the other automation that has done this,
/// if it was one and this person may know it.
pub fn by_hand(by_hand: &ByHand, name: Option<&str>, until: Option<&str>) -> String {
    let who = match (&by_hand.by, name) {
        (None, _) => "Manual".into(),
        (Some(_), None) => "Set by an automation".into(),
        (Some(_), Some(name)) => format!("Set by “{name}”"),
    };
    until.map_or_else(|| who.clone(), |until| format!("{who} until {until}"))
}

/// What becomes of a device that somebody has set by hand. The name is that of the automation, if this person may know it.
pub fn after_by_hand(by_hand: &ByHand, name: Option<&str>, region: &Region) -> String {
    let who = name.map_or_else(|| "an automation".into(), |name| format!("“{name}”"));
    let wants = &by_hand.wants;
    let (does, would) = match &*wants.name {
        "on" => ("turns it on".into(), "turn it on".into()),
        "off" => ("turns it off".into(), "turn it off".into()),
        _ => (format!("sets it to {}", amount(wants, region)), format!("set it to {}", amount(wants, region))),
    };
    match by_hand.until {
        Some(_) => format!("Then {who} {does}."),
        None => format!("{} would {would}. It takes over again with its next change.", capital(&who)),
    }
}

/// What becomes of the automations that use a device when it's removed. The names are theirs.
pub fn after_removal(names: &[&str]) -> Option<String> {
    let gone = "won't be able to control or read it anymore.";
    match names {
        [] => None,
        [one] => Some(format!("“{one}” {gone}")),
        [one, other] => Some(format!("“{one}” and “{other}” {gone}")),
        more => Some(format!("{} automations {gone}", more.len())),
    }
}

/// Whether this rule decides about what somebody has set by hand.
pub fn is_about(rule: &RuleNow, by_hand: &ByHand) -> bool {
    let state = rule.keeps.as_ref().and_then(|keeps| keeps.state.as_deref()).unwrap_or_default();
    match &*by_hand.wants.name {
        "on" | "off" => state == "isOn",
        "level" | "open" | "close" => matches!(state, "level" | "position" | "speed" | "isOpen"),
        "target" => state == "targetTemperature",
        "warmth" => state == "whiteness",
        name => state == name,
    }
}

/// One line of what an automation did: what it was about, and what happened.
pub fn did(did: &RuleDid, region: &Region) -> (String, String) {
    let command = did.command.as_ref().map(|command| match (&command.to, &*command.name) {
        (Value::Null, name) => match name {
            "on" => "Turned on".into(),
            "off" => "Turned off".into(),
            "open" => "Opened".into(),
            "close" => "Closed".into(),
            "lock" => "Locked".into(),
            name => plain(name),
        },
        (_, "level" | "target") => format!("Set to {}", amount(command, region)),
        _ => format!("{} {}", plain(&command.name), amount(command, region)),
    });
    let words = did.words.trim();
    let says = match command {
        Some(command) if words.is_empty() => command,
        Some(command) => format!("{command}: {words}"),
        None => words.to_owned(),
    };
    match &did.device_name {
        Some(device) => (device.clone(), says),
        None if did.is_problem => ("Problem".into(), says),
        None => ("Note".into(), says),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::{ByAutomation, Command, Next};
    use serde_json::json;

    use super::*;

    fn of(device: Option<&str>, state: &str, value: Value) -> Reason {
        Reason {
            device_name: device.map(Into::into),
            state: device.map(|_| state.into()),
            label: device.is_none().then(|| state.into()),
            value,
            ..Reason::default()
        }
    }

    #[test]
    fn reasons_are_in_the_words_of_people() {
        let region = Region::from_locale("en-GB");
        let said = |one: Reason| {
            let (what, says) = reason(&one, &region);
            format!("{what}: {says}")
        };
        assert_eq!(said(of(Some("Hall sensor"), "hasMotion", json!(true))), "Hall sensor: Motion");
        assert_eq!(said(of(None, "isNight", json!(false))), "Is night: No");
        assert_eq!(said(of(Some("Button"), "battery", json!(40))), "Button, battery: 40");
        assert_eq!(said(of(Some("Door"), "isOpen", Value::Null)), "Door: Unknown");
        let warm = Reason { unit: Some("%".into()), ..of(Some("Lamp"), "level", json!(40)) };
        assert_eq!(said(warm), "Lamp: 40%");
        let pressed = Reason { is_event: true, ..of(None, "Every day at 23:00", Value::Null) };
        assert_eq!(said(pressed), "Every day at 23:00: ");
    }

    #[test]
    fn a_rule_says_when_it_runs_next() {
        let at = |minute: i64| Timestamp::from_second(minute * 60).ok();
        let event = |changes_at| Reason { is_event: true, changes_at, ..Reason::default() };
        let because = vec![event(at(9)), event(at(5)), event(None), Reason { changes_at: at(1), ..Reason::default() }];
        assert_eq!(next_run(&RuleNow { because, ..RuleNow::default() }), at(5));
    }

    #[test]
    fn a_rule_says_what_it_wants_next() {
        let (region, now) = (Region::from_locale("en-GB"), |_| "Today at 22:00".into());
        let keeps = Reason { changes_at: Some(Timestamp::UNIX_EPOCH), ..of(Some("Hall lamp"), "isOn", json!(true)) };
        let mut rule = RuleNow { keeps: Some(keeps), ..RuleNow::default() };
        assert_eq!(next_change(&rule, &region, now).as_deref(), Some("Next change: Today at 22:00"));
        rule.next = Some(Next { at: Timestamp::UNIX_EPOCH, value: json!(false), unit: None });
        assert_eq!(next_change(&rule, &region, now).as_deref(), Some("Next change: Today at 22:00, Off"));
    }

    #[test]
    fn a_rule_says_what_it_is_doing() {
        let region = Region::from_locale("en-GB");
        let keeps = RuleNow { keeps: Some(of(Some("Hall lamp"), "isOn", json!(true))), ..RuleNow::default() };
        assert_eq!((rule(&keeps, &region), doing(&keeps, &region)), ("Hall lamp".into(), "On".into()));
        let open = RuleNow { keeps: Some(of(Some("Hall lamp"), "isOn", Value::Null)), ..RuleNow::default() };
        assert_eq!(doing(&open, &region), "Leaves it as it is");
        let daily = Reason { is_event: true, ..of(None, "06:30, Monday to Friday", Value::Null) };
        let window = of(Some("Window"), "isOpen", json!(true));
        let starts = |because| rule(&RuleNow { because, line: Some(4), ..RuleNow::default() }, &region);
        assert_eq!(starts(vec![daily.clone()]), "06:30, Monday to Friday");
        assert_eq!(starts(vec![daily, window]), "When something changes: 06:30, Monday to Friday, Window");
        assert_eq!(starts(Vec::new()), "Rule in line 4");
        let named = RuleNow { label: Some("Washing machine".into()), line: Some(4), ..RuleNow::default() };
        assert_eq!((rule(&named, &region), doing(&named, &region)), ("Washing machine".into(), "Waiting".into()));
        let then = RuleDid {
            at: Timestamp::UNIX_EPOCH,
            line: None,
            is_problem: false,
            words: String::new(),
            device: None,
            device_name: Some("Hall lamp".into()),
            command: Some(Command::new("off")),
        };
        assert_eq!(did(&then, &region), ("Hall lamp".into(), "Turned off".into()));
    }

    #[test]
    fn what_comes_after_by_hand() {
        let region = Region::from_locale("en-GB");
        let (until, wants) = (Some(Timestamp::UNIX_EPOCH), Command::new("off"));
        let mut manual = ByHand { until, automation: None, wants, by: None };
        assert_eq!(after_by_hand(&manual, Some("Evening"), &region), "Then “Evening” turns it off.");
        (manual.until, manual.wants) = (None, Command::to("target", 19));
        let words = "An automation would set it to 19°. It takes over again with its next change.";
        assert_eq!(after_by_hand(&manual, None, &region), words);
        assert_eq!(by_hand(&manual, None, None), "Manual");
        assert_eq!(by_hand(&manual, None, Some("04:00")), "Manual until 04:00");
        manual.by = Some(ByAutomation::default());
        assert_eq!(by_hand(&manual, None, Some("04:00")), "Set by an automation until 04:00");
        assert_eq!(by_hand(&manual, Some("Film evening"), None), "Set by “Film evening”");
    }
}
