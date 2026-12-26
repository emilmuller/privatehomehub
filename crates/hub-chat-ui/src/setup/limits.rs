//! What the AI may cost, and how much it may do when nobody asked.

use gpui_kit::prelude::*;
use gpui_kit::{Context, ElementId, div, px};
use hub_client::protocol::ai::AiSettings;
use hub_ui::{ActiveStyle, Avatar, Card, Choice, Picked, StyledText, row};
use hub_views::models::costs::{ALLOWANCES, LIMITS, costs, what_for};

use super::{Place, Setup, heading};

impl Setup {
    /// What it has cost, and how much it may. Nothing to see when all models run at home.
    pub(super) fn limit(&self, settings: &AiSettings, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        if !settings.providers.iter().any(costs) {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let is_own = self.place == Place::Own;
        let spending = match is_own {
            true => self.mine.ready().map(|mine| &mine.own),
            false => self.spending.ready(),
        };
        let spent = spending.map_or(0., |spending| spending.dollars);
        let limit = settings.monthly_dollars;
        let part = limit.filter(|limit| *limit > 0).map(|limit| (spent / f64::from(limit)).clamp(0., 1.) as f32);
        let is_low = part.is_some_and(|part| part > 0.8);
        let words = match limit {
            _ if spent >= limit.map_or(f64::MAX, f64::from) => {
                "You've reached the limit. Raise it to keep using these models this month."
            }
            Some(_) if is_own => "Your own models are paused when you reach the limit, until next month.",
            None if is_own => "No monthly limit is set.",
            Some(_) => "Total for everyone at home. AI is paused when you reach the limit, until next month.",
            None => "Total for everyone at home. No monthly limit is set.",
        };
        let choice = self.limit_choice("limit", limit, |settings, limit| settings.monthly_dollars = limit, cx);
        let bar = part.map(|part| {
            div().h(px(6.)).w_full().rounded_full().bg(c.control).child(
                div().h_full().w(gpui_kit::relative(part.max(0.02))).rounded_full().bg(if is_low {
                    c.waiting_text
                } else {
                    c.accent
                }),
            )
        });
        let card = Card::new().child(
            div()
                .flex()
                .items_center()
                .gap(px(24.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.))
                        .child(div().text_strong(&style).child(format!("About ${spent:.2} this month")))
                        .children(bar)
                        .child(div().text_caption(&style).child(words))
                        .children(
                            spending
                                .and_then(what_for)
                                .map(|words| div().text_caption(&style).text_color(c.text_secondary).child(words)),
                        ),
                )
                .child(choice),
        );
        Some(card)
    }

    fn limit_choice(
        &self,
        id: impl Into<ElementId>,
        limit: Option<u32>,
        change: impl Fn(&mut AiSettings, Option<u32>) + 'static,
        cx: &Context<Self>,
    ) -> Choice {
        // A limit from elsewhere, such as a file, that is not one of the usual ones.
        let mut limits = LIMITS.to_vec();
        if !limits.contains(&limit) {
            limits.insert(0, limit);
        }
        let selected = limits.iter().position(|other| *other == limit);
        let names = limits.iter().map(|limit| match limit {
            Some(dollars) => format!("${dollars} a month").into(),
            None => "No limit".into(),
        });
        let this = cx.weak_entity();
        Choice::new(id, names.collect(), selected).width(px(190.)).on_pick(move |index, _, cx| {
            let limit = limits[index];
            let _ = this.update(cx, |this, cx| this.change(|settings| change(settings, limit), cx));
        })
    }

    /// What each of them may cost the home. Not for somebody who lives alone.
    pub(super) fn people_limits(&self, settings: &AiSettings, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let people: Vec<_> = self.people.ready()?.iter().filter(|person| person.account.is_some()).collect();
        if people.len() < 2 || !settings.providers.iter().any(costs) {
            return None;
        }
        let spending = self.spending.ready();
        let rows = people.into_iter().enumerate().map(|(index, summary)| {
            let person = summary.person.id;
            let spent = spending.and_then(|spending| spending.people.get(&person)).copied().unwrap_or_default();
            let limit = settings.people_dollars.get(&person).copied();
            let words = match limit {
                Some(limit) if spent >= f64::from(limit) => format!("${spent:.2} this month. Limit reached"),
                _ => format!("${spent:.2} this month"),
            };
            let change = move |settings: &mut AiSettings, limit: Option<u32>| match limit {
                Some(limit) => drop(settings.people_dollars.insert(person, limit)),
                None => drop(settings.people_dollars.remove(&person)),
            };
            let choice = self.limit_choice(("limit-of", index), limit, change, cx);
            let front = Avatar::new(summary.person.name.clone()).of(person).size(px(28.));
            row(front, summary.person.name.clone(), words, vec![choice.into_any_element()], index == 0, cx)
        });
        let words = "How much each person can spend. Models they add themselves don't count.";
        let rows: Vec<_> = rows.collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(heading("Limit per person", words, cx))
                .child(Card::new().flush().children(rows)),
        )
    }

    pub(super) fn allowance(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let now = settings.daily_tokens.unwrap_or_default();
        let selected = ALLOWANCES.iter().rposition(|(tokens, ..)| *tokens <= now);
        let this = cx.weak_entity();
        Card::new().child(
            div()
                .flex()
                .items_center()
                .gap(px(24.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(div().text_strong(&style).child("Background usage"))
                        .child(
                            div()
                                .text_caption(&style)
                                .child("Daily limit per person for tasks and suggestions. Chatting doesn't count."),
                        ),
                )
                .child(
                    Choice::new(
                        "allowance",
                        ALLOWANCES.map(|(_, name, about)| Picked::from(name).note(about)).into(),
                        selected,
                    )
                    .width(px(190.))
                    .on_pick(move |index, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.change(|settings| settings.daily_tokens = Some(ALLOWANCES[index].0), cx);
                        });
                    }),
                ),
        )
    }
}
