//! The services and computers that the models run on: their addresses, their keys, and how they are.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, Context, Window, div, px};
use hub_accounts_ui::service_tile;
use hub_app::{Account, AskHub, words::capital};
use hub_client::protocol::ai::{Absence, AiProvider, AiSettings};
use hub_ui::{ActiveStyle, Button, Card, Icon, Picked, Sure, in_order, menu, row, section};
use hub_views::models::{
    self,
    sources::{is_at_home, runs_at_home},
    troubles::in_words,
};

use super::{Place, Setup};

/// What can be done with one of them.
enum Do {
    Add,
    Open(String),
    SignIn,
    Renew,
    PassOn,
    Remove,
}

impl Setup {
    pub(super) fn services(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let rows = settings.providers.iter().enumerate().map(|(index, provider)| {
            let trouble = self.troubles.iter().find(|trouble| trouble.provider.as_ref() == Some(&provider.name));
            let account = provider.account.as_ref();
            let place = match &provider.address {
                Some(address) => address.clone(),
                None => "Default address".into(),
            };
            let key = if provider.has_key { "API key saved" } else { "no API key" };
            let about = match (trouble, account) {
                (Some(trouble), _) if trouble.message.is_empty() => format!("{}.", capital(in_words(trouble.why))),
                (Some(trouble), _) => format!("{}: {}", capital(in_words(trouble.why)), trouble.message),
                (None, Some(account)) => format!("Signed in as {}", account.username),
                (None, None) if provider.passes_on => format!("{place}, {key}. Sends requests to the internet."),
                (None, None) => format!("{place}, {key}"),
            };
            let icon = match trouble {
                Some(_) => Icon::Warning,
                None if runs_at_home(provider) => Icon::Home,
                _ => Icon::Cloud,
            };
            let icon = icon.size(px(18.)).text_color(if trouble.is_some() { c.waiting_text } else { c.text_secondary });
            let front = match self.service_of(provider).filter(|_| trouble.is_none()) {
                Some(service) => service_tile(service, px(20.), cx).into_any_element(),
                None => icon.into_any_element(),
            };
            let front = div().flex().items_center().justify_center().size(px(26.)).child(front);
            let is_locked_out = trouble.is_some_and(|trouble| trouble.why == Absence::SignedOut);
            let ask_again = trouble.is_some().then(|| match is_locked_out {
                true => {
                    let provider = provider.clone();
                    Button::new(("sign-in", index), "Sign in again")
                        .on_click(cx.listener(move |this, _, window, cx| this.sign_in_again(&provider, window, cx)))
                }
                false => Button::new(("ask-again", index), "Try again")
                    .on_click(cx.listener(|this, _, _, cx| this.ask_again(cx))),
            });
            let ask_again = ask_again.map(Button::into_any_element);
            let usage = self.service_of(provider).and_then(|service| service.usage.clone());
            let options = [
                Some((Do::Add, "Add another model", Icon::Add)),
                usage.map(|page| (Do::Open(page), "Manage usage", Icon::Globe)),
                Some(match account {
                    Some(_) => (Do::SignIn, "Sign in again", Icon::Key),
                    None if provider.address.is_some() => (Do::Renew, "Change URL or API key", Icon::Key),
                    None => (Do::Renew, "Change API key", Icon::Key),
                }),
                is_at_home(provider).then_some((Do::PassOn, "Sends requests to the internet", Icon::Cloud)),
                Some((Do::Remove, if account.is_some() { "Sign out" } else { "Remove" }, Icon::Delete)),
            ];
            let passes_on = provider.passes_on;
            let (acts, options): (Vec<_>, Vec<_>) = options
                .into_iter()
                .flatten()
                .map(|(act, name, icon)| {
                    let option = Picked::from(name).icon(icon);
                    let option = match act {
                        Do::Remove => option.divided(),
                        Do::PassOn => {
                            option.note("For example LiteLLM with models of a cloud service").chosen(passes_on)
                        }
                        _ => option,
                    };
                    (act, option)
                })
                .unzip();
            let (this, chosen) = (cx.weak_entity(), provider.clone());
            let more = menu(
                ("service", index),
                Button::icon_only(("service", index), Icon::More, format!("More options for {}", provider.name)),
                Anchor::TopRight,
                options,
                move |picked, window, cx| {
                    let provider = chosen.clone();
                    let _ = this.update(cx, |this, cx| match &acts[picked] {
                        Do::Add => this.add_model(provider, window, cx),
                        Do::Open(page) => cx.open_url(page),
                        Do::SignIn => this.sign_in_again(&provider, window, cx),
                        Do::Renew => this.renew(provider, window, cx),
                        Do::PassOn => this.change(|settings| pass_on(settings, &provider), cx),
                        Do::Remove => Self::ask_to_remove(provider, window, cx),
                    });
                },
            );
            let actions = ask_again.into_iter().chain([more.into_any_element()]).collect();
            (provider.name.clone(), row(front, provider.name.clone(), about, actions, index == 0, cx))
        });
        let rows: Vec<_> = rows.collect();
        let part = match self.place == Place::Page {
            true => section("Providers", "The services and computers that run your models.", cx),
            false => div(),
        };
        part.child(Card::new().flush().child(in_order("providers", px(0.), rows)))
    }

    fn ask_to_remove(provider: AiProvider, window: &mut Window, cx: &mut Context<Self>) {
        let is_account = provider.account.is_some();
        let title = if is_account { "Sign out of" } else { "Remove" };
        let title = format!("{title} {}?", provider.name);
        let words = "Its models are removed too. Everything that uses them switches to the default model.";
        let then = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            this.change(|settings| remove(settings, &provider), cx);
        };
        let act = if is_account { "Sign out" } else { "Remove" };
        Sure::lose(title, words, act, Sure::then(then, window, cx), window, cx);
    }

    /// Somebody has paid, or something runs again.
    fn ask_again(&mut self, cx: &mut Context<Self>) {
        self.troubles.clear();
        if self.place == Place::Own {
            // The hub asks again as soon as they are saved.
            return self.change(|_| (), cx);
        }
        let ai = Account::session(cx).ai();
        cx.ask(async move { ai.forget_troubles().await }, |this, _, cx| this.look_after(cx)).detach();
        cx.notify();
    }
}

/// Says of a program at home that it passes everything on to a service outside, or takes that back.
fn pass_on(settings: &mut AiSettings, provider: &AiProvider) {
    let same = settings.providers.iter_mut().filter(|other| other.name == provider.name);
    same.for_each(|other| other.passes_on = !provider.passes_on);
}

fn remove(settings: &mut AiSettings, provider: &AiProvider) {
    let names: Vec<_> = settings
        .models
        .iter()
        .filter(|model| model.provider == provider.name)
        .map(|model| model.name.clone())
        .collect();
    names.iter().for_each(|name| models::remove(settings, name));
    settings.providers.retain(|other| other.name != provider.name);
}
