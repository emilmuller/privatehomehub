//! The models that somebody brings for themselves, with an account that they pay for or a computer of their own.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use hub_app::Loaded;
use hub_client::protocol::ai::AiSettings;
use hub_ui::{ActiveStyle, Button, Card, Icon, StyledText, heading, row};

use super::{Setup, WHAT_A_PROVIDER_GETS, source::Source};
use crate::made::price;

/// What it is called wherever something leads there.
pub const OWN_MODELS: &str = "Your own models";
/// The name of a provider that somebody added without a name, by its address at home.
pub const OWN_COMPUTER: &str = "Your own computer";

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
                .child(div().h(px(10.)))
                .child(heading("Add a model", "From a provider or your own computer.", cx)),
        };
        let style = cx.style();
        let gets = div().text_caption(&style).text_color(style.colors.text_secondary).child(WHAT_A_PROVIDER_GETS);
        body.child(self.own_sources(cx)).child(gets).children(self.paid_by_the_home(settings, cx)).into_any_element()
    }

    /// The same places as for the home, but as a list, because most people never need one of their own.
    fn own_sources(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let c = &cx.style().colors;
        let plans = self.plans(cx);
        let before = plans.len();
        let rows = Source::ALL.into_iter().enumerate().map(|(index, source)| {
            let connect = Button::new(("own-source", index), "Connect")
                .on_click(cx.listener(move |this, _, window, cx| this.add(source, window, cx)));
            let icon = source.icon().size(px(20.)).text_color(c.accent_text);
            row(icon, source.name(), source.about(), vec![connect.into_any_element()], before + index == 0, cx)
        });
        Card::new().flush().children(plans).children(rows)
    }

    /// People see what the owner sees about them.
    fn paid_by_the_home(&self, own: &AiSettings, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let mine = self.mine.ready().filter(|mine| mine.home >= 0.01 || mine.limit.is_some())?;
        let spent = format!("About {} this month", price(mine.home));
        let words = match mine.limit {
            Some(limit) if mine.home >= f64::from(limit) && own.models.is_empty() => {
                format!("{spent}. You've reached your limit of ${limit}. Add your own model to keep using AI.")
            }
            Some(limit) => format!("{spent}. Your limit is ${limit} a month."),
            None => format!("{spent}. An administrator can see this amount."),
        };
        let icon = Icon::Home.size(px(20.)).text_color(cx.style().colors.accent_text);
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .pt(px(10.))
                .child(heading("Usage", "The home's models, used for your requests.", cx))
                .child(Card::new().flush().child(row(icon, "Paid by your home", words, vec![], true, cx))),
        )
    }
}
