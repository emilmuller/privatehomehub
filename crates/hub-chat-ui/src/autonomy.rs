//! How much the AI does without being asked: in somebody's own things, and in what everyone at home shares.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, ModelPicker, Whose, access_rows};
use hub_client::protocol::ai::{AiUse, Area, Autonomy, AutonomySettings, HouseholdAutonomy, Ideas};
use hub_ui::{ActiveStyle, Button, CARD_EDGE, Card, Icon, StyledText, row, row_within};
use hub_views::{
    autonomy::{Level, about, about_shared, steps},
    models::picker::Place,
};

use crate::levels::{Levels, choice};

const MODEL: &str = "Model for suggestions";

/// The names of the two rows, which are also what each place follows until somebody chooses something else there.
fn name(whose: Whose) -> &'static str {
    match whose {
        Whose::Mine => "Personal",
        Whose::Household => "Shared",
    }
}

fn areas(whose: Whose) -> &'static [Area] {
    match whose {
        Whose::Mine => &Area::OF_A_PERSON,
        Whose::Household => &Area::OF_THE_HOUSEHOLD,
    }
}

/// Where people decide it, in the settings.
pub struct HowMuch {
    levels: Entity<Levels>,
    /// What the sections of the app say about it, such as how much it does with mail.
    mine: Vec<AnyView>,
    shared: Vec<AnyView>,
    /// Which models look for something to do or to suggest.
    my_model: Entity<ModelPicker>,
    shared_model: Entity<ModelPicker>,
}

impl HowMuch {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (mine, shared) = (access_rows(Whose::Mine, cx), access_rows(Whose::Household, cx));
        let levels = Levels::of(cx);
        cx.observe(&levels, |_, _, cx| cx.notify()).detach();
        let mut model = |place| cx.new(|cx| ModelPicker::new(place, cx).in_row());
        let my_model = model(Place::Mine(AiUse::Suggestions));
        let shared_model = model(Place::Home(AiUse::Suggestions));
        Self { levels, mine, shared, my_model, shared_model }
    }

    fn settings(&self, ideas: &Ideas, cx: &Context<Self>) -> AnyElement {
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let c = &cx.style().colors;
        let icon = |icon: Icon| icon.size(px(20.)).text_color(c.accent_text);
        let Ideas { autonomy, household, .. } = ideas;

        // Nobody can choose more than the owner allows.
        let level = autonomy.level.min(household.most);
        let mine = self.general("mine", level, household.most, |levels, level, cx| {
            levels.change(Whose::Mine, |settings| settings.level = level, cx);
        });
        let words = format!("{}. Only you can change this", about(level));
        let mine = row(icon(Icon::Person), name(Whose::Mine), words, vec![mine], true, cx);

        let shared = household.shared.level;
        let choice = match is_in_charge {
            true => self.general("shared", shared, Autonomy::WorksFreely, |levels, level, cx| {
                levels.change(Whose::Household, |settings| settings.level = level, cx);
            }),
            false => self.only_says(shared, cx),
        };
        let words = format!("{}. Only administrators can change this", about_shared(shared));
        let shared = row(icon(Icon::Home), name(Whose::Household), words, vec![choice], false, cx);

        let most = is_in_charge.then(|| {
            let choice = self.general("most", household.most, Autonomy::WorksFreely, |levels, level, cx| {
                let Some(ideas) = levels.ideas.ready() else { return };
                let household = HouseholdAutonomy { most: level, ..ideas.household.clone() };
                levels.change_for_everyone(household, cx);
            });
            let words = "The highest level that people at home can choose for themselves";
            row(icon(Icon::Shield), "Maximum level", words, vec![choice], false, cx)
        });

        let mine_earned = ideas.has_earned_more && household.most >= Autonomy::HelpsOut;
        let all_earned = is_in_charge && ideas.household_has_earned_more;
        Card::new()
            .flush()
            .child(mine)
            .children(mine_earned.then(|| self.offer(Whose::Mine, cx)))
            .children(self.areas(Whose::Mine, autonomy, household.most, true, cx))
            .children(self.mine.iter().cloned())
            .child(row_within(MODEL, None, vec![self.my_model.clone().into_any_element()], cx))
            .child(shared)
            .children(all_earned.then(|| self.offer(Whose::Household, cx)))
            .children(self.areas(Whose::Household, &household.shared, Autonomy::WorksFreely, is_in_charge, cx))
            .children(self.shared.iter().cloned())
            .child(row_within(MODEL, None, vec![self.shared_model.clone().into_any_element()], cx))
            .children(most)
            .into_any_element()
    }

    /// What somebody sees who cannot choose it.
    fn only_says(&self, level: Autonomy, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        div().text_body(&style).text_color(style.colors.text_secondary).child(level.name()).into_any_element()
    }

    /// The choice for all things together.
    fn general(
        &self,
        id: &'static str,
        now: Autonomy,
        most: Autonomy,
        choose: impl Fn(&mut Levels, Autonomy, &mut Context<Levels>) + 'static,
    ) -> AnyElement {
        let levels = self.levels.downgrade();
        let steps = steps(most, |level| about(level).into()).collect();
        choice(id, steps, Some(now), move |level, _, cx| {
            let Some(level) = level else { return };
            let _ = levels.update(cx, |levels, cx| choose(levels, level, cx));
        })
        .into_any_element()
    }

    /// Each area can have a level of its own.
    fn areas(
        &self,
        whose: Whose,
        settings: &AutonomySettings,
        most: Autonomy,
        can_change: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let line = |area: &Area| {
            let topic = area.topic();
            let level = Level::of(settings, &topic, most);
            let levels = self.levels.downgrade();
            let id = SharedString::from(format!("{whose:?}-{topic}"));
            let steps = level.steps(name(whose), |level| about(level).into());
            let choice = match can_change {
                true => choice(id, steps, level.own, move |level, _, cx| {
                    let topic = topic.clone();
                    let _ = levels.update(cx, |levels, cx| match whose {
                        Whose::Mine => levels.choose(topic, level, cx),
                        Whose::Household => levels.change(whose, |settings| settings.choose(topic, level), cx),
                    });
                })
                .into_any_element(),
                false => self.only_says(level.now(), cx),
            };
            row_within(area.name(), None, vec![choice], cx).into_any_element()
        };
        areas(whose).iter().map(line).collect()
    }

    /// People wanted most of what it suggested lately.
    fn offer(&self, whose: Whose, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let id = if whose == Whose::Mine { "more-mine" } else { "more-shared" };
        let words = "You accepted most of the latest suggestions. Make changes like these without asking?";
        let levels = self.levels.downgrade();
        let allow = Button::new(id, "Allow").on_click(move |_, _, cx| {
            let _ = levels.update(cx, |levels, cx| {
                levels.change(whose, |settings| settings.level = Autonomy::HelpsOut, cx);
            });
        });
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .pl(CARD_EDGE + px(34.))
            .pr(CARD_EDGE)
            .pb(px(14.))
            .child(div().flex_1().min_w_0().text_caption(&style).child(words))
            .child(allow)
            .into_any_element()
    }
}

impl Render for HowMuch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.levels.read(cx).ideas.show(cx, |ideas| self.settings(ideas, cx))
    }
}
