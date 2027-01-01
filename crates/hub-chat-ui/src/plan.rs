//! The steps of a long job, with a tick at each one that is done. They stand above the field where people write for as long
//! as the assistant works on them.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, ScrollHandle, SharedString, div, px};
use hub_client::protocol::plan::{PlanStep, WorkPlan};
use hub_ui::{ActiveStyle, AssistantIcon, Icon, Reachable, Scrolls, StyledText, high, smooth};

use crate::{composer::WIDEST, page::Page};

const NAME: &str = "Plan";

/// More than this many steps scroll.
const MOST: f32 = 5.;
const LINE: f32 = 28.;

/// How somebody looks at it.
#[derive(Default)]
pub(crate) struct PlanView {
    is_folded: bool,
    scroll: ScrollHandle,
    /// The step that the list has scrolled to.
    at: Option<usize>,
}

impl Page {
    /// The plan for as long as the assistant is at it. `is_awaited` is whether it waits for a helper or a program.
    pub(crate) fn plan_now(&mut self, is_awaited: bool, cx: &mut Context<Self>) -> Option<Div> {
        let shows = self.shows()?;
        let plan = shows.plan.clone().filter(|_| shows.is_working || shows.asks || is_awaited)?;
        let style = cx.style();
        let c = &style.colors;
        let is_folded = self.plan.is_folded;
        let now = plan.now().map(|(at, _)| at);
        if self.plan.at != now {
            self.plan.at = now;
            self.plan.scroll.scroll_to_item(now.unwrap_or(plan.steps.len() - 1));
        }
        let mut words = vec![format!("{} of {} done", plan.done(), plan.steps.len())];
        words.extend(plan.now().filter(|_| is_folded).map(|(_, step)| step.text.clone()));
        let head = div()
            .id("fold-plan")
            .role(Role::Button)
            .aria_label(NAME)
            .aria_expanded(!is_folded)
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .h(high(32.))
            .px(px(14.))
            .rounded(px(12.))
            .hover(|this| this.bg(c.subtle_hover))
            .reachable(cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.plan.is_folded = !is_folded;
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(div().flex_none().text_strong(&style).child(NAME))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_caption(&style)
                            .text_color(c.text_tertiary)
                            .child(SharedString::from(words.join(" · "))),
                    ),
            )
            .child(
                if is_folded { Icon::ChevronUp } else { Icon::ChevronDown }.size(px(14.)).text_color(c.text_tertiary),
            );
        let list = (!is_folded).then(|| self.steps(&plan, now, cx));
        Some(
            div()
                .w_full()
                .max_w(px(WIDEST))
                .mx_auto()
                .flex()
                .flex_col()
                .pb(px(8.))
                .child(head)
                .child(smooth("plan-steps").children(list)),
        )
    }

    fn steps(&self, plan: &WorkPlan, now: Option<usize>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lines: Vec<_> =
            plan.steps.iter().enumerate().map(|(at, step)| line(at, step, now == Some(at), cx)).collect();
        div()
            .id("plan")
            .role(Role::List)
            .w_full()
            .max_h(high(LINE * MOST + LINE / 2.))
            .flex()
            .flex_col()
            .scrolls()
            .track_scroll(&self.plan.scroll)
            .children(lines)
    }
}

fn line(at: usize, step: &PlanStep, is_now: bool, cx: &mut Context<Page>) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let front = match step.is_done {
        true => Icon::Check.size(px(14.)).text_color(c.text_tertiary).into_any_element(),
        false if is_now => AssistantIcon::new(("plan-step", at as u64), px(14.)).working(true).into_any_element(),
        false => div().size(px(10.)).rounded_full().border_1().border_color(c.text_tertiary).into_any_element(),
    };
    let state = if step.is_done {
        "Done"
    } else if is_now {
        "In progress"
    } else {
        "Not started"
    };
    div()
        .id(("step", at))
        .role(Role::ListItem)
        .aria_label(format!("{}, {state}", step.text))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(12.))
        .w_full()
        .min_h(high(LINE))
        .px(px(14.))
        .child(div().flex_none().w(px(16.)).flex().justify_center().child(front))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_body(&style)
                .when(!is_now, |this| this.text_color(if step.is_done { c.text_tertiary } else { c.text_secondary }))
                .child(SharedString::from(step.text.clone())),
        )
}
