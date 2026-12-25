//! How much the AI does without being asked: in somebody's own things, and in what everyone at home shares.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use hub_app::Account;
use hub_client::protocol::{
    Role,
    ai::{Area, Autonomy, AutonomySettings, HouseholdAutonomy, Ideas},
};
use hub_ui::{ActiveStyle, Button, Card, Choice, Icon, StyledText, row, switch};

use crate::ideas::Noticed;

const LEVELS: [Autonomy; 4] = [Autonomy::OnlyWhenAsked, Autonomy::Suggests, Autonomy::HelpsOut, Autonomy::WorksFreely];

/// Wide enough for the longest name of a level.
const CHOICE: f32 = 190.;

fn name(level: Autonomy) -> &'static str {
    match level {
        Autonomy::OnlyWhenAsked => "Only when asked",
        Autonomy::Suggests => "Suggests",
        Autonomy::HelpsOut => "Helps out",
        Autonomy::WorksFreely => "Works freely",
    }
}

fn about(level: Autonomy) -> &'static str {
    match level {
        Autonomy::OnlyWhenAsked => "Does nothing until someone asks",
        Autonomy::Suggests => "Suggests one thing a day at most, and changes nothing before you accept",
        Autonomy::HelpsOut => "Makes changes that can be undone a few times a day, and tells you about them",
        Autonomy::WorksFreely => "Makes changes that can be undone whenever it sees something to do, day and night",
    }
}

fn area(area: Area) -> &'static str {
    match area {
        Area::Plans => "Calendars and lists",
        Area::Files => "Files and albums",
        Area::Mail => "Email folders and drafts",
        Area::Messages => "Messages to people at home",
        Area::Devices => "Lights and devices",
    }
}

/// Which of the settings on this page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Whose {
    Mine,
    Household,
}

impl Whose {
    fn of(self, ideas: &mut Ideas) -> &mut AutonomySettings {
        match self {
            Self::Mine => &mut ideas.autonomy,
            Self::Household => &mut ideas.household.shared,
        }
    }

    fn areas(self) -> &'static [Area] {
        match self {
            Self::Mine => &Area::OF_A_PERSON,
            Self::Household => &Area::OF_THE_HOUSEHOLD,
        }
    }
}

impl Noticed {
    /// Shows the change right away, and lets the hub know.
    fn choose(&mut self, whose: Whose, change: impl FnOnce(&mut AutonomySettings), cx: &mut Context<Self>) {
        let Some(ideas) = self.ideas.ready_mut() else { return };
        change(whose.of(ideas));
        match whose {
            Whose::Mine => {
                let (ai, settings) = (Account::session(cx).ai(), ideas.autonomy.clone());
                self.ask(async move { ai.choose_autonomy(&settings).await }, cx);
            }
            Whose::Household => {
                let household = ideas.household.clone();
                self.choose_for_everyone(household, cx);
            }
        }
    }

    fn choose_for_everyone(&mut self, household: HouseholdAutonomy, cx: &mut Context<Self>) {
        if let Some(ideas) = self.ideas.ready_mut() {
            ideas.household = household.clone();
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.choose_household_autonomy(&household).await }, cx);
    }

    pub(crate) fn settings(&self, ideas: &Ideas, cx: &Context<Self>) -> AnyElement {
        let is_owner = cx.global::<Account>().me.role == Role::Owner;
        let c = &cx.style().colors;
        let icon = |icon: Icon| icon.size(px(20.)).text_color(c.accent_text);
        let Ideas { autonomy, household, .. } = ideas;

        // Nobody can choose more than the owner allows.
        let level = autonomy.level.min(household.most);
        let mine = self.level("mine", level, household.most, cx, |this, level, cx| {
            this.choose(Whose::Mine, |settings| settings.level = level, cx);
        });
        let mine = row(icon(Icon::Person), "Personal", about(level), vec![mine], true, cx);

        let shared = household.shared.level;
        let choice = if is_owner {
            self.level("shared", shared, Autonomy::WorksFreely, cx, |this, level, cx| {
                this.choose(Whose::Household, |settings| settings.level = level, cx);
            })
        } else {
            div().text_body(&cx.style()).text_color(c.text_secondary).child(name(shared)).into_any_element()
        };
        let shared = row(icon(Icon::Home), "Shared", about(shared), vec![choice], false, cx);

        let most = is_owner.then(|| {
            let choice = self.level("most", household.most, Autonomy::WorksFreely, cx, |this, level, cx| {
                let Some(ideas) = this.ideas.ready() else { return };
                this.choose_for_everyone(HouseholdAutonomy { most: level, ..ideas.household.clone() }, cx);
            });
            let words = "The highest level that people at home can choose for themselves";
            row(icon(Icon::Shield), "Maximum level", words, vec![choice], false, cx)
        });

        let (mine_earned, all_earned) = (ideas.has_earned_more, is_owner && ideas.household_has_earned_more);
        Card::new()
            .flush()
            .child(mine)
            .children((mine_earned && household.most >= Autonomy::HelpsOut).then(|| self.offer(Whose::Mine, cx)))
            .children(self.areas(Whose::Mine, level, autonomy, true, cx))
            .children(self.access.iter().cloned())
            .child(shared)
            .children(all_earned.then(|| self.offer(Whose::Household, cx)))
            .children(self.areas(Whose::Household, household.shared.level, &household.shared, is_owner, cx))
            .children(most)
            .into_any_element()
    }

    fn level(
        &self,
        id: &'static str,
        now: Autonomy,
        most: Autonomy,
        cx: &Context<Self>,
        choose: impl Fn(&mut Self, Autonomy, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let levels: Vec<_> = LEVELS.into_iter().filter(|level| *level <= most).collect();
        let names = levels.iter().map(|level| name(*level).into()).collect();
        let selected = levels.iter().position(|level| *level == now);
        let this = cx.weak_entity();
        let choice = Choice::new(id, names, selected).width(px(CHOICE)).on_pick(move |index, _, cx| {
            let _ = this.update(cx, |this, cx| choose(this, levels[index], cx));
        });
        choice.into_any_element()
    }

    /// Where it may change something without asking. Only matters once it does more than suggest.
    fn areas(
        &self,
        whose: Whose,
        level: Autonomy,
        settings: &AutonomySettings,
        can_change: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if level < Autonomy::HelpsOut || !can_change {
            return None;
        }
        let style = cx.style();
        let switches = whose.areas().iter().enumerate().map(|(index, one)| {
            let one = *one;
            let this = cx.weak_entity();
            let is_on = !settings.asks.contains(&one);
            let id = (if whose == Whose::Mine { "my-area" } else { "shared-area" }, index);
            switch(id, area(one), is_on, cx, move |is_on, _, cx| {
                let change = |settings: &mut AutonomySettings| {
                    settings.asks.retain(|other| *other != one);
                    if !is_on {
                        settings.asks.push(one);
                    }
                };
                let _ = this.update(cx, |this, cx| this.choose(whose, change, cx));
            })
        });
        let all = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .pl(px(52.))
            .pr(px(20.))
            .pb(px(16.))
            .child(div().text_caption(&style).child("Can change without asking"))
            .child(div().grid().grid_cols(2).gap(px(10.)).children(switches.collect::<Vec<_>>()));
        Some(all.into_any_element())
    }

    /// People wanted most of what it suggested lately.
    fn offer(&self, whose: Whose, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let id = if whose == Whose::Mine { "more-mine" } else { "more-shared" };
        let words = "You accepted most of the latest suggestions. Make changes like these without asking?";
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .pl(px(52.))
            .pr(px(20.))
            .pb(px(16.))
            .child(div().flex_1().min_w_0().text_caption(&style).child(words))
            .child(Button::new(id, "Allow").on_click(cx.listener(move |this, _, _, cx| {
                this.choose(whose, |settings| settings.level = Autonomy::HelpsOut, cx);
            })))
            .into_any_element()
    }
}
