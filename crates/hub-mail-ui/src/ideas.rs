//! Replies that would fit, for somebody who only wants to choose one.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Role, SharedString, Window, div, px};
use hub_calendar_ui::day;
use hub_client::protocol::{calendar::When, mail::ReplyIdea};
use hub_ui::{ActiveStyle, Button, Icon, Reachable, StyledText, region};
use jiff::{ZonedDateTime, civil::Date};

type OnIdea = Rc<dyn Fn(&ReplyIdea, &mut Window, &mut App)>;

fn event_day(idea: &ReplyIdea) -> Option<Date> {
    Some(idea.event.as_ref()?.when.start().date())
}

fn clash_said(clash: &str) -> String {
    format!("You have “{clash}” at that time")
}

/// Whether these are times to choose from, and not different things to say.
fn are_times(ideas: &[ReplyIdea]) -> bool {
    ideas.len() > 1 && ideas.iter().all(|idea| idea.event.is_some())
}

/// A button for each, or times next to each other if that is what they differ in. `id` is another one for every conversation.
pub fn ideas(
    id: &str,
    ideas: &[ReplyIdea],
    pick: impl Fn(&ReplyIdea, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let pick: OnIdea = Rc::new(pick);
    if are_times(ideas) { times(id, ideas, &pick, cx) } else { replies(id, ideas, &pick) }
}

fn replies(id: &str, ideas: &[ReplyIdea], pick: &OnIdea) -> AnyElement {
    let buttons = ideas.iter().enumerate().map(|(index, idea)| {
        let button = Button::new(SharedString::from(format!("{id}-idea-{index}")), idea.label.clone());
        let button = match (&idea.clash, &idea.event) {
            (Some(clash), _) => button.icon(Icon::Warning).hint(format!("Overlaps with “{clash}”")),
            (None, Some(_)) => button.icon(Icon::Calendar),
            (None, None) => button,
        };
        let (pick, idea) = (pick.clone(), idea.clone());
        button.on_click(move |_, window, cx| pick(&idea, window, cx))
    });
    div().flex().flex_wrap().gap(px(8.)).children(buttons.collect::<Vec<_>>()).into_any_element()
}

/// Times stand next to each other like on a plan, with what else there is then.
fn times(id: &str, ideas: &[ReplyIdea], pick: &OnIdea, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let today = ZonedDateTime::now().date();
    let first = ideas.first().and_then(event_day);
    let same_day = first.filter(|_| ideas.iter().all(|idea| event_day(idea) == first));
    let tiles = ideas.iter().enumerate().filter_map(|(index, idea)| {
        let when = &idea.event.as_ref()?.when;
        let that_day = when.start().date();
        let (title, more) = match when {
            When::Days { .. } => (day(that_day, today), None),
            When::Times { start, .. } => {
                let more = same_day.is_none().then(|| that_day.strftime("%a %-d %b").to_string());
                (region().time(start.time()), more)
            }
        };
        let (mark, state, color) = match &idea.clash {
            Some(clash) => (Icon::Warning, clash.clone(), c.waiting_text),
            None => (Icon::Check, "You're free".to_owned(), c.text_secondary),
        };
        let (pick, idea) = (pick.clone(), idea.clone());
        let clash = idea.clash.as_deref().map(clash_said);
        let tile = div()
            .id(SharedString::from(format!("{id}-time-{index}")))
            .role(Role::Button)
            .aria_label(format!("{title}, {state}"))
            .flex()
            .flex_col()
            .gap(px(1.))
            .min_w(px(112.))
            .max_w(px(190.))
            .px(px(14.))
            .py(px(9.))
            .rounded(px(12.))
            .bg(c.control)
            .border_1()
            .border_color(c.control_border)
            .hover(|this| this.bg(c.control_hover))
            .active(|this| this.bg(c.control_pressed))
            .reachable(cx)
            .on_click(move |_, window, cx| pick(&idea, window, cx))
            .children(more.map(|more| div().text_caption(&style).child(more)))
            .child(div().text_subtitle(&style).child(title))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_caption(&style)
                    .text_color(color)
                    .child(mark.size(px(12.)).flex_none())
                    .child(div().min_w_0().truncate().child(state)),
            )
            .when_some(clash, |this, clash| {
                this.tooltip(move |window, cx| Tooltip::new(clash.clone()).build(window, cx))
            });
        Some(tile)
    });
    let tiles: Vec<_> = tiles.collect();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .children(
            same_day
                .map(|that_day| div().text_caption(&style).text_color(c.text_secondary).child(day(that_day, today))),
        )
        .child(div().flex().flex_wrap().gap(px(8.)).children(tiles))
        .into_any_element()
}
