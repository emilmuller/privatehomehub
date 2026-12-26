//! Which model does which kind of work: for the home on the page with the models, and for each person next to what the
//! assistant may do.

use std::{collections::BTreeMap, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, online};
use hub_client::protocol::ai::{AiChoice, AiEvent, AiUse, AiUseNow, AiUses, ChooseForUse, ChosenBy};
use hub_ui::{ActiveStyle, Card, Choice, Icon, Notice, Picked, Tone, row};

use crate::assistant::Assistant;

/// Wide enough for the longest name of a model behind the word for the usual choice.
const CHOICE: f32 = 270.;

pub fn name(what: AiUse) -> &'static str {
    match what {
        AiUse::Assistant => "Chats",
        AiUse::Coding => "Coding",
        AiUse::Messages => "Messages",
        AiUse::Tasks => "Scheduled tasks",
        AiUse::Suggestions => "Suggestions",
        AiUse::Reading => "Email and documents",
        AiUse::Photos => "Photos",
        AiUse::Wiki => "Wiki",
        AiUse::Small => "Small tasks",
        AiUse::Other => "Other",
    }
}

fn about(what: AiUse) -> &'static str {
    match what {
        AiUse::Assistant => "Answers in chats with the assistant",
        AiUse::Coding => "Chats that work in a folder on a computer",
        AiUse::Messages => "Replies in chats between people",
        AiUse::Tasks => "Run on a schedule or when something happens",
        AiUse::Suggestions => "Looks for things to help with",
        AiUse::Reading => "Sorts and summarizes email, and reads documents",
        AiUse::Photos => "Names albums and picks the best photos",
        AiUse::Wiki => "Keeps the pages up to date",
        AiUse::Small => "Titles and yes or no decisions",
        AiUse::Other => "",
    }
}

fn icon(what: AiUse) -> Icon {
    match what {
        AiUse::Assistant => Icon::Assistant,
        AiUse::Messages => Icon::Comment,
        AiUse::Coding => Icon::Named("code"),
        AiUse::Tasks => Icon::Clock,
        AiUse::Suggestions => Icon::Idea,
        AiUse::Reading => Icon::Named("mail"),
        AiUse::Photos => Icon::Photos,
        AiUse::Wiki => Icon::Notes,
        AiUse::Small | AiUse::Other => Icon::Chip,
    }
}

/// Who pays for a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pays {
    Home,
    /// This person, for what they use.
    Person,
    /// This person has a subscription there that includes it.
    Plan(String),
}

impl From<&AiChoice> for Pays {
    fn from(choice: &AiChoice) -> Self {
        match (choice.own, choice.plan) {
            (true, true) => Self::Plan(choice.provider.clone()),
            (true, false) => Self::Person,
            (false, _) => Self::Home,
        }
    }
}

/// What the list shows, and what happens with a choice.
pub struct Shown<'a> {
    pub uses: &'a AiUses,
    /// Those for the home, or for the person who looks.
    pub now: &'a [AiUseNow],
    /// Whose own choice counts as one here.
    pub by: ChosenBy,
    /// The names of all models.
    pub models: Vec<(String, Pays)>,
    /// This month, in dollars. Only for those who may know.
    pub spent: Option<&'a BTreeMap<AiUse, f64>>,
    /// None is for the usual choice.
    pub on_pick: Rc<dyn Fn(AiUse, Option<String>, &mut App)>,
}

pub fn list(shown: Shown, cx: &App) -> Card {
    let Shown { uses, now, by, models, spent, on_pick } = shown;
    let accent = cx.style().colors.accent_text;
    let rows = now.iter().enumerate().map(|(index, AiUseNow { what, model, chosen_by })| {
        let what = *what;
        let is_chosen = *chosen_by == by;
        // What it would be without a choice of their own.
        let usual = match is_chosen {
            true => uses.home.iter().find(|home| home.what == what && by == ChosenBy::Person),
            false => Some(&now[index]),
        };
        let usual_by = usual.map(|usual| usual.chosen_by);
        let usual = usual.and_then(|usual| usual.model.as_ref());
        let default = usual.map_or("Default".into(), |usual| format!("Default: {}", usual.name));
        let default = Picked::from(default).note(match what.is_small() {
            _ if usual_by == Some(ChosenBy::Home) => "Set for everyone at home",
            true => "Model for small tasks",
            false => "Default model",
        });
        let options = models.iter().map(|(name, pays)| {
            let cost = uses.hundred.get(name).map_or("Free".into(), |dollars| cost_in_words(*dollars));
            Picked::from(name.clone()).note(match pays {
                Pays::Home => cost,
                Pays::Person => format!("Your account. {cost}"),
                Pays::Plan(of) => format!("Your {of} plan"),
            })
        });
        let options = std::iter::once(default).chain(options).collect();
        let place = model.as_ref().filter(|_| is_chosen);
        let place = place.and_then(|model| models.iter().position(|(name, _)| *name == model.name));
        let (on_pick, models) = (on_pick.clone(), models.clone());
        let choice = Choice::new(("model-for", index), options, Some(place.map_or(0, |place| place + 1)))
            .width(px(CHOICE))
            .on_pick(move |picked, _, cx| on_pick(what, picked.checked_sub(1).map(|at| models[at].0.clone()), cx));
        let spent = spent.and_then(|spent| spent.get(&what)).filter(|dollars| **dollars >= 0.005);
        let words = match spent {
            Some(dollars) => format!("{}. ${dollars:.2} this month", about(what)),
            None => about(what).into(),
        };
        let icon = icon(what).size(px(20.)).text_color(accent);
        row(icon, name(what), words, vec![choice.into_any_element()], index == 0, cx)
    });
    Card::new().flush().children(rows.collect::<Vec<_>>())
}

fn cost_in_words(dollars: f64) -> String {
    format!("About ${dollars:.2} for 100 messages")
}

/// The choice of one person, on top of what the home uses.
pub struct OwnUses {
    assistant: Entity<Assistant>,
    uses: Loaded<AiUses>,
    trouble: Option<SharedString>,
}

impl OwnUses {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::load(cx);
        let assistant = Assistant::listening(cx);
        cx.subscribe(&assistant, |_, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::ModelChosen { .. }) {
                Self::load(cx);
            }
        })
        .detach();
        Self { assistant, uses: Loaded::Loading, trouble: None }
    }

    fn load(cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.uses, async move { ai.uses().await });
    }

    fn choose(&mut self, what: AiUse, model: Option<String>, cx: &mut Context<Self>) {
        self.trouble = None;
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.choose_for_use(&ChooseForUse { what, model }).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(uses) => this.uses = Loaded::Ready(uses),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn shown(&self, uses: &AiUses, cx: &Context<Self>) -> AnyElement {
        let models = self.assistant.read(cx).status().map(|status| &status.models);
        let models = models.into_iter().flatten().map(|model| (model.name.clone(), Pays::from(model))).collect();
        let this = cx.weak_entity();
        let on_pick = move |what, model, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.choose(what, model, cx));
        };
        let by = ChosenBy::Person;
        let shown = Shown { uses, now: &uses.own, by, models, spent: None, on_pick: Rc::new(on_pick) };
        list(shown, cx).into_any_element()
    }
}

impl Render for OwnUses {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let shown = self.uses.show(cx, |uses| self.shown(uses, cx));
        div().flex().flex_col().gap(px(10.)).children(trouble).child(shown)
    }
}
