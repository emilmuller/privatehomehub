//! Writes the code, the way that a person would who knows the library in `packages/home`.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    home::Thing,
    plan::{Plan, WhileMoving, has_waits},
    steps::{Act, Condition, Event, Mode, Rule, Step, Target},
    time::Time,
};

/// What the code itself calls something, or imports from the library.
const OWN: [&str; 15] = [
    "anyOf",
    "at",
    "delayAsync",
    "device",
    "isStill",
    "keep",
    "kelvin",
    "light",
    "percent",
    "sun",
    "time",
    "toggleAll",
    "untilAsync",
    "whenever",
    "home",
];

#[derive(Default)]
struct Writer {
    library: BTreeSet<&'static str>,
    /// What devices are called in this file, by their names in code.
    devices: BTreeMap<String, String>,
    /// Several things under one name.
    groups: Vec<(String, Target)>,
}

pub fn write(plan: &Plan) -> String {
    let mut writer = Writer::default();
    let body = match plan {
        Plan::WhileMoving(moving) => writer.while_moving(moving),
        Plan::Each(rules, mode) => {
            let rules: Vec<String> = rules.iter().map(|rule| writer.rule(rule, *mode)).collect();
            rules.join("\n")
        }
    };
    let list = |names: Vec<String>| names.join(", ");
    let library = list(writer.library.iter().map(|name| (*name).to_owned()).collect());
    let device = |(name, local): (&String, &String)| match name == local {
        true => name.clone(),
        false => format!("{name} as {local}"),
    };
    let devices = list(writer.devices.iter().map(device).collect());
    let mut code = format!("import {{ {library} }} from \"home\";\nimport {{ {devices} }} from \"devices\";\n\n");
    for (name, target) in std::mem::take(&mut writer.groups) {
        let things = list(target.things.iter().map(|thing| writer.thing(thing)).collect());
        code += &format!("const {name} = [{things}];\n\n");
    }
    code + &body
}

impl Writer {
    fn library(&mut self, name: &'static str) -> &'static str {
        self.library.insert(name);
        name
    }

    fn thing(&mut self, thing: &Thing) -> String {
        let root = thing.root();
        let local = match OWN.contains(&root) {
            true => format!("{root}Device"),
            false => root.to_owned(),
        };
        let path = format!("{local}{}", &thing.path[root.len()..]);
        self.devices.insert(root.to_owned(), local);
        path
    }

    /// The name of several things.
    fn group(&mut self, target: &Target) -> String {
        if let Some((name, _)) = self.groups.iter().find(|(_, known)| known.things == target.things) {
            return name.clone();
        }
        for thing in &target.things {
            self.thing(thing);
        }
        let mut name = target.as_one.clone();
        let is_taken = |name: &str| {
            OWN.contains(&name)
                || self.devices.values().any(|known| known == name)
                || self.groups.iter().any(|(known, _)| known == name)
        };
        while is_taken(&name) {
            name += "Group";
        }
        self.groups.push((name.clone(), target.clone()));
        name
    }

    /// Does the same with each thing of a target. What it does is written with the name of one.
    fn each(&mut self, target: &Target, work: impl Fn(&str) -> String) -> String {
        match &target.things[..] {
            [thing] => work(&self.thing(thing)),
            things => {
                let one = if things.iter().all(|thing| thing.is("Light")) { "light" } else { "device" };
                format!("for (const {one} of {}) {}", self.group(target), work(one))
            }
        }
    }

    fn while_moving(&mut self, moving: &WhileMoving) -> String {
        let WhileMoving { sensor, target, acts, after, only } = moving;
        let sensor = self.thing(sensor);
        let mut code = String::new();
        let is_moving = match after.is_none() {
            true => format!("{sensor}.hasMotion()"),
            false => {
                code = format!("const isStill = {sensor}.hasMotion.hasBeenFalseFor(\"{}\");\n\n", after.in_code());
                "!isStill()".into()
            }
        };
        let wanted = match only {
            Condition::Known(_) => is_moving,
            only => format!("{} && {is_moving}", self.condition(only, true)),
        };
        self.library("keep");
        code += &self.each(target, |one| format!("keep({one}.isOn, () => {wanted});\n"));
        for act in acts {
            code += &match act {
                Act::Dim(level) => {
                    let level = format!("{}({level})", self.library("percent"));
                    self.each(target, |one| format!("keep({one}.level, () => {level});\n"))
                }
                Act::Whiten(white) => {
                    let white = format!("{}({white})", self.library("kelvin"));
                    self.each(target, |one| format!("keep({one}.whiteness, () => {white});\n"))
                }
                _ => String::new(),
            };
        }
        code
    }

    fn rule(&mut self, rule: &Rule, mode: Mode) -> String {
        let when: Vec<String> = rule.when.iter().map(|event| self.event(event)).collect();
        let when = match &when[..] {
            [one] => one.clone(),
            all => format!("{}({})", self.library("anyOf"), all.join(", ")),
        };
        let waits = has_waits(&rule.steps);
        let options = match mode {
            _ if !waits => "",
            Mode::Single => "",
            Mode::Restart => ", { ifRunning: \"restart\" }",
            Mode::Queued => ", { ifRunning: \"queue\" }",
            Mode::Parallel => ", { ifRunning: \"parallel\" }",
        };
        let start = if waits { "async () => " } else { "() => " };
        let steps: Vec<String> = rule.steps.iter().flat_map(|step| self.step(step, 1)).collect();
        self.library("whenever");
        // What is only one call fits behind the arrow.
        let is_call =
            |line: &String| !line.starts_with("for ") && !line.starts_with("if ") && !line.starts_with("await ");
        match &steps[..] {
            [one] if is_call(&one.trim_start().to_owned()) => {
                format!("whenever({when}, {start}{}{options});\n", one.trim().trim_end_matches(';'))
            }
            steps => format!("whenever({when}, {start}{{\n{}\n}}{options});\n", steps.join("\n")),
        }
    }

    fn event(&mut self, event: &Event) -> String {
        match event {
            Event::Pressed(button) => format!("{}.pressed", self.thing(button)),
            Event::PressedTwice(button) => format!("{}.pressedTwice", self.thing(button)),
            Event::HeldDown(button) => format!("{}.heldDown", self.thing(button)),
            Event::Becomes { of, state, is, after } => {
                let of = self.thing(of);
                match (after.is_none(), *state) {
                    (true, "isOpen") if *is => format!("{of}.isOpen.becameTrue"),
                    (true, state) => format!("{of}.{state}.became{}", if *is { "True" } else { "False" }),
                    (false, state) => format!("{of}.{state}.{}.becameTrue", been(*is, *after)),
                }
            }
            Event::At { time, on } => {
                let days = on.iter().map(|day| format!("\"{day}\"")).collect::<Vec<_>>().join(", ");
                let on = if on.is_empty() { String::new() } else { format!(", {{ on: [{days}] }}") };
                format!("{}(\"{time}\"{on})", self.library("at"))
            }
            Event::SunRises => format!("{}.rises", self.library("sun")),
            Event::SunSets => format!("{}.sets", self.library("sun")),
        }
    }

    /// The lines of one step.
    fn step(&mut self, step: &Step, depth: usize) -> Vec<String> {
        let space = "  ".repeat(depth);
        let line = |text: String| vec![format!("{space}{text}")];
        match step {
            // Nobody gets here with one.
            Step::Unclear(_) => Vec::new(),
            Step::Do(act, target) => line(self.act(*act, target)),
            Step::Wait(time) => line(format!("await {}(\"{}\");", self.library("delayAsync"), time.in_code())),
            Step::Until { of, state, is, after } => {
                let of = self.thing(of);
                let until = self.library("untilAsync");
                line(match after.is_none() {
                    true => format!("await {until}(() => {}{of}.{state}());", if *is { "" } else { "!" }),
                    false => format!("await {until}({of}.{state}.{});", been(*is, *after)),
                })
            }
            Step::If(met, then, other) => {
                let met = self.condition(met, false);
                let mut inside = |steps: &[Step]| -> Vec<String> {
                    steps.iter().flat_map(|step| self.step(step, depth + 1)).collect()
                };
                let (then, other) = (inside(then), inside(other));
                if let ([one], []) = (&then[..], &other[..]) {
                    let one = one.trim_start();
                    if !one.starts_with("if ") && !one.starts_with("for ") {
                        return line(format!("if ({met}) {one}"));
                    }
                }
                let mut lines = line(format!("if ({met}) {{"));
                lines.extend(then);
                if !other.is_empty() {
                    lines.push(format!("{space}}} else {{"));
                    lines.extend(other);
                }
                lines.push(format!("{space}}}"));
                lines
            }
        }
    }

    fn act(&mut self, act: Act, target: &Target) -> String {
        if act == Act::Toggle && target.things.len() > 1 {
            return format!("{}({});", self.library("toggleAll"), self.group(target));
        }
        let call = match act {
            Act::TurnOn => "turnOn()".into(),
            Act::TurnOff => "turnOff()".into(),
            Act::Toggle => "toggle()".into(),
            Act::Dim(level) => format!("dimTo({}({level}))", self.library("percent")),
            Act::Whiten(white) => format!("whiteness.set({}({white}))", self.library("kelvin")),
            Act::Open => "open()".into(),
            Act::Close => "close()".into(),
            Act::Stop => "stop()".into(),
            Act::Move(to) => format!("position.set({}({to}))", self.library("percent")),
            Act::Lock => "lock()".into(),
        };
        self.each(target, |one| format!("{one}.{call};"))
    }

    /// `is_part` says that `&&` comes after it.
    fn condition(&mut self, condition: &Condition, is_part: bool) -> String {
        let mut each = |all: &[Condition], sign: &str| -> String {
            let one = |one: &Condition| match (one, sign) {
                (Condition::All(_), " || ") => format!("({})", self.condition(one, true)),
                _ => self.condition(one, true),
            };
            all.iter().map(one).collect::<Vec<_>>().join(sign)
        };
        match condition {
            Condition::Known(is) => is.to_string(),
            Condition::All(all) => each(all, " && "),
            Condition::Any(all) => {
                let any = each(all, " || ");
                if is_part { format!("({any})") } else { any }
            }
            Condition::Not(one) => format!("!({})", self.condition(one, false)),
            Condition::Is { of, state, is } => format!("{}{}.{state}()", if *is { "" } else { "!" }, self.thing(of)),
            Condition::Between(from, to) => format!("{}.isBetween(\"{from}\", \"{to}\")", self.library("time")),
            Condition::SunIsUp(is) => format!("{}.{}()", self.library("sun"), if *is { "isUp" } else { "isDown" }),
            Condition::On(days) => {
                let time = self.library("time");
                match &days[..] {
                    ["Saturday", "Sunday"] => format!("{time}.isWeekend()"),
                    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"] => format!("!{time}.isWeekend()"),
                    [day] => format!("{time}.weekday() === \"{day}\""),
                    days => {
                        let days = days.iter().map(|day| format!("\"{day}\"")).collect::<Vec<_>>().join(", ");
                        format!("[{days}].includes({time}.weekday())")
                    }
                }
            }
        }
    }
}

fn been(is: bool, time: Time) -> String {
    format!("hasBeen{}For(\"{}\")", if is { "True" } else { "False" }, time.in_code())
}
