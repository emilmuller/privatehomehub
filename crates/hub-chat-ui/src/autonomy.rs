//! How much the AI does without being asked: in somebody's own things, and in what everyone at home shares.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, Context, SharedString, Window, div, px};
use hub_app::{Account, Loaded, access_rows, failure, go_to, online};
use hub_client::{
    Error,
    protocol::ai::{AiEvent, Area, Autonomy, AutonomySettings, HouseholdAutonomy, Ideas},
};
use hub_ui::{ActiveStyle, Button, Card, Choice, Icon, Notice, Picked, StyledText, Tone, row, switch};

use crate::{assistant::Assistant, mind::MIND};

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
        Autonomy::HelpsOut => "Adds things and fills in what's missing a few times a day, and tells you about it",
        Autonomy::WorksFreely => "Can also edit what's already there, day and night. You can undo every change",
    }
}

fn area(area: Area) -> &'static str {
    match area {
        Area::Plans => "Calendars and lists",
        Area::Files => "Files and albums",
        Area::Mail => "Email folders and drafts",
        Area::Messages => "Questions to people at home",
        Area::Devices => "Lights and devices",
    }
}

/// The same for what everyone at home shares.
fn about_shared(level: Autonomy) -> String {
    match level {
        Autonomy::OnlyWhenAsked => about(level).into(),
        _ => format!("{}. Also reads new posts and notes right away", about(level)),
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

/// Where people decide it, in the settings. Next to what came of it, it only says how it is.
pub struct HowMuch {
    ideas: Loaded<Ideas>,
    can_change: bool,
    /// What the sections of the app say about it, such as what it may do with mail.
    access: Vec<AnyView>,
    trouble: Option<SharedString>,
}

impl HowMuch {
    pub fn new(can_change: bool, cx: &mut Context<Self>) -> Self {
        let access = if can_change { access_rows(cx) } else { Vec::new() };
        let mut this = Self { ideas: Loaded::Loading, can_change, access, trouble: None };
        this.load(cx);
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::IdeasChanged) {
                this.load(cx);
            }
        })
        .detach();
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.ideas, async move { ai.ideas().await });
    }

    /// Does something on the hub. What changes comes back as news from there.
    fn ask(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.trouble = Some(failure(&error, cx));
                    // What was shown ahead of the hub is not true.
                    this.load(cx);
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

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

    /// How it is, and what people could change about it now.
    fn in_short(&self, ideas: &Ideas, cx: &Context<Self>) -> AnyElement {
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let Ideas { autonomy, household, .. } = ideas;
        let level = autonomy.level.min(household.most);
        let words = format!("Personal: {}. Shared: {}.", name(level), name(household.shared.level).to_lowercase());
        let change = Button::new("change", "Change").on_click(|_, _, cx| go_to(MIND.id, cx));
        let icon = Icon::Shield.size(px(20.)).text_color(cx.style().colors.accent_text);
        let mine_earned = ideas.has_earned_more && household.most >= Autonomy::HelpsOut;
        let all_earned = ideas.household_has_earned_more && is_in_charge;
        Card::new()
            .flush()
            .child(row(icon, "Autonomy", words, vec![change.into_any_element()], true, cx))
            .children(mine_earned.then(|| self.offer(Whose::Mine, cx)))
            .children((all_earned && !mine_earned).then(|| self.offer(Whose::Household, cx)))
            .into_any_element()
    }

    fn settings(&self, ideas: &Ideas, cx: &Context<Self>) -> AnyElement {
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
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
        let choice = if is_in_charge {
            self.level("shared", shared, Autonomy::WorksFreely, cx, |this, level, cx| {
                this.choose(Whose::Household, |settings| settings.level = level, cx);
            })
        } else {
            div().text_body(&cx.style()).text_color(c.text_secondary).child(name(shared)).into_any_element()
        };
        let shared = row(icon(Icon::Home), "Shared", about_shared(shared), vec![choice], false, cx);

        let most = is_in_charge.then(|| {
            let choice = self.level("most", household.most, Autonomy::WorksFreely, cx, |this, level, cx| {
                let Some(ideas) = this.ideas.ready() else { return };
                this.choose_for_everyone(HouseholdAutonomy { most: level, ..ideas.household.clone() }, cx);
            });
            let words = "The highest level that people at home can choose for themselves";
            row(icon(Icon::Shield), "Maximum level", words, vec![choice], false, cx)
        });

        let (mine_earned, all_earned) = (ideas.has_earned_more, is_in_charge && ideas.household_has_earned_more);
        Card::new()
            .flush()
            .child(mine)
            .children((mine_earned && household.most >= Autonomy::HelpsOut).then(|| self.offer(Whose::Mine, cx)))
            .children(self.areas(Whose::Mine, level, autonomy, true, cx))
            .child(shared)
            .children(all_earned.then(|| self.offer(Whose::Household, cx)))
            .children(self.areas(Whose::Household, household.shared.level, &household.shared, is_in_charge, cx))
            .children(most)
            .children(self.access.iter().cloned())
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
        let names = levels.iter().map(|level| Picked::from(name(*level)).note(about(*level))).collect();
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
            .child(div().text_caption(&style).child("Allowed without asking"))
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

impl Render for HowMuch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Something went wrong").text(words));
        let shown = self.ideas.show(cx, |ideas| match self.can_change {
            true => self.settings(ideas, cx),
            false => self.in_short(ideas, cx),
        });
        div().flex().flex_col().gap(px(10.)).children(trouble).child(shown)
    }
}
