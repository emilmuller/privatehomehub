//! The models that somebody brings for themselves, with an account that they pay for or a computer of their own.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use hub_app::{Loaded, words::dollars};
use hub_client::protocol::ai::AiSettings;
use hub_ui::{ActiveStyle, Card, Icon, heading, row, section};

use super::Setup;

/// What it is called wherever something leads there.
pub const OWN_MODELS: &str = hub_views::models::picker::OWN;

impl Setup {
    pub(super) fn as_own(&self, cx: &Context<Self>) -> AnyElement {
        let words = "Only your requests use them, and you pay the provider directly.";
        let body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .pt(px(10.))
            .child(heading(OWN_MODELS, words, cx))
            .child(self.trouble());
        let settings = self.settings.ready().filter(|_| !matches!(self.plans, Loaded::Loading));
        let Some(settings) = settings else { return body.child(self.waiting(cx)).into_any_element() };
        let has_some = !settings.models.is_empty();
        let body = match settings.providers.is_empty() {
            true => body,
            false => body
                .children(has_some.then(|| self.models(settings, cx)))
                .child(self.services(settings, cx))
                .children(self.limit(settings, cx))
                .child(heading("Add a model", "From a provider or your own computer.", cx).pt(px(12.))),
        };
        let sources = self.sources(self.plans(cx), cx);
        body.child(sources).children(self.paid_by_the_home(settings, cx)).into_any_element()
    }

    /// People see what the owner sees about them.
    fn paid_by_the_home(&self, own: &AiSettings, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let mine = self.mine.ready().filter(|mine| mine.home >= 0.01 || mine.limit.is_some())?;
        let spent = format!("About {} this month", dollars(mine.home));
        let words = match mine.limit {
            Some(limit) if mine.home >= f64::from(limit) && own.models.is_empty() => {
                format!("{spent}. You've reached your limit of ${limit}. Add your own model to keep using AI.")
            }
            Some(limit) => format!("{spent}. Your limit is ${limit} a month."),
            None => format!("{spent}. An administrator can see this amount."),
        };
        let icon = Icon::Home.size(px(20.)).text_color(cx.style().colors.accent_text);
        Some(section("Usage", "The home's models, used for your requests.", cx).child(Card::new().flush().child(row(
            icon,
            "Paid by your home",
            words,
            vec![],
            true,
            cx,
        ))))
    }
}
