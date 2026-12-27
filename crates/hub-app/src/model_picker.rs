//! Which model the assistant uses at a place, and a menu to change it. The same one belongs wherever the assistant works, so
//! that nobody has to guess who reads something or where to choose another one.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, Window, div};
use hub_client::{
    Error,
    protocol::ai::{
        AiChoice, AiInChat, AiUse, AiUseNow, AiUses, ChooseForUse, ConversationChange, MODELS, ScheduleChange,
    },
};
use hub_ui::{Button, Icon, Kind, Picked, Shown, Tools, menu};
use hub_views::models::{
    picker::{OWN, Offer, Own, Pick, Picker, Place, about_chat},
    sources::OWN_COMPUTER,
};

use crate::{AI_MODELS, Account, AskHub, Loaded, did_not_work, go_to, go_to_part, keep};

/// What the hub says about the models of whoever is signed in. All pickers share it.
struct Models(Loaded<AiUses>);

impl Models {
    fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let ask = |session: hub_client::Session| async move { session.ai().uses().await };
            Loaded::follow(cx, &[MODELS], |this: &mut Self| &mut this.0, ask);
            Self(Loaded::Loading)
        })
    }
}

/// The model that does something for everyone at home who has not chosen another one. None as long as that is not known.
pub fn model_of_home(what: AiUse, cx: &mut App) -> Option<AiUseNow> {
    let models = Models::of(cx);
    models.read(cx).0.ready()?.home.iter().find(|now| now.what == what).cloned()
}

/// Whether a model runs near whoever uses it.
pub fn icon_of_model(model: &AiChoice) -> Icon {
    let is_near = model.provider == OWN_COMPUTER || (model.at_home && !model.plan);
    if is_near { Icon::Home } else { Icon::Cloud }
}

/// Small and quiet, for the tools of a page. At the end of a row it looks like every other choice there, with
/// [`ModelPicker::in_row`].
pub struct ModelPicker {
    place: Place,
    /// What the assistant does there.
    work: AiUse,
    /// What was chosen for exactly this place, and what the page has said about that.
    own: Own,
    told: Own,
    models: Entity<Models>,
    /// Only for a chat between people.
    chat: Loaded<AiInChat>,
    /// Shown at once, until the hub has answered.
    picked: Option<Pick>,
    stands: Stands,
    /// The corner of the button that the menu begins at.
    corner: Anchor,
    is_small: bool,
}

/// Where it is, which decides what it looks like.
#[derive(Clone, Copy, PartialEq)]
enum Stands {
    InToolbar,
    InRow,
    Alone,
}

/// What the hub says after a choice.
enum Said {
    Uses(AiUses),
    Chat(AiInChat),
    Own(Own),
}

impl ModelPicker {
    pub fn new(place: Place, cx: &mut Context<Self>) -> Self {
        let models = Models::of(cx);
        cx.observe(&models, |_, _, cx| cx.notify()).detach();
        if let Place::Chat(chat) = place {
            let ask = move |session: hub_client::Session| async move { session.ai().in_chat(chat).await };
            Loaded::follow(cx, &[MODELS], |this: &mut Self| &mut this.chat, ask);
        }
        let work = match place {
            Place::Mine(what) | Place::Home(what) => what,
            Place::Conversation(_) => AiUse::Assistant,
            Place::Task(_) => AiUse::Tasks,
            Place::Chat(_) => AiUse::Messages,
        };
        Self {
            place,
            work,
            own: Own::default(),
            told: Own::default(),
            models,
            chat: Loaded::Loading,
            picked: None,
            stands: Stands::InToolbar,
            corner: Anchor::TopRight,
            is_small: false,
        }
    }

    /// For the end of a row that says what the model does.
    pub fn in_row(self) -> Self {
        Self { stands: Stands::InRow, ..self }
    }

    /// Where no toolbar is around it.
    pub fn alone(self) -> Self {
        Self { stands: Stands::Alone, ..self }
    }

    /// The same for the beginning of a line of text, as low as that.
    pub fn first_in_line(self) -> Self {
        Self { corner: Anchor::TopLeft, ..self.alone() }
    }

    /// Only the icon, where there is little room. The name of the model shows when somebody points at it.
    pub fn show_small(&mut self, is_small: bool) {
        self.is_small = is_small;
    }

    /// Goes on with another place, for a page that shows one thing after the other. Not for a chat between people.
    pub fn turn_to(&mut self, place: Place, work: AiUse, own: Own) {
        // The page can take a moment longer to hear of a choice than this.
        if self.place != place || self.told != own {
            (self.picked, self.told, self.own) = (None, own.clone(), own);
        }
        (self.place, self.work) = (place, work);
    }

    /// Who reads what is said in a chat between people, who pays and who can change it.
    pub fn about(&self, is_between_homes: bool) -> Option<String> {
        self.chat.ready().map(|chat| about_chat(chat, is_between_homes))
    }

    fn picker(&self, cx: &App) -> Option<Picker> {
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let picker = match self.place {
            Place::Chat(chat) => Picker::in_chat(chat, self.chat.ready()?, is_in_charge)?,
            place => Picker::new(place, self.work, &self.own, self.models.read(cx).0.ready()?, is_in_charge)?,
        };
        Some(match &self.picked {
            Some(pick) => picker.picked(pick),
            None => picker,
        })
    }

    fn choose(&mut self, pick: Pick, cx: &mut Context<Self>) {
        if pick == Pick::Manage {
            let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
            return if is_in_charge { go_to(AI_MODELS, cx) } else { go_to_part(AI_MODELS, OWN, cx) };
        }
        self.picked = Some(pick.clone());
        cx.notify();
        let (ai, place, own) = (Account::session(cx).ai(), self.place, self.own.clone());
        let said = async move {
            let (model, effort) = match pick {
                Pick::Model(name) => (Some(name), None),
                Pick::Effort(effort) => (None, Some(effort)),
                Pick::Usual | Pick::Manage => (None, None),
            };
            let said = match place {
                Place::Chat(chat) if effort.is_some() => Said::Chat(ai.choose_effort_in_chat(chat, effort).await?),
                Place::Chat(chat) => Said::Chat(ai.choose_model_in_chat(chat, model).await?),
                Place::Conversation(id) if effort.is_some() => {
                    ai.change(id, &ConversationChange { effort: Some(effort), ..Default::default() }).await?;
                    Said::Own(Own { effort, ..own })
                }
                Place::Conversation(id) => {
                    let name = Some(model.clone().unwrap_or_default());
                    ai.change(id, &ConversationChange { model: name, ..Default::default() }).await?;
                    Said::Own(Own { model, ..own })
                }
                Place::Task(id) => {
                    let name = Some(model.clone().unwrap_or_default());
                    ai.change_schedule(id, &ScheduleChange { model: name, ..Default::default() }).await?;
                    Said::Own(Own { model, ..own })
                }
                Place::Home(what) => Said::Uses(ai.choose_for_home(&ChooseForUse { what, model }).await?),
                Place::Mine(_) if effort.is_some() => {
                    ai.choose_effort(effort).await?;
                    Said::Uses(ai.uses().await?)
                }
                // This one is for everything that has no model of its own.
                Place::Mine(AiUse::Assistant) => {
                    ai.choose_model(model).await?;
                    Said::Uses(ai.uses().await?)
                }
                Place::Mine(what) => Said::Uses(ai.choose_for_use(&ChooseForUse { what, model }).await?),
            };
            Ok::<_, Error>(said)
        };
        cx.ask(said, move |this, answer, cx| {
            // Somebody may have gone on to another chat meanwhile.
            if this.place != place {
                return;
            }
            this.picked = None;
            match answer {
                Ok(Said::Uses(uses)) => this.models.update(cx, |models, cx| {
                    models.0 = Loaded::Ready(uses);
                    cx.notify();
                }),
                Ok(Said::Chat(chat)) => this.chat = Loaded::Ready(chat),
                Ok(Said::Own(own)) => this.own = own,
                Err(error) => did_not_work("Couldn't change the model.", &error, cx),
            }
            cx.notify();
        })
        .detach();
    }
}

fn option(offer: &Offer, index: usize) -> Picked {
    let picked = Picked::from(offer.name.clone()).chosen(offer.is_chosen);
    let picked = match &offer.note {
        Some(note) => picked.note(note.clone()),
        None => picked,
    };
    let picked = match (&offer.model, &offer.pick) {
        (Some(model), _) => picked.icon(icon_of_model(model)),
        (None, Pick::Manage) => picked.icon(Icon::Chip).divided(),
        _ => picked,
    };
    match offer.heading {
        Some(heading) if index > 0 => picked.heading(heading).divided(),
        Some(heading) => picked.heading(heading),
        None => picked,
    }
}

impl Render for ModelPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(picker) = self.picker(cx) else { return div().into_any_element() };
        let icon = picker.model.as_ref().map_or(Icon::Chip, icon_of_model);
        let trigger = match self.is_small {
            true => Button::icon_only("model", icon, format!("{}. {}", picker.label(), picker.hint)),
            false => Button::new("model", picker.label()).icon(icon).kind(Kind::Subtle).explained(picker.hint.clone()),
        };
        let trigger = if self.corner == Anchor::TopLeft { trigger.small() } else { trigger };
        if picker.offers.is_empty() {
            return match self.stands {
                Stands::InToolbar => Tools::new().tool(trigger).into_any_element(),
                Stands::InRow | Stands::Alone => trigger.into_any_element(),
            };
        }
        let shown = Shown::new("model", "Model", picker.label()).explained(picker.hint.clone());
        let options = picker.offers.iter().enumerate().map(|(index, offer)| option(offer, index)).collect();
        let picks: Vec<Pick> = picker.offers.into_iter().map(|offer| offer.pick).collect();
        let this = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            if let Some(pick) = picks.get(index).cloned() {
                let _ = this.update(cx, |this, cx| this.choose(pick, cx));
            }
        };
        match self.stands {
            Stands::InRow => menu("models", shown, self.corner, options, pick).into_any_element(),
            Stands::Alone => menu("models", trigger.opens_menu(), self.corner, options, pick).into_any_element(),
            Stands::InToolbar => {
                Tools::new().tool(menu("models", trigger.opens_menu(), self.corner, options, pick)).into_any_element()
            }
        }
    }
}
