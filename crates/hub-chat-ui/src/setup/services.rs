//! The services and computers that the models run on: their addresses, their keys, and how they are.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, Context, div, px};
use hub_app::{Account, online, words::capital};
use hub_client::protocol::ai::{AiProvider, AiSettings};
use hub_ui::{ActiveStyle, Button, Card, Icon, Picked, in_order, menu, row};

use super::{Place, Setup, heading, models::in_words};
use crate::offers;

impl Setup {
    pub(super) fn services(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let rows = settings.providers.iter().enumerate().map(|(index, provider)| {
            let trouble = self.troubles.iter().find(|trouble| trouble.provider.as_ref() == Some(&provider.name));
            let place = match &provider.address {
                Some(address) => address.clone(),
                None => "Default address".into(),
            };
            let key = if provider.has_key { "API key saved" } else { "no API key" };
            let about = match trouble {
                Some(trouble) => format!("{}: {}", capital(in_words(trouble.why)), trouble.message),
                None => format!("{place}, {key}"),
            };
            let icon = match trouble {
                Some(_) => Icon::Warning,
                None if runs_at_home(provider) => Icon::Home,
                _ => Icon::Cloud,
            };
            let front =
                div().flex().items_center().justify_center().size(px(26.)).child(
                    icon.size(px(18.)).text_color(if trouble.is_some() { c.waiting_text } else { c.accent_text }),
                );
            let ask_again = trouble.is_some().then(|| {
                Button::new(("ask-again", index), "Try again")
                    .on_click(cx.listener(|this, _, _, cx| this.ask_again(cx)))
                    .into_any_element()
            });
            let options = [
                Picked::from("Add another model").icon(Icon::Add),
                Picked::from(if provider.address.is_some() { "Change URL or API key" } else { "Change API key" })
                    .icon(Icon::Key),
                Picked::from("Remove").icon(Icon::Delete).divided(),
            ];
            let (this, chosen) = (cx.weak_entity(), provider.clone());
            let more = menu(
                ("service", index),
                Button::icon_only(("service", index), Icon::More, format!("More options for {}", provider.name)),
                Anchor::TopRight,
                options.into(),
                move |picked, window, cx| {
                    let provider = chosen.clone();
                    let _ = this.update(cx, |this, cx| match picked {
                        0 => this.add_model(provider, window, cx),
                        1 => this.renew(provider, window, cx),
                        _ => this.change(|settings| remove(settings, &provider), cx),
                    });
                },
            );
            let actions = ask_again.into_iter().chain([more.into_any_element()]).collect();
            (provider.name.clone(), row(front, provider.name.clone(), about, actions, index == 0, cx))
        });
        let rows: Vec<_> = rows.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .when(self.place == Place::Page, |all| {
                all.child(heading("Providers", "The services and computers that run your models.", cx))
            })
            .child(Card::new().flush().child(in_order("providers", px(0.), rows)))
    }

    /// Somebody has paid, or something runs again.
    fn ask_again(&mut self, cx: &mut Context<Self>) {
        self.troubles.clear();
        if self.place == Place::Own {
            // The hub asks again as soon as they are saved.
            return self.change(|_| (), cx);
        }
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.forget_troubles().await });
        cx.spawn(async move |this, cx| {
            let _ = answer.await;
            let _ = this.update(cx, |this, cx| this.look_after(cx));
        })
        .detach();
        cx.notify();
    }
}

/// Nothing outside of the home can be reached without encryption.
pub(super) fn runs_at_home(provider: &AiProvider) -> bool {
    provider.address.as_ref().is_some_and(|address| address.starts_with("http://"))
}

fn remove(settings: &mut AiSettings, provider: &AiProvider) {
    let names: Vec<_> = settings
        .models
        .iter()
        .filter(|model| model.provider == provider.name)
        .map(|model| model.name.clone())
        .collect();
    names.iter().for_each(|name| offers::remove(settings, name));
    settings.providers.retain(|other| other.name != provider.name);
}
