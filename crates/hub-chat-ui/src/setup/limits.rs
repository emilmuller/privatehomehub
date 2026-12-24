//! What the AI may cost, and how much it may do when nobody asked.

use gpui_kit::prelude::*;
use gpui_kit::{Context, div, px};
use hub_client::protocol::ai::{AiProvider, AiSettings};
use hub_ui::{ActiveStyle, Card, Choice, StyledText};

use super::Setup;

/// How many tokens the AI may use for each person and day when nobody asked it to do something.
const ALLOWANCES: [(u64, &str); 4] =
    [(0, "Nothing"), (500_000, "A little"), (2_000_000, "A fair amount"), (10_000_000, "A lot")];

/// How many dollars the AI may cost in a month.
const LIMITS: [Option<u32>; 7] = [Some(5), Some(10), Some(20), Some(50), Some(100), Some(200), None];

impl Setup {
    /// What it has cost, and how much it may. Nothing to see when all models run at home.
    pub(super) fn limit(&self, settings: &AiSettings, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let costs = |provider: &AiProvider| provider.address.is_none() || provider.has_key;
        if !settings.providers.iter().any(costs) {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let spent = self.spending.ready().map_or(0., |spending| spending.dollars);
        let limit = settings.monthly_dollars;
        let part = limit.filter(|limit| *limit > 0).map(|limit| (spent / f64::from(limit)).clamp(0., 1.) as f32);
        let is_low = part.is_some_and(|part| part > 0.8);
        let words = match limit {
            _ if spent >= limit.map_or(f64::MAX, f64::from) => {
                "The limit is reached. The AI rests until next month, or until you raise it."
            }
            Some(_) => "For everybody at home together. When the limit is reached, the AI rests until next month.",
            None => "For everybody at home together. Without a limit, only your account with the provider stops it.",
        };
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
        let choice = Choice::new("limit", names.collect(), selected).width(px(190.)).on_pick(move |index, _, cx| {
            let limit = limits[index];
            let _ = this.update(cx, |this, cx| this.change(|settings| settings.monthly_dollars = limit, cx));
        });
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
                        .child(div().text_caption(&style).child(words)),
                )
                .child(choice),
        );
        Some(card)
    }

    pub(super) fn allowance(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let now = settings.daily_tokens.unwrap_or_default();
        let selected = ALLOWANCES.iter().rposition(|(tokens, _)| *tokens <= now);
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
                        .child(div().text_strong(&style).child("How much it may do on its own"))
                        .child(div().text_caption(&style).child(
                            "For each person and day, such as watching something for you. Talking to it does not \
                             count.",
                        )),
                )
                .child(
                    Choice::new("allowance", ALLOWANCES.map(|(_, name)| name.into()).into(), selected)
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
