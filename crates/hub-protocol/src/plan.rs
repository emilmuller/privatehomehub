//! What the AI is going to do in a long job, and how far it is.
//!
//! It is kept nowhere else than in the conversation. Each call of the tool ends with the whole plan as it is then, which the
//! AI reads and the apps show, so the last one of these results is the plan.

use std::fmt;

/// The tool that makes and changes it.
pub const PLAN: &str = "plan";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkPlan {
    pub steps: Vec<PlanStep>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanStep {
    pub text: String,
    pub is_done: bool,
}

impl WorkPlan {
    /// The plan in the result of a call. `None` if it is something else.
    pub fn read(text: &str) -> Option<Self> {
        let step = |line: &str| {
            let (number, rest) = line.split_once(". [")?;
            number.parse::<usize>().ok()?;
            let (mark, text) = rest.split_once("] ")?;
            Some(PlanStep { text: text.to_owned(), is_done: mark == "x" })
        };
        let steps: Vec<_> = text.lines().map(step).collect::<Option<_>>()?;
        (!steps.is_empty()).then_some(Self { steps })
    }

    pub fn done(&self) -> usize {
        self.steps.iter().filter(|step| step.is_done).count()
    }

    pub fn is_done(&self) -> bool {
        self.done() == self.steps.len()
    }

    /// What the AI works on: the first step that is not done, with its place.
    pub fn now(&self) -> Option<(usize, &PlanStep)> {
        self.steps.iter().enumerate().find(|(_, step)| !step.is_done)
    }
}

/// As a list in Markdown, one step in each line.
impl fmt::Display for WorkPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, step) in self.steps.iter().enumerate() {
            let end = if at == 0 { "" } else { "\n" };
            let mark = if step.is_done { 'x' } else { ' ' };
            write!(f, "{end}{}. [{mark}] {}", at + 1, step.text)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_is_read_as_it_was_written() {
        let step = |text: &str, is_done| PlanStep { text: text.into(), is_done };
        let plan = WorkPlan { steps: vec![step("Read [all] offers. [x] ", true), step("Compare them", false)] };
        assert_eq!(WorkPlan::read(&plan.to_string()), Some(plan.clone()));
        assert_eq!((plan.done(), plan.now()), (1, Some((1, &plan.steps[1]))));
        for other in ["", "There is no plan yet", "1. Read them", "1. [x] Read them\nAnd then?"] {
            assert_eq!(WorkPlan::read(other), None, "{other}");
        }
    }
}
