//! How much the AI does by itself, for every page where people choose that: the settings have all of it, and Mail has it
//! for each mailbox. There is one of it for as long as somebody is signed in, so all pages show the same.

use gpui_kit::{App, Context, ElementId, Entity, Window, px};
use hub_app::{Account, Loaded, Whose, did_not_work, keep, online};
use hub_client::{
    Error,
    protocol::{
        ai::{AiEvent, Autonomy, AutonomySettings, HouseholdAutonomy, Ideas},
        wiki::Topic,
    },
};
use hub_ui::{Choice, Picked};
use hub_views::autonomy::{Level, Step};

use crate::assistant::Assistant;

/// Wide enough for the longest name of a level.
const CHOICE: f32 = 206.;

pub struct Levels {
    pub ideas: Loaded<Ideas>,
}

impl Levels {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let listening = Assistant::listening(cx);
            cx.subscribe(&listening, |_, _, event, cx| {
                if matches!(event, AiEvent::Reload | AiEvent::IdeasChanged) {
                    Self::load(cx);
                }
            })
            .detach();
            Self::load(cx);
            Self { ideas: Loaded::Loading }
        })
    }

    fn load(cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.ideas, async move { ai.ideas().await });
    }

    /// How much it does in one place among somebody's own things. None until the hub has said it.
    pub fn at(&self, topic: &Topic) -> Option<Level> {
        self.ideas.ready().map(|ideas| Level::of(&ideas.autonomy, topic, ideas.household.most))
    }

    /// Chooses it there. Without a level it is as in everything.
    pub fn choose(&mut self, topic: Topic, level: Option<Autonomy>, cx: &mut Context<Self>) {
        if let Some(ideas) = self.ideas.ready_mut() {
            ideas.autonomy.choose(topic.clone(), level);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.choose_level(topic, level).await }, cx);
    }

    /// Changes something for all of somebody's own things, or for what everyone shares.
    pub fn change(&mut self, whose: Whose, change: impl FnOnce(&mut AutonomySettings), cx: &mut Context<Self>) {
        let Some(ideas) = self.ideas.ready_mut() else { return };
        let ai = Account::session(cx).ai();
        match whose {
            Whose::Mine => {
                change(&mut ideas.autonomy);
                let settings = ideas.autonomy.clone();
                self.ask(async move { ai.choose_autonomy(&settings).await }, cx);
            }
            Whose::Household => {
                let mut household = ideas.household.clone();
                change(&mut household.shared);
                self.change_for_everyone(household, cx);
            }
        }
    }

    pub fn change_for_everyone(&mut self, household: HouseholdAutonomy, cx: &mut Context<Self>) {
        if let Some(ideas) = self.ideas.ready_mut() {
            ideas.household = household.clone();
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.choose_household_autonomy(&household).await }, cx);
    }

    /// Lets the hub know of what is shown already. What changes comes back as news from there.
    fn ask(&self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let Err(error) = answer.await else { return };
            let _ = this.update(cx, |_, cx| {
                did_not_work("Couldn't change the autonomy.", &error, cx);
                // What was shown ahead of the hub is not true.
                Self::load(cx);
            });
        })
        .detach();
        cx.notify();
    }
}

/// The menu with what somebody can choose in one place.
pub fn choice(
    id: impl Into<ElementId>,
    steps: Vec<Step>,
    now: Option<Autonomy>,
    on_pick: impl Fn(Option<Autonomy>, &mut Window, &mut App) + 'static,
) -> Choice {
    let selected = steps.iter().position(|step| step.level == now);
    let levels: Vec<_> = steps.iter().map(|step| step.level).collect();
    let names = steps.into_iter().map(|step| Picked::from(step.name).note(step.note)).collect();
    Choice::new(id, names, selected).width(px(CHOICE)).on_pick(move |index, window, cx| {
        on_pick(levels[index], window, cx);
    })
}
