//! The steps of a long job, which people see with ticks while the AI works. If the AI ends before all of them are done, see
//! [`crate::halfway`].

use hub_protocol::{
    ai::ConversationKind,
    plan::{PLAN, PlanStep, WorkPlan},
};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Failure, Job, Output, Work, read};
use crate::{
    books::{Body, Entry, Talk},
    show,
};

/// Nobody reads more.
const MOST: usize = 30;

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
pub struct PlanInput {
    /// All steps in a few words each, in the language of the person. Only for a new plan and when the steps change.
    #[serde(default)]
    steps: Vec<String>,
    /// The numbers of the steps that are done now.
    #[serde(default)]
    done: Vec<usize>,
}

pub struct Plan;

impl Job for Plan {
    type Input = PlanInput;
    const NAME: &'static str = PLAN;
    const ABOUT: &'static str = "Shows people the steps of a long job and how far you are. Make a plan first if there are three \
        steps or more and it takes longer than a minute. Mark a step as soon as it is done, together with your next call.";

    fn title(input: &Self::Input) -> String {
        match (input.steps.len(), &input.done[..]) {
            (0, [step]) => format!("Completing step {step}"),
            (0, _) => "Completing steps".into(),
            (1, _) => "Making a plan with 1 step".into(),
            (steps, _) => format!("Making a plan with {steps} steps"),
        }
    }

    /// The app of somebody else shows what it does by itself. What only looks for something or tidies up is short.
    fn is_offered(talk: &Talk) -> bool {
        let is_work =
            matches!(talk.shown.kind, ConversationKind::Chat | ConversationKind::Task | ConversationKind::Helper);
        is_work && !talk.shown.id.is_nil()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let path = work.account.books.path(work.talk.head).await?;
        Ok(after(&path, &input)?.to_string().into())
    }
}

/// How the plan stands in a conversation. What a helper is asked to do is a job of its own, and it may know the plan of the
/// one that it helps.
pub fn plan_of(path: &[Entry]) -> Option<WorkPlan> {
    let begins = |entry: &&Entry| matches!(&entry.body, Body::Notice { text, .. } if show::is_for_a_helper(text));
    path.iter().rev().take_while(|entry| !begins(entry)).find_map(|entry| match &entry.body {
        Body::Result { name, output, failed: false, .. } if name == PLAN => WorkPlan::read(output),
        _ => None,
    })
}

/// The plan after a call at the end of the conversation. Several calls of one answer run at the same time, so each of them
/// also does what those before it do.
fn after(path: &[Entry], input: &PlanInput) -> Result<WorkPlan, Failure> {
    let mut plan = plan_of(path).unwrap_or_default();
    if let Some(Body::Ai { reply, .. }) = path.last().map(|entry| &entry.body) {
        let calls = reply.calls().filter(|call| call.name == PLAN);
        let earlier = calls.filter_map(|call| read::<Plan>(&call.input).ok()).take_while(|earlier| earlier != input);
        for earlier in earlier {
            plan = change(&plan, &earlier).unwrap_or(plan);
        }
    }
    change(&plan, input)
}

fn change(plan: &WorkPlan, input: &PlanInput) -> Result<WorkPlan, Failure> {
    let texts = input.steps.iter().map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "));
    let texts: Vec<_> = texts.filter(|text| !text.is_empty()).collect();
    if texts.len() > MOST {
        return Err(Failure(format!("A plan has at most {MOST} steps. Put some of them together")));
    }
    let was_done = |text: &String| plan.steps.iter().any(|step| step.is_done && step.text == *text);
    let mut plan = match texts.is_empty() {
        true => plan.clone(),
        false => {
            WorkPlan { steps: texts.into_iter().map(|text| PlanStep { is_done: was_done(&text), text }).collect() }
        }
    };
    let count = plan.steps.len();
    if count == 0 {
        return Err(Failure("There is no plan yet. Pass its `steps` first".into()));
    }
    for number in &input.done {
        if !(1..=count).contains(number) {
            return Err(Failure(format!("There is no step {number}. The plan has {count}:\n{plan}")));
        }
        plan.steps[number - 1].is_done = true;
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(steps: &[&str], done: &[usize]) -> PlanInput {
        PlanInput { steps: steps.iter().map(|text| text.to_string()).collect(), done: done.to_vec() }
    }

    #[test]
    fn a_plan_changes_with_each_call() {
        let empty = WorkPlan::default();
        assert!(change(&empty, &input(&[], &[1])).unwrap_err().0.contains("no plan yet"));
        let plan = change(&empty, &input(&["Read the\noffers", " ", "Compare them", "Write to all"], &[])).unwrap();
        assert_eq!(plan.to_string(), "1. [ ] Read the offers\n2. [ ] Compare them\n3. [ ] Write to all");
        let plan = change(&plan, &input(&[], &[1, 2])).unwrap();
        assert_eq!((plan.done(), plan.now().unwrap().0), (2, 2));
        assert!(change(&plan, &input(&[], &[4])).unwrap_err().0.contains("no step 4"));
        assert!(change(&plan, &input(&[], &[0])).is_err());
        // What was done stays done when the rest changes.
        let plan =
            change(&plan, &input(&["Read the offers", "Compare them", "Ask Anna", "Write to one"], &[])).unwrap();
        assert_eq!((plan.done(), plan.steps.len()), (2, 4));
        assert!(!plan.is_done() && change(&plan, &input(&[], &[3, 4])).unwrap().is_done());
    }
}
