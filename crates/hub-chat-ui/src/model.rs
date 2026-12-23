//! Which model answers this person, and whether it runs at home. A click changes it, for every conversation at once.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Window, div};
use hub_app::{Account, failure, go_to_and, online};
use hub_client::protocol::{Role, ai::AiChoice};
use hub_ui::{Button, Icon, Kind, Picked, menu};

use crate::{ASSISTANT, page::Assistant};

/// Small and quiet, for the top of any place where people talk to the assistant.
pub struct ModelInUse {
    trouble: Option<String>,
}

impl ModelInUse {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let listening = Assistant::listening(cx);
        cx.observe(&listening, |_, _, cx| cx.notify()).detach();
        Self { trouble: None }
    }

    fn choose(&mut self, name: String, cx: &mut Context<Self>) {
        self.trouble = None;
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.choose_model(Some(name)).await });
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx).to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

fn place(choice: &AiChoice) -> (Icon, String) {
    if choice.at_home {
        (Icon::Home, "Runs at home".into())
    } else {
        (Icon::Cloud, format!("Runs outside your home ({})", choice.provider))
    }
}

impl Render for ModelInUse {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listening = Assistant::listening(cx);
        let status = listening.read(cx).status();
        let choice =
            status.and_then(|status| status.models.iter().find(|one| Some(&one.name) == status.model.as_ref()));
        let (Some(status), Some(now)) = (status, choice) else { return div().into_any_element() };
        let (icon, _) = place(now);
        let mut options: Vec<Picked> = status
            .models
            .iter()
            .map(|choice| {
                let picked = Picked::from(choice.name.clone()).note(place(choice).1);
                if choice.name == now.name { picked.icon(Icon::Check) } else { picked.icon(place(choice).0) }
            })
            .collect();
        if cx.global::<Account>().me.role == Role::Owner {
            options.push(Picked::from("Choose others").icon(Icon::Chip).divided());
        }
        let names: Vec<String> = status.models.iter().map(|choice| choice.name.clone()).collect();
        let trigger = Button::new("model", now.name.clone()).icon(icon).kind(Kind::Subtle).opens_menu();
        let trigger = match &self.trouble {
            Some(trouble) => trigger.hint(trouble.clone()),
            None => trigger,
        };
        let this = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| match names.get(index) {
            Some(name) => {
                let _ = this.update(cx, |this, cx| this.choose(name.clone(), cx));
            }
            None => choose_others(cx),
        };
        menu("models", trigger, Anchor::TopRight, options, pick).into_any_element()
    }
}

fn choose_others(cx: &mut App) {
    go_to_and(
        ASSISTANT.id,
        |window, cx| Assistant::of(window, cx).update(cx, |assistant, cx| assistant.set_up(window, cx)),
        cx,
    );
}
