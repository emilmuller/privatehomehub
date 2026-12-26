//! Which model answers this person, how hard it thinks, and whether it runs at home. A click changes it, for every
//! conversation at once.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Window, div};
use hub_app::{Account, failure, go_to, go_to_part, online};
use hub_client::{
    Error,
    protocol::ai::{AiChoice, AiEffort},
};
use hub_ui::{Button, Icon, Kind, Picked, Tools, menu};
use hub_views::models::{self, EFFORTS, effort_name, sources::OWN_COMPUTER, where_it_runs};

use crate::{
    assistant::Assistant,
    setup::{MODELS, OWN_MODELS},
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

pub(crate) fn icon(choice: &AiChoice) -> Icon {
    let is_near = choice.provider == OWN_COMPUTER || (choice.at_home && !choice.plan);
    if is_near { Icon::Home } else { Icon::Cloud }
}

/// Who gets to read `what` when the assistant does, in a sentence.
pub fn where_it_goes(what: &str, cx: &mut App) -> String {
    let assistant = Assistant::listening(cx);
    let status = assistant.read(cx).status();
    models::where_it_goes(what, status.map(|status| status.sends_to.as_slice()))
}

/// The model of a chat that has one of its own, such as that of a helper. What somebody chooses for themselves changes
/// nothing there.
pub fn of_its_own(name: Option<&String>, effort: Option<AiEffort>, cx: &mut App) -> Option<Button> {
    if name.is_none() && effort.is_none() {
        return None;
    }
    let listening = Assistant::listening(cx);
    let status = listening.read(cx).status()?;
    let name = name.or(status.model.as_ref())?;
    let choice = status.models.iter().find(|one| one.name == *name)?;
    let shown = in_words(choice, effort.unwrap_or(status.effort));
    Some(Button::new("own-model", shown).icon(icon(choice)).kind(Kind::Subtle).hint(where_it_runs(choice)))
}

fn in_words(choice: &AiChoice, effort: AiEffort) -> String {
    match effort {
        AiEffort::Medium => choice.name.clone(),
        effort => format!("{}, {}", choice.name, effort_name(effort)),
    }
}

impl Render for ModelInUse {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listening = Assistant::listening(cx);
        let status = listening.read(cx).status();
        let choice =
            status.and_then(|status| status.models.iter().find(|one| Some(&one.name) == status.model.as_ref()));
        let (Some(status), Some(now)) = (status, choice) else { return div().into_any_element() };
        let icon = icon(now);
        let first_own = status.models.iter().position(|choice| choice.own);
        let mut options: Vec<Picked> = status
            .models
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                let picked = Picked::from(choice.name.clone()).note(where_it_runs(choice));
                let picked = if first_own == Some(index) { picked.heading(OWN_MODELS).divided() } else { picked };
                picked.icon(self::icon(choice)).chosen(choice.name == now.name)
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
        let trigger = Button::new("model", in_words(now, status.effort)).icon(icon).kind(Kind::Subtle).opens_menu();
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
            None => go_to_part(MODELS.id, OWN_MODELS, cx),
        };
        Tools::new().tool(menu("models", trigger, Anchor::TopRight, options, pick)).into_any_element()
    }
}
