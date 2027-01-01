//! Finds out what an automation does. It's gone through once for each thing that can start it, with everything that is known
//! at that moment, so what it only decides by the button or by the trigger is decided here. Whatever isn't understood
//! completely gives nothing at all, because half of an automation would be a new one.

use std::{cell::RefCell, collections::HashMap};

use serde_json::{Value, json};

use crate::{
    Unknown,
    facts::Facts,
    home::Thing,
    time::{Time, WEEK, of_day, weekday},
    yaml::{Table, list, names, words},
};

/// What a name there stands for here.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    /// What code calls them, if there are several.
    pub as_one: String,
    /// What people call it.
    pub called: String,
    pub things: Vec<Thing>,
}

pub type Targets = HashMap<String, Target>;

/// What starts something.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Pressed(Thing),
    PressedTwice(Thing),
    HeldDown(Thing),
    Becomes { of: Thing, state: &'static str, is: bool, after: Time },
    At { time: String, on: Vec<&'static str> },
    SunRises,
    SunSets,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Do(Act, Target),
    Wait(Time),
    Until {
        of: Thing,
        state: &'static str,
        is: bool,
        after: Time,
    },
    If(Condition, Vec<Step>, Vec<Step>),
    /// Something that wasn't understood. That only matters if something happens before or after it.
    Unclear(Unknown),
}

/// Whether it does more than wait. A blueprint for a button has a place for everything that somebody can do with it, and
/// most of them stay empty.
fn does_something(steps: &[Step]) -> bool {
    steps.iter().any(|step| match step {
        Step::Do(..) => true,
        Step::If(_, then, other) => does_something(then) || does_something(other),
        _ => false,
    })
}

fn unclear(steps: &[Step]) -> Option<&Unknown> {
    steps.iter().find_map(|step| match step {
        Step::Unclear(what) => Some(what),
        Step::If(_, then, other) => unclear(then).or_else(|| unclear(other)),
        _ => None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    TurnOn,
    TurnOff,
    Toggle,
    /// Turns it on with this brightness.
    Dim(f64),
    /// The color of its white, in kelvin.
    Whiten(f64),
    Open,
    Close,
    Stop,
    Move(f64),
    Lock,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Known(bool),
    Is { of: Thing, state: &'static str, is: bool },
    Between(String, String),
    On(Vec<&'static str>),
    SunIsUp(bool),
    All(Vec<Self>),
    Any(Vec<Self>),
    Not(Box<Self>),
}

impl Condition {
    fn all(all: Vec<Self>) -> Self {
        if all.contains(&Self::Known(false)) {
            return Self::Known(false);
        }
        let mut left: Vec<Self> = Vec::new();
        for one in all {
            match one {
                Self::Known(_) => {}
                Self::All(more) => left.extend(more),
                one => left.push(one),
            }
        }
        match left.len() {
            0 => Self::Known(true),
            1 => left.remove(0),
            _ => Self::All(left),
        }
    }

    fn any(all: Vec<Self>) -> Self {
        // In the dark is after sunset or before sunrise, which Home Assistant can't say at once.
        if all == [Self::after_sun(true, true), Self::after_sun(false, false)]
            || all == [Self::after_sun(false, false), Self::after_sun(true, true)]
        {
            return Self::SunIsUp(false);
        }
        if all.contains(&Self::Known(true)) {
            return Self::Known(true);
        }
        let mut left: Vec<Self> = all.into_iter().filter(|one| !matches!(one, Self::Known(_))).collect();
        match left.len() {
            0 => Self::Known(false),
            1 => left.remove(0),
            _ => Self::Any(left),
        }
    }

    fn not(one: Self) -> Self {
        match one {
            Self::Known(is) => Self::Known(!is),
            Self::SunIsUp(is) => Self::SunIsUp(!is),
            Self::Is { of, state, is } => Self::Is { of, state, is: !is },
            Self::Not(one) => *one,
            one => Self::Not(Box::new(one)),
        }
    }

    /// Before or after the sun sets or rises, which means on the same day there.
    fn after_sun(sets: bool, is_after: bool) -> Self {
        let evening = Self::All(vec![Self::SunIsUp(false), Self::Between("12:00".into(), "00:00".into())]);
        let morning = Self::All(vec![Self::SunIsUp(false), Self::Between("00:00".into(), "12:00".into())]);
        match (sets, is_after) {
            (true, true) => evening,
            (true, false) => Self::Not(Box::new(evening)),
            (false, false) => morning,
            (false, true) => Self::Not(Box::new(morning)),
        }
    }

    /// Whether only the time of day decides about it.
    pub fn is_about_time(&self) -> bool {
        match self {
            Self::Known(_) | Self::Between(..) | Self::On(_) | Self::SunIsUp(_) => true,
            Self::Is { .. } => false,
            Self::All(all) | Self::Any(all) => all.iter().all(Self::is_about_time),
            Self::Not(one) => one.is_about_time(),
        }
    }
}

/// What happens when it's started again while it still waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Single,
    Restart,
    Queued,
    Parallel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub when: Vec<Event>,
    pub steps: Vec<Step>,
}

/// What a button says, by what people do with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gesture {
    Once,
    Twice,
    Hold,
    LetGo,
    /// Three presses, or one that isn't over yet.
    Other,
}

/// What Home Assistant says about the buttons of Matter devices, in its newest and in earlier versions, with the
/// number of presses that it says along with some.
const GESTURES: [(&str, Option<u64>, Gesture); 21] = [
    ("initial_press", None, Gesture::Once),
    ("short_release", None, Gesture::Once),
    ("switch_latched", None, Gesture::Once),
    ("press_start", None, Gesture::Once),
    ("press_end", None, Gesture::Once),
    ("single_press", None, Gesture::Once),
    ("multi_press_1", None, Gesture::Once),
    ("multi_press_2", None, Gesture::Twice),
    ("multi_press", Some(2), Gesture::Twice),
    ("long_press", None, Gesture::Hold),
    ("long_press_start", None, Gesture::Hold),
    ("long_release", None, Gesture::LetGo),
    ("long_press_end", None, Gesture::LetGo),
    ("multi_press", Some(3), Gesture::Other),
    ("multi_press_3", None, Gesture::Other),
    ("multi_press_4", None, Gesture::Other),
    ("multi_press_5", None, Gesture::Other),
    ("multi_press_6", None, Gesture::Other),
    ("multi_press_7", None, Gesture::Other),
    ("multi_press_8", None, Gesture::Other),
    ("multi_press_ongoing", None, Gesture::Other),
];

/// What each gesture does with a button.
struct Presses {
    button: Thing,
    steps: Vec<(Gesture, Vec<Step>)>,
}

impl Presses {
    fn of(&self, gesture: Gesture) -> Option<&Vec<Step>> {
        self.steps.iter().find(|(its, _)| *its == gesture).map(|(_, steps)| steps)
    }

    /// What it comes down to here, where `pressed` is said as soon as the button goes down.
    fn rules(self) -> Option<Vec<(Event, Vec<Step>)>> {
        let button = || self.button.clone();
        let (once, twice, hold) = (self.of(Gesture::Once), self.of(Gesture::Twice), self.of(Gesture::Hold));
        // Whoever doesn't ask how it was pressed only wants to know that it was.
        if let Some(once) = once
            && self.steps.iter().all(|(_, steps)| steps == once)
        {
            return Some(vec![(Event::Pressed(button()), once.clone())]);
        }
        let is_lost = self.of(Gesture::LetGo).or(self.of(Gesture::Other)).is_some();
        // The first of two presses would already do what one does.
        if is_lost || once.is_some() && (twice.is_some() || hold.is_some()) {
            return None;
        }
        let all = [
            once.map(|steps| (Event::Pressed(button()), steps.clone())),
            twice.map(|steps| (Event::PressedTwice(button()), steps.clone())),
            hold.map(|steps| (Event::HeldDown(button()), steps.clone())),
        ];
        Some(all.into_iter().flatten().collect())
    }
}

/// What starts it, with what is known then.
enum Start {
    Event(Event),
    Gesture(Thing, Gesture),
}

pub struct Automation<'a> {
    item: &'a Table,
    targets: &'a Targets,
    /// Why it has just given up on something.
    because: RefCell<Option<Unknown>>,
}

impl<'a> Automation<'a> {
    pub fn new(item: &'a Table, targets: &'a Targets) -> Self {
        Self { item, targets, because: RefCell::default() }
    }

    /// Gives up, and remembers why. What was remembered deeper inside says more.
    fn unknown<T>(&self, what: impl FnOnce() -> Unknown) -> Option<T> {
        self.because.borrow_mut().get_or_insert_with(what);
        None
    }

    /// Why it gave up.
    pub fn because(&self) -> Unknown {
        self.because.take().unwrap_or(Unknown::Together)
    }

    fn get(&self, names: [&str; 2]) -> Option<&'a Value> {
        names.iter().find_map(|name| self.item.get(*name))
    }

    pub fn mode(&self) -> Option<Mode> {
        Some(match self.item.get("mode").map(Value::as_str) {
            None | Some(Some("single")) => Mode::Single,
            Some(Some("restart")) => Mode::Restart,
            Some(Some("queued")) => Mode::Queued,
            Some(Some("parallel")) => Mode::Parallel,
            Some(_) => return None,
        })
    }

    pub fn rules(&self) -> Option<Vec<Rule>> {
        let mut found: Vec<(Event, Vec<Step>)> = Vec::new();
        let mut pressed: Vec<Presses> = Vec::new();
        for (index, trigger) in list(self.get(["triggers", "trigger"])).into_iter().enumerate() {
            for (start, known) in self.starts(trigger, index)? {
                let steps = self.run(known)?;
                if !does_something(&steps) {
                    continue;
                }
                if let Some(what) = unclear(&steps) {
                    return self.unknown(|| what.clone());
                }
                match start {
                    Start::Event(event) => found.push((event, steps)),
                    Start::Gesture(button, gesture) => {
                        let at = pressed.iter().position(|presses| presses.button == button).unwrap_or_else(|| {
                            pressed.push(Presses { button, steps: Vec::new() });
                            pressed.len() - 1
                        });
                        match pressed[at].of(gesture) {
                            Some(known) if *known != steps => return None,
                            Some(_) => {}
                            None => pressed[at].steps.push((gesture, steps)),
                        }
                    }
                }
            }
        }
        for presses in pressed {
            found.extend(presses.rules()?);
        }
        let mut rules: Vec<Rule> = Vec::new();
        for (event, steps) in found {
            match rules.iter_mut().find(|rule| rule.steps == steps) {
                Some(rule) => rule.when.push(event),
                None => rules.push(Rule { when: vec![event], steps }),
            }
        }
        (!rules.is_empty()).then_some(rules)
    }

    /// Everything that one trigger can be, with what is known then.
    fn starts(&self, trigger: &Value, index: usize) -> Option<Vec<(Start, Facts)>> {
        let kind = || trigger.get("trigger").or(trigger.get("platform")).and_then(Value::as_str).unwrap_or_default();
        self.starts_of(trigger, index).or_else(|| self.unknown(|| Unknown::Trigger(kind().into())))
    }

    fn starts_of(&self, trigger: &Value, index: usize) -> Option<Vec<(Start, Facts)>> {
        if trigger.get("enabled") == Some(&Value::Bool(false)) {
            return Some(Vec::new());
        }
        let kind = trigger.get("trigger").or(trigger.get("platform"))?.as_str()?;
        let id = trigger.get("id").cloned().unwrap_or_else(|| index.to_string().into());
        let known = |platform: &str, more: Value| {
            let mut facts = json!({ "id": id, "idx": index.to_string(), "platform": platform });
            if let (Some(facts), Value::Object(more)) = (facts.as_object_mut(), more) {
                facts.extend(more);
            }
            Facts::new(facts)
        };
        let options = trigger.get("options").unwrap_or(&Value::Null);
        let event = |event: Event| vec![(Start::Event(event), known(kind, Value::Null))];
        Some(match kind {
            "time" => {
                let on = days(trigger.get("weekday"))?;
                let times =
                    list(trigger.get("at")).into_iter().map(|at| of_day(at.as_str()?)).collect::<Option<Vec<_>>>()?;
                let at = |time| (Start::Event(Event::At { time, on: on.clone() }), known(kind, Value::Null));
                times.into_iter().map(at).collect()
            }
            "sun" => {
                let offset = trigger.get("offset").map_or(Some(Time::NONE), Time::read)?;
                match trigger.get("event")?.as_str()? {
                    "sunset" if offset.is_none() => event(Event::SunSets),
                    "sunrise" if offset.is_none() => event(Event::SunRises),
                    _ => return None,
                }
            }
            "state" => {
                let mut all = Vec::new();
                for name in names(trigger.get("entity_id"))? {
                    all.extend(match name.starts_with("event.") {
                        true => self.gestures(&name, trigger, known)?,
                        false => self.changes(&name, trigger, known)?,
                    });
                }
                all
            }
            "device" => {
                let of = trigger.get("entity_id")?.as_str()?;
                let (to, after) = (trigger.get("type")?.as_str()?, trigger.get("for"));
                let to = match to {
                    "turned_on" | "motion" | "occupied" | "opened" | "moist" | "smoke" => true,
                    "turned_off" | "no_motion" | "not_occupied" | "not_opened" | "not_moist" | "no_smoke" => false,
                    _ => return None,
                };
                vec![self.change(of, trigger.get("domain")?.as_str()?, to, time(after)?, known(kind, Value::Null))?]
            }
            "event.received" | "button.pressed" | "button.held" => {
                let wanted = match kind {
                    "event.received" => words(options.get("event_type"))?,
                    "button.pressed" => match options.get("press_count").map_or(Some(1), number).unwrap_or_default() {
                        1 => vec!["single_press".into()],
                        2 => vec!["multi_press_2".into()],
                        _ => return None,
                    },
                    _ if options.get("interval").is_none() => vec!["long_press".into()],
                    _ => return None,
                };
                let filter = json!({ "attribute": "event_type", "to": wanted });
                let mut all = Vec::new();
                for name in entities(trigger.get("target")?)? {
                    all.extend(self.gestures(&name, &filter, known)?);
                }
                all
            }
            _ => {
                let (domain, what) = kind.split_once('.')?;
                let to = match what {
                    "detected" | "turned_on" | "opened" => true,
                    "cleared" | "turned_off" | "closed" => false,
                    _ => return None,
                };
                let of = entities(trigger.get("target")?)?;
                // Otherwise it says which of several counts.
                if of.len() != 1
                    && options.get("behavior").is_some_and(|behavior| behavior != "each" && behavior != "any")
                {
                    return None;
                }
                let after = time(options.get("for"))?;
                of.iter()
                    .map(|of| self.change(of, domain, to, after, known(kind, Value::Null)))
                    .collect::<Option<_>>()?
            }
        })
    }

    /// A button, which says its last press as an attribute and the moment of that as its state.
    fn gestures(
        &self,
        name: &str,
        trigger: &Value,
        known: impl Fn(&str, Value) -> Facts,
    ) -> Option<Vec<(Start, Facts)>> {
        let button = self.one(name).filter(|thing| thing.is("Button"))?;
        // It's gone for a moment now and then, and some want to hear nothing of that.
        let is_gone = |words: &[String]| words.iter().all(|word| matches!(&**word, "unavailable" | "unknown"));
        if !is_gone(&words(trigger.get("not_from"))?) || !is_gone(&words(trigger.get("not_to"))?) {
            return None;
        }
        let (from, to) = (words(trigger.get("from"))?, words(trigger.get("to"))?);
        let wanted = match trigger.get("attribute").map(Value::as_str) {
            None if from.is_empty() && to.is_empty() => Vec::new(),
            Some(Some("event_type")) if from.is_empty() => to,
            _ => return None,
        };
        if trigger.get("for").is_some() {
            return None;
        }
        let gestures = GESTURES.iter().filter(|(kind, ..)| wanted.is_empty() || wanted.iter().any(|one| one == kind));
        let start = |(kind, presses, gesture): &(&str, Option<u64>, Gesture)| {
            let mut attributes = json!({ "event_type": kind });
            if let Some(presses) = presses {
                attributes["press_count"] = (*presses).into();
            }
            let to = json!({ "entity_id": name, "state": "2027-01-01T12:00:00.000+00:00", "attributes": attributes });
            let from = json!({ "entity_id": name, "state": "2027-01-01T11:00:00.000+00:00" });
            let facts = known("state", json!({ "entity_id": name, "to_state": to, "from_state": from }));
            (Start::Gesture(button.clone(), *gesture), facts)
        };
        let all: Vec<_> = gestures.map(start).collect();
        // A word that isn't among them isn't from a button of a Matter device.
        let is_known = |one: &String| GESTURES.iter().any(|(kind, ..)| one == kind);
        wanted.iter().all(is_known).then_some(all)
    }

    /// Something that is either so or not.
    fn changes(
        &self,
        name: &str,
        trigger: &Value,
        known: impl Fn(&str, Value) -> Facts,
    ) -> Option<Vec<(Start, Facts)>> {
        if ["attribute", "not_from", "not_to"].iter().any(|name| trigger.get(*name).is_some()) {
            return None;
        }
        let domain = name.split_once('.')?.0;
        let sides = |words: Vec<String>| words.iter().map(|word| side(word)).collect::<Option<Vec<bool>>>();
        let (from, to) = (sides(words(trigger.get("from"))?)?, sides(words(trigger.get("to"))?)?);
        let after = time(trigger.get("for"))?;
        let mut all = Vec::new();
        for is in [true, false] {
            if (to.is_empty() || to.contains(&is)) && (from.is_empty() || from.contains(&!is)) {
                let [now, before] = [is, !is].map(|is| json!({ "entity_id": name, "state": said(domain, is) }));
                let facts = known("state", json!({ "entity_id": name, "to_state": now, "from_state": before }));
                all.push(self.change(name, domain, is, after, facts)?);
            }
        }
        Some(all)
    }

    fn change(&self, name: &str, domain: &str, is: bool, after: Time, known: Facts) -> Option<(Start, Facts)> {
        let of = self.one(name)?;
        let (state, is) = state_of(of, domain, is)?;
        Some((Start::Event(Event::Becomes { of: of.clone(), state, is, after }), known))
    }

    fn target(&self, name: &str) -> Option<&'a Target> {
        self.targets.get(name).or_else(|| self.unknown(|| Unknown::Device(name.into())))
    }

    fn one(&self, name: &str) -> Option<&'a Thing> {
        match &self.target(name)?.things[..] {
            [thing] => Some(thing),
            _ => None,
        }
    }

    /// What it does then.
    fn run(&self, mut known: Facts) -> Option<Vec<Step>> {
        for name in ["trigger_variables", "variables"] {
            learn(self.item.get(name), &mut known);
        }
        let conditions = list(self.get(["conditions", "condition"]));
        let met: Option<Vec<Condition>> = conditions.into_iter().map(|one| self.condition(one, &known)).collect();
        let met = met.map(Condition::all);
        let met = met.ok_or_else(|| self.because());
        if met == Ok(Condition::Known(false)) {
            return Some(Vec::new());
        }
        let steps = self.sequence(self.get(["actions", "action"]), &mut known)?;
        Some(only_if(met, steps, Vec::new()))
    }

    fn sequence(&self, actions: Option<&Value>, known: &mut Facts) -> Option<Vec<Step>> {
        let mut steps = Vec::new();
        let all = list(actions);
        for (index, action) in all.iter().enumerate() {
            if action.get("enabled") == Some(&Value::Bool(false)) {
                continue;
            }
            // Only what comes after it in the same list depends on a condition.
            if action.is_string() || action.get("condition").is_some() {
                let met = self.condition(action, known).ok_or_else(|| self.because());
                let rest = all[index + 1..].iter().map(|&action| action.clone()).collect();
                let rest = match met {
                    Ok(Condition::Known(false)) => Vec::new(),
                    _ => self.sequence(Some(&Value::Array(rest)), known)?,
                };
                steps.extend(only_if(met, rest, Vec::new()));
                return Some(steps);
            }
            steps.extend(self.action(action, known)?);
        }
        Some(steps)
    }

    fn action(&self, action: &Value, known: &mut Facts) -> Option<Vec<Step>> {
        let of = |name: &str| action.get(name).and_then(Value::as_str);
        let name = || match of("action").or(of("service")) {
            Some(service) => service.to_owned(),
            None if let (Some(domain), Some(kind)) = (of("domain"), of("type")) => format!("{domain}.{kind}"),
            None => {
                let mut names = action.as_object().into_iter().flatten().map(|(name, _)| name);
                names.find(|name| !matches!(&***name, "alias" | "enabled" | "metadata")).cloned().unwrap_or_default()
            }
        };
        self.steps_of(action, known).or_else(|| self.unknown(|| Unknown::Action(name())))
    }

    fn steps_of(&self, action: &Value, known: &mut Facts) -> Option<Vec<Step>> {
        let unclear = |name: &str| vec![Step::Unclear(Unknown::Action(name.into()))];
        if let Some(service) = action.get("action").or(action.get("service")) {
            return self.service(&known.text(service)?, action, known);
        }
        if let Some(kind) = action.get("type") {
            // One that was made by choosing a device.
            let data = json!({ "brightness_pct": action.get("brightness_pct") });
            let same = json!({ "entity_id": action.get("entity_id"), "data": data });
            return self.service(&format!("{}.{}", action.get("domain")?.as_str()?, kind.as_str()?), &same, known);
        }
        if let Some(wait) = action.get("delay") {
            return Some(match known.value(wait).and_then(|wait| Time::read(&wait)) {
                Some(Time::NONE) => Vec::new(),
                Some(time) => vec![Step::Wait(time)],
                None => unclear("delay"),
            });
        }
        if let Some(waits) = action.get("wait_for_trigger") {
            let until = self.until(waits).filter(|_| action.get("timeout").is_none());
            self.because.take();
            return Some(until.map_or_else(|| unclear("wait_for_trigger"), |until| vec![until]));
        }
        if let Some(name) = ["wait_template", "stop"].into_iter().find(|name| action.get(*name).is_some()) {
            return Some(unclear(name));
        }
        if let Some(repeat) = action.get("repeat") {
            let steps = self.sequence(repeat.get("sequence"), &mut known.clone())?;
            return (!does_something(&steps)).then(|| unclear("repeat"));
        }
        if let Some(variables) = action.get("variables") {
            learn(Some(variables), known);
            return Some(Vec::new());
        }
        if let Some(sequence) = action.get("sequence") {
            return self.sequence(Some(sequence), known);
        }
        if let Some(met) = action.get("if") {
            let then = || self.sequence(action.get("then"), &mut known.clone());
            let other = || self.sequence(action.get("else"), &mut known.clone());
            return Some(match self.all_of(Some(met), known) {
                Ok(Condition::Known(true)) => then()?,
                Ok(Condition::Known(false)) => other()?,
                met => only_if(met, then()?, other()?),
            });
        }
        if let Some(options) = action.get("choose") {
            return self.choose(&list(Some(options)), action.get("default"), known);
        }
        None
    }

    fn until(&self, waits: &Value) -> Option<Step> {
        let [trigger] = list(Some(waits))[..] else { return None };
        match &self.starts(trigger, 0)?[..] {
            [(Start::Event(Event::Becomes { of, state, is, after }), _)] => {
                Some(Step::Until { of: of.clone(), state, is: *is, after: *after })
            }
            _ => None,
        }
    }

    fn choose(&self, options: &[&Value], default: Option<&Value>, known: &Facts) -> Option<Vec<Step>> {
        let Some((first, rest)) = options.split_first() else {
            return self.sequence(default, &mut known.clone());
        };
        let then = || self.sequence(first.get("sequence"), &mut known.clone());
        Some(match self.all_of(first.get("conditions"), known) {
            Ok(Condition::Known(true)) => then()?,
            Ok(Condition::Known(false)) => self.choose(rest, default, known)?,
            met => only_if(met, then()?, self.choose(rest, default, known)?),
        })
    }

    fn all_of(&self, conditions: Option<&Value>, known: &Facts) -> Result<Condition, Unknown> {
        let all = list(conditions).into_iter().map(|one| self.condition(one, known)).collect::<Option<_>>();
        all.map(Condition::all).ok_or_else(|| self.because())
    }

    fn condition(&self, condition: &Value, known: &Facts) -> Option<Condition> {
        let kind = || condition.get("condition").and_then(Value::as_str).unwrap_or("template");
        self.condition_of(condition, known).or_else(|| self.unknown(|| Unknown::Condition(kind().into())))
    }

    fn condition_of(&self, condition: &Value, known: &Facts) -> Option<Condition> {
        if let Value::String(template) = condition {
            return known.is_true(template).map(Condition::Known);
        }
        if condition.get("enabled") == Some(&Value::Bool(false)) {
            return Some(Condition::Known(true));
        }
        let inner = || {
            let all = list(condition.get("conditions")).into_iter().map(|one| self.condition(one, known));
            all.collect::<Option<Vec<_>>>()
        };
        for (short, make) in [("and", Condition::all as fn(Vec<Condition>) -> Condition), ("or", Condition::any)] {
            if let Some(all) = condition.get(short) {
                let all = list(Some(all)).into_iter().map(|one| self.condition(one, known)).collect::<Option<_>>()?;
                return Some(make(all));
            }
        }
        if let Some(all) = condition.get("not") {
            let all = list(Some(all)).into_iter().map(|one| self.condition(one, known)).collect::<Option<_>>()?;
            return Some(Condition::not(Condition::any(all)));
        }
        Some(match condition.get("condition")?.as_str()? {
            "and" => Condition::all(inner()?),
            "or" => Condition::any(inner()?),
            "not" => Condition::not(Condition::any(inner()?)),
            "template" => Condition::Known(known.is_true(condition.get("value_template")?.as_str()?)?),
            "trigger" => {
                let is = known.trigger("id")?;
                Condition::Known(list(condition.get("id")).into_iter().any(|id| same(id, is)))
            }
            "time" => {
                let side = |name: &str| condition.get(name).map_or(Some(None), |at| of_day(at.as_str()?).map(Some));
                let (after, before) = (side("after")?, side("before")?);
                let midnight = || "00:00".to_owned();
                let between = (after.is_some() || before.is_some())
                    .then(|| Condition::Between(after.unwrap_or_else(midnight), before.unwrap_or_else(midnight)));
                let on = days(condition.get("weekday"))?;
                let on = (!on.is_empty()).then_some(Condition::On(on));
                Condition::all(between.into_iter().chain(on).collect())
            }
            "sun" => {
                if condition.get("after_offset").or(condition.get("before_offset")).is_some() {
                    return None;
                }
                let sets = |name: &str| match condition.get(name).map(Value::as_str) {
                    None => Some(None),
                    Some(Some("sunset")) => Some(Some(true)),
                    Some(Some("sunrise")) => Some(Some(false)),
                    Some(_) => None,
                };
                match (sets("after")?, sets("before")?) {
                    (Some(false), Some(true)) => Condition::SunIsUp(true),
                    // Both can't be on the same day, and it means the night.
                    (Some(true), Some(false)) => Condition::SunIsUp(false),
                    (Some(after), None) => Condition::after_sun(after, true),
                    (None, Some(before)) => Condition::after_sun(before, false),
                    _ => return None,
                }
            }
            "state" => self.is_state(condition, known)?,
            "device" => {
                let is = match condition.get("type")?.as_str()? {
                    "is_on" | "is_motion" | "is_occupied" | "is_open" | "is_moist" => true,
                    "is_off" | "is_no_motion" | "is_not_occupied" | "is_not_open" | "is_not_moist" => false,
                    _ => return None,
                };
                if condition.get("for").is_some() {
                    return None;
                }
                let of = self.one(condition.get("entity_id")?.as_str()?)?;
                let (state, is) = state_of(of, condition.get("domain")?.as_str()?, is)?;
                Condition::Is { of: of.clone(), state, is }
            }
            _ => return None,
        })
    }

    fn is_state(&self, condition: &Value, known: &Facts) -> Option<Condition> {
        if condition.get("for").is_some() {
            return None;
        }
        let of = names(condition.get("entity_id"))?;
        let wanted = words(condition.get("state"))?;
        if let Some(attribute) = condition.get("attribute") {
            // Which press it was is known, if it's this button that was pressed.
            let [of] = &of[..] else { return None };
            let now = known.trigger("to_state").filter(|now| now["entity_id"] == **of && attribute == "event_type")?;
            return Some(Condition::Known(wanted.iter().any(|one| now["attributes"]["event_type"] == **one)));
        }
        let [wanted] = &wanted[..] else { return None };
        let mut all = Vec::new();
        for name in &of {
            let (domain, things) = (name.split_once('.')?.0, &self.target(name)?.things);
            let is = side(wanted)?;
            let one = |thing: &Thing| {
                let (state, is) = state_of(thing, domain, is)?;
                Some(Condition::Is { of: thing.clone(), state, is })
            };
            let each = things.iter().map(one).collect::<Option<Vec<_>>>()?;
            // A group is on as soon as one of it is.
            all.push(if is { Condition::any(each) } else { Condition::all(each) });
        }
        Some(match condition.get("match").and_then(Value::as_str) {
            Some("any") => Condition::any(all),
            _ => Condition::all(all),
        })
    }

    /// What a service does with its devices.
    fn service(&self, name: &str, action: &Value, known: &Facts) -> Option<Vec<Step>> {
        let (domain, what) = name.split_once('.')?;
        let empty = Value::Object(Table::new());
        let data = known.value(action.get("data").unwrap_or(&empty))?;
        let data = data.as_object()?;
        let target = known.value(action.get("target").unwrap_or(&empty))?;
        let mut of = entities(&target)?;
        for place in [action.get("entity_id"), data.get("entity_id")] {
            of.extend(names(place)?);
        }
        let mut given: Vec<(&str, &Value)> = Vec::new();
        for (name, value) in data.iter().filter(|(name, value)| *name != "entity_id" && !value.is_null()) {
            given.push((name, value));
        }
        let switches = ["light", "switch", "fan", "homeassistant"].contains(&domain);
        let acts = match (domain, what) {
            (_, "turn_on") if switches => turned_on(&given)?,
            (_, "turn_off") if switches && is_only_slower(&given)? => vec![Act::TurnOff],
            (_, "toggle") if switches && is_only_slower(&given)? => vec![Act::Toggle],
            ("cover", "set_cover_position") => match given[..] {
                [("position", to)] => vec![Act::Move(to.as_f64().filter(|to| (0. ..=100.).contains(to))?)],
                _ => return None,
            },
            _ if !given.is_empty() => return None,
            ("cover", "open_cover") => vec![Act::Open],
            ("cover", "close_cover") => vec![Act::Close],
            ("cover", "stop_cover") => vec![Act::Stop],
            ("lock", "lock") => vec![Act::Lock],
            _ => return None,
        };
        let targets = of.iter().map(|name| self.target(name)).collect::<Option<Vec<_>>>()?;
        let can = |thing: &Thing| {
            acts.iter().all(|act| {
                thing.is(match act {
                    Act::TurnOn | Act::TurnOff | Act::Toggle => "Switch",
                    Act::Dim(_) => "DimmableLight",
                    Act::Whiten(_) => "WhiteLight",
                    Act::Open => "Blind",
                    Act::Close | Act::Stop => "Cover",
                    Act::Move(_) => "AdjustableBlind",
                    Act::Lock => "Lock",
                })
            })
        };
        if targets.is_empty() || !targets.iter().all(|target| target.things.iter().all(can)) {
            return None;
        }
        Some(targets.into_iter().flat_map(|target| acts.iter().map(|act| Step::Do(*act, target.clone()))).collect())
    }
}

/// How a light is when it goes on.
fn turned_on(given: &[(&str, &Value)]) -> Option<Vec<Act>> {
    let (mut level, mut white) = (None, None);
    for (name, value) in given {
        let number = value.as_f64().or_else(|| value.as_str()?.parse().ok());
        match *name {
            "brightness_pct" => level = Some(number?),
            "brightness" => level = Some((number? / 2.55).round()),
            "color_temp_kelvin" | "kelvin" => white = Some(number?),
            "transition" if is_short(value) => {}
            _ => return None,
        }
    }
    let level = match level {
        Some(level) if !(0. ..=100.).contains(&level) => return None,
        Some(0.) => return Some(vec![Act::TurnOff]),
        level => level.map_or(Act::TurnOn, Act::Dim),
    };
    Some(white.map(Act::Whiten).into_iter().chain([level]).collect())
}

/// A light here takes its own time to go on and off, which is about as long as most people want it.
fn is_only_slower(given: &[(&str, &Value)]) -> Option<bool> {
    given.iter().all(|(name, value)| *name == "transition" && is_short(value)).then_some(true)
}

fn is_short(time: &Value) -> bool {
    Time::read(time).is_some_and(|time| time.seconds() <= 3.)
}

/// Without a condition that was understood, it's only clear if nothing happens either way.
fn only_if(met: Result<Condition, Unknown>, then: Vec<Step>, other: Vec<Step>) -> Vec<Step> {
    match met {
        Ok(Condition::Known(true)) => then,
        Ok(Condition::Known(false)) => other,
        _ if then.is_empty() && other.is_empty() => Vec::new(),
        Err(why) => [vec![Step::Unclear(why)], then, other].concat(),
        Ok(met) if then.is_empty() => vec![Step::If(Condition::not(met), other, then)],
        Ok(met) => vec![Step::If(met, then, other)],
    }
}

fn learn(variables: Option<&Value>, known: &mut Facts) {
    for (name, value) in variables.and_then(Value::as_object).into_iter().flatten() {
        known.learn(name, value);
    }
}

/// The names in a target. One with a room or a whole device isn't a list of names.
fn entities(target: &Value) -> Option<Vec<String>> {
    let target = target.as_object()?;
    target.keys().all(|name| name == "entity_id").then(|| names(target.get("entity_id")))?
}

fn time(value: Option<&Value>) -> Option<Time> {
    value.map_or(Some(Time::NONE), Time::read)
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn same(one: &Value, other: &Value) -> bool {
    let word = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_owned);
    word(one) == word(other)
}

fn days(value: Option<&Value>) -> Option<Vec<&'static str>> {
    let mut days = names(value)?.iter().map(|day| weekday(day)).collect::<Option<Vec<_>>>()?;
    days.sort_by_key(|day| WEEK.iter().position(|known| known == day));
    days.dedup();
    // Every day is no condition.
    if days.len() == WEEK.len() {
        days.clear();
    }
    Some(days)
}

/// What the two sides of something are called.
fn side(word: &str) -> Option<bool> {
    match word {
        "on" | "open" | "locked" => Some(true),
        "off" | "closed" | "unlocked" => Some(false),
        _ => None,
    }
}

fn said(domain: &str, is: bool) -> &'static str {
    match (domain, is) {
        ("cover", true) => "open",
        ("cover", false) => "closed",
        ("lock", true) => "locked",
        ("lock", false) => "unlocked",
        (_, true) => "on",
        (_, false) => "off",
    }
}

fn state_of(thing: &Thing, domain: &str, is: bool) -> Option<(&'static str, bool)> {
    thing.yes_or_no(domain).map(|state| (state, is))
}
