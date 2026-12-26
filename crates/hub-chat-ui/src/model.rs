//! Which model answers this person, how hard it thinks, and whether it runs at home. A click changes it, for every
//! conversation at once.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Window, div};
use hub_app::{ASSISTANT_MAY, Account, failure, go_to, go_to_part, online, words::and};
use hub_client::{
    Error,
    protocol::ai::{AiChoice, AiEffort},
};
use hub_ui::{Button, Icon, Kind, Picked, Tools, menu};

use crate::{
    assistant::Assistant,
    made::{EFFORTS, effort_name},
    setup::{MODELS, OWN_COMPUTER, OWN_MODELS},
};

/// What somebody can choose there.
#[derive(Clone)]
enum What {
    Model(String),
    Effort(AiEffort),
}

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

    fn choose(&mut self, what: What, cx: &mut Context<Self>) {
        self.trouble = None;
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move {
            match what {
                What::Model(name) => ai.choose_model(Some(name)).await?,
                What::Effort(effort) => ai.choose_effort(Some(effort)).await?,
            }
            Ok::<_, Error>(())
        });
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
    match (choice.at_home, choice.own) {
        (true, false) => (Icon::Home, "Runs on your hub".into()),
        (_, true) if choice.plan => (Icon::Cloud, format!("Uses your {} plan", choice.provider)),
        _ if choice.provider == OWN_COMPUTER => (Icon::Home, "Runs on your own computer".into()),
        (true, true) => (Icon::Home, format!("Runs on {}", choice.provider)),
        (false, _) => (Icon::Cloud, format!("Runs at {}", choice.provider)),
    }
}

/// Who gets to read `what` when the assistant does, in a sentence.
pub fn where_it_goes(what: &str, cx: &mut App) -> String {
    let assistant = Assistant::listening(cx);
    let status = assistant.read(cx).status();
    let Some(status) = status else { return format!("{what} is sent to the assistant's models.") };
    let outside: Vec<_> = status.sends_to.iter().filter(|one| *one != OWN_COMPUTER).cloned().collect();
    match and(&outside) {
        Some(outside) => format!("{what} is sent to {outside}, where the assistant's models run."),
        None => format!("{what} stays at home, because the assistant's models run there."),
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
        let first_own = status.models.iter().position(|choice| choice.own);
        let mut options: Vec<Picked> = status
            .models
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                let picked = Picked::from(choice.name.clone()).note(place(choice).1);
                let picked = if first_own == Some(index) { picked.heading(OWN_MODELS).divided() } else { picked };
                picked.icon(place(choice).0).chosen(choice.name == now.name)
            })
            .collect();
        let mut choices: Vec<What> = status.models.iter().map(|choice| What::Model(choice.name.clone())).collect();
        for (place, (effort, name, about)) in EFFORTS.into_iter().enumerate() {
            let picked = Picked::from(name).note(about).chosen(effort == status.effort);
            options.push(if place == 0 { picked.heading("Effort").divided() } else { picked });
            choices.push(What::Effort(effort));
        }
        options.push(Picked::from("Manage models").icon(Icon::Chip).divided());
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let name = match status.effort {
            AiEffort::Medium => now.name.clone(),
            effort => format!("{}, {}", now.name, effort_name(effort)),
        };
        let trigger = Button::new("model", name).icon(icon).kind(Kind::Subtle).opens_menu();
        let trigger = match &self.trouble {
            Some(trouble) => trigger.hint(trouble.clone()),
            None => trigger,
        };
        let this = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| match choices.get(index) {
            Some(what) => {
                let _ = this.update(cx, |this, cx| this.choose(what.clone(), cx));
            }
            None if is_in_charge => go_to(MODELS.id, cx),
            None => go_to_part(ASSISTANT_MAY, OWN_MODELS, cx),
        };
        Tools::new().tool(menu("models", trigger, Anchor::TopRight, options, pick)).into_any_element()
    }
}
