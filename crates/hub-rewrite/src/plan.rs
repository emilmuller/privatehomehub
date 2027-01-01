//! What an automation is about, in the terms that fit here. A light that is on while somebody moves is one rule here, where
//! Home Assistant needs several triggers or a wait.

use crate::{
    home::Thing,
    steps::{Act, Condition, Event, Mode, Rule, Step, Target},
    time::Time,
};

pub enum Plan {
    WhileMoving(Box<WhileMoving>),
    Each(Vec<Rule>, Mode),
}

/// Something that is on while a sensor notices motion, and for a while after that.
pub struct WhileMoving {
    pub sensor: Thing,
    pub target: Target,
    pub acts: Vec<Act>,
    pub after: Time,
    pub only: Condition,
}

impl Plan {
    pub fn of(rules: Vec<Rule>, mode: Mode) -> Option<Self> {
        if let Some(moving) = WhileMoving::read(&rules, mode) {
            return Some(Self::WhileMoving(moving.into()));
        }
        // Each rule would wait for itself here, while it's one run there that the other trigger ends or is ignored for.
        let waits = rules.iter().any(|rule| has_waits(&rule.steps));
        (rules.len() == 1 || !waits || mode == Mode::Parallel).then_some(Self::Each(rules, mode))
    }
}

pub fn has_waits(steps: &[Step]) -> bool {
    steps.iter().any(|step| match step {
        Step::Wait(_) | Step::Until { .. } => true,
        Step::Do(..) | Step::Unclear(_) => false,
        Step::If(_, then, other) => has_waits(then) || has_waits(other),
    })
}

impl WhileMoving {
    fn read(rules: &[Rule], mode: Mode) -> Option<Self> {
        let moves = |rule: &Rule, wanted: bool| match &rule.when[..] {
            [Event::Becomes { of, state: "hasMotion", is, after }] if *is == wanted => Some((of.clone(), *after)),
            _ => None,
        };
        let (begins, ends) = match rules {
            [one] => (one, None),
            [one, two] if moves(one, true).is_some() => (one, Some(two)),
            [two, one] => (one, Some(two)),
            _ => return None,
        };
        let (sensor, Time::NONE) = moves(begins, true)? else { return None };
        let (only, steps) = condition(&begins.steps);
        if !only.is_about_time() {
            return None;
        }
        let (target, acts, rest) = turned_on(steps)?;
        let after = match ends {
            // All in one: it waits until nobody moves, or only for a while after the last motion.
            None => {
                if mode != Mode::Restart {
                    return None;
                }
                let (after, rest) = match rest {
                    [Step::Until { of, state: "hasMotion", is: false, after }, rest @ ..] if *of == sensor => {
                        (*after, rest)
                    }
                    [Step::Wait(_), ..] => (Time::NONE, rest),
                    _ => return None,
                };
                after.plus(turned_off(rest, target)?)
            }
            Some(ends) => {
                let (other, after) = moves(ends, false)?;
                let (also, steps) = condition(&ends.steps);
                let wait = turned_off(steps, target)?;
                let is_right = other == sensor && rest.is_empty() && (also == only || also == Condition::Known(true));
                if !is_right || !wait.is_none() && mode != Mode::Restart {
                    return None;
                }
                after.plus(wait)
            }
        };
        Some(Self { sensor, target: target.clone(), acts, after, only })
    }
}

fn condition(steps: &[Step]) -> (Condition, &[Step]) {
    match steps {
        [Step::If(only, then, other)] if other.is_empty() => (only.clone(), then),
        steps => (Condition::Known(true), steps),
    }
}

/// What the first steps turn on, how, and what comes after that.
fn turned_on(steps: &[Step]) -> Option<(&Target, Vec<Act>, &[Step])> {
    let Step::Do(_, target) = steps.first()? else { return None };
    let is_on = |step: &&Step| match step {
        Step::Do(Act::TurnOn | Act::Dim(_) | Act::Whiten(_), of) => of == target,
        _ => false,
    };
    let count = steps.iter().take_while(is_on).count();
    let acts: Vec<Act> =
        steps[..count].iter().filter_map(|step| if let Step::Do(act, _) = step { Some(*act) } else { None }).collect();
    (!acts.is_empty()).then(|| (target, acts, &steps[count..]))
}

/// How long it waits before it turns off the same, and does nothing else.
fn turned_off(steps: &[Step], target: &Target) -> Option<Time> {
    match steps {
        [Step::Do(Act::TurnOff, of)] if of == target => Some(Time::NONE),
        [Step::Wait(time), Step::Do(Act::TurnOff, of)] if of == target => Some(*time),
        _ => None,
    }
}
