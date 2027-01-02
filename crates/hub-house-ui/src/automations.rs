//! What the house does by itself: all of it in a list, and one of them with everything that explains it: what people can
//! set, what each rule is doing and why, what happened, the code to read, and the way back to an earlier version.
//!
//! Nobody writes code here. People tell the assistant what they want, and it changes the automation.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Div, Entity, Role, SharedString, Task, Window, div, px};
use hub_app::{
    Account, AskHub, HomePeople, Loaded, could_not_load, failure, keep, on_change_of, seen_by,
    words::{self, ClockAt},
};
use hub_client::protocol::{
    Audience, Role as InTheHome,
    house::{
        AUTOMATIONS, AUTOMATIONS_NOW, AskPreview, Automation, AutomationInside, AutomationState, AutomationTest,
        AutomationVersion, Device, DeviceKind, Preview, Reason, RuleNow, SaveAutomation,
    },
};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Kind, Notice, PAGE_EDGE, Reachable, Scrolls, StyledText, Sure, Tone,
    motion::Appears, on_off, progress_ring, region, section, section_with, smooth, wide,
};
use hub_views::house::automations as told;
use jiff::Timestamp;
use uuid::Uuid;

use crate::{heating, import::Waiting, preview, scene, state::House, tile::Tiles, weekly};

pub const AUTOMATION: &str = "automation";

/// The page doesn't get wider than this.
const WIDEST: f32 = 1040.;
/// With less room, everything is below each other.
const BESIDE: f32 = 760.;
/// So much of what happened last, and so many versions.
const LAST: usize = 12;
/// How deep it goes into why something is so. What is below that is for the assistant.
const DEEPEST: usize = 3;

/// All of them, for every window that shows some.
pub struct AllAutomations {
    all: Loaded<Vec<Automation>>,
    /// What somebody has just turned on or off, until the hub has answered.
    wanted: HashMap<Uuid, bool>,
    trouble: Option<(Uuid, SharedString)>,
}

impl AllAutomations {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let fetch = |session: hub_client::Session| async move { session.automations().await };
            Loaded::follow(cx, &[AUTOMATIONS, AUTOMATIONS_NOW], |this: &mut Self| &mut this.all, fetch);
            Self { all: Loaded::Loading, wanted: HashMap::new(), trouble: None }
        })
    }

    /// How many there are. None until the hub has said it, and if it knows of no such thing.
    pub fn count(&self) -> Option<usize> {
        self.all.ready().map(Vec::len)
    }

    /// Those whose names have all of these words.
    pub fn find(&self, words: &str) -> Vec<&Automation> {
        let asked: Vec<&str> = words.split_whitespace().collect();
        let is_it = |one: &&Automation| {
            let name = one.name.to_lowercase();
            !asked.is_empty() && asked.iter().all(|word| name.contains(word))
        };
        self.all.ready().into_iter().flatten().filter(is_it).collect()
    }

    pub fn get(&self, id: Uuid) -> Option<&Automation> {
        self.all.ready()?.iter().find(|one| one.id == id)
    }

    /// Whether some are for everyone at home and others aren't.
    pub fn differ(&self) -> bool {
        self.all.ready().is_some_and(|all| all.iter().any(|one| one.audience != Audience::Home))
    }

    /// The one that is called this in code.
    pub fn in_file(&self, file: &str) -> Option<&Automation> {
        self.all.ready()?.iter().find(|one| one.file == file)
    }

    /// Those that use a device or have made it.
    pub fn about(&self, device: Uuid) -> Vec<&Automation> {
        let is_about = |one: &&Automation| one.uses.contains(&device) || one.makes.contains(&device);
        self.all.ready().into_iter().flatten().filter(is_about).collect()
    }

    fn is_on(&self, one: &Automation) -> bool {
        self.wanted.get(&one.id).copied().unwrap_or(one.state != AutomationState::Off)
    }

    fn turn(&mut self, id: Uuid, is_on: bool, cx: &mut Context<Self>) {
        self.wanted.insert(id, is_on);
        self.trouble = None;
        cx.notify();
        let why = if is_on { "Turned on" } else { "Turned off" };
        let change = SaveAutomation { id: Some(id), is_on: Some(is_on), why: why.into(), ..SaveAutomation::default() };
        let session = Account::session(cx);
        cx.ask(async move { session.save_automation(&change).await }, move |this, answer, cx| {
            this.wanted.remove(&id);
            match answer {
                Ok(saved) => match saved.automation {
                    Some(new) => {
                        let known = this.all.ready_mut().and_then(|all| all.iter_mut().find(|one| one.id == id));
                        if let Some(known) = known {
                            *known = new;
                        }
                    }
                    None => {
                        let first = saved.checked.mistakes.first().map(|mistake| mistake.words.clone());
                        let words = first.unwrap_or_else(|| "There is a mistake in it".into());
                        this.trouble = Some((id, format!("Couldn't turn it on. {words}").into()));
                    }
                },
                Err(error) => this.trouble = Some((id, failure(&error, cx))),
            }
            cx.notify();
        })
        .detach();
    }
}

/// Whether this person decides about it. Children see what the house does, and only change what is their own.
fn may_change(one: &Automation, cx: &App) -> bool {
    one.audience != Audience::Home || cx.global::<Account>().me.role != InTheHome::Child
}

/// Opens the window that the hub wrote this automation from. None for one that somebody has asked for in words.
fn window_for(automation: Uuid, cx: &mut App) -> Option<Button> {
    let house = House::of(cx);
    if let Some(room) = house.read(cx).heated_by(automation) {
        let edit = Button::new("heating", "Edit heating and cooling").icon(Icon::Named("thermostat"));
        return heating::may_set(cx)
            .then(|| edit.on_click(move |_, window, cx| heating::open(room, None, window, cx)));
    }
    let scene = house.read(cx).scene(automation).cloned()?;
    let edit = Button::new("scene", "Edit scene").icon(Icon::Edit);
    scene::may_make(cx).then(|| edit.on_click(move |_, window, cx| scene::edit(scene.clone(), window, cx)))
}

fn switch(one: &Automation, cx: &mut App) -> Option<AnyElement> {
    if !may_change(one, cx) {
        return None;
    }
    let (all, id) = (AllAutomations::of(cx), one.id);
    let is_on = all.read(cx).is_on(one);
    let turn = move |on: bool, _: &mut Window, cx: &mut App| all.update(cx, |all, cx| all.turn(id, on, cx));
    let key = SharedString::from(format!("turn {id}"));
    Some(on_off(key, one.name.clone(), is_on, cx, turn).into_any_element())
}

/// Asks for something new, in a chat.
pub fn ask_for_new(cx: &mut App) {
    hub_chat_ui::write_about("Create an automation: ".into(), cx);
}

/// All of them below each other. `open` shows one.
pub fn list(open: impl Fn(Uuid, &mut Window, &mut App) + Clone + 'static, cx: &mut App) -> AnyElement {
    let state = AllAutomations::of(cx);
    let all = match &state.read(cx).all {
        Loaded::Ready(all) => all.clone(),
        Loaded::Failed(words) => {
            return could_not_load("Couldn't load the automations", words.clone()).into_any_element();
        }
        Loaded::Loading => {
            let ring = progress_ring("loading", px(28.), cx);
            return div().flex().justify_center().p(px(28.)).child(ring).into_any_element();
        }
    };
    let waiting = Waiting::list(cx);
    if all.is_empty() {
        return match waiting {
            Some(waiting) => column().child(waiting).appears("automations").into_any_element(),
            None => nothing(cx),
        };
    }
    let (trouble, differ) = (state.read(cx).trouble.clone(), state.read(cx).differ());
    let rows: Vec<_> = all
        .iter()
        .map(|one| {
            let trouble = trouble.as_ref().filter(|(id, _)| *id == one.id).map(|(_, words)| words.clone());
            row(one, differ, trouble, open.clone(), cx)
        })
        .collect();
    column()
        .child(Card::new().flush().children([div().p(px(4.)).flex().flex_col().gap(px(2.)).children(rows)]))
        .children(waiting)
        .appears("automations")
        .into_any_element()
}

pub fn column() -> Div {
    div().w_full().max_w(px(760.)).mx_auto().flex().flex_col().gap(px(12.))
}

fn row(
    one: &Automation,
    with_audience: bool,
    trouble: Option<SharedString>,
    open: impl Fn(Uuid, &mut Window, &mut App) + 'static,
    cx: &mut App,
) -> AnyElement {
    let (style, id) = (cx.style(), one.id);
    let c = &style.colors;
    let is_broken = one.state == AutomationState::Broken;
    let last = one.ran_at.map(|at| format!("Last run {}", words::ago(at)));
    let seen = with_audience.then(|| seen_by(one.audience, cx).to_string());
    let state =
        matches!(one.state, AutomationState::Broken | AutomationState::Unknown).then(|| told::state_of(one).into());
    let line = [state, last, seen].into_iter().flatten().collect::<Vec<String>>().join(" · ");
    let problem = trouble.or(one.problem.clone().map(Into::into));
    div()
        .id(SharedString::from(format!("automation {id}")))
        .role(Role::Button)
        .aria_label(format!("{}. {}", one.name, told::state_of(one)))
        .flex()
        .items_center()
        .gap(px(14.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(9.))
        .hover(|this| this.bg(c.subtle_hover))
        .reachable(cx)
        .on_click(move |_: &ClickEvent, window, cx| open(id, window, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_strong(&style).child(one.name.clone()))
                .when(!one.about.is_empty(), |this| {
                    this.child(div().text_body(&style).text_color(c.text_secondary).child(one.about.clone()))
                })
                .when(!line.is_empty(), |this| {
                    this.child(
                        div().text_caption(&style).when(is_broken, |this| this.text_color(c.critical)).child(line),
                    )
                })
                .children(problem.map(|problem| div().text_caption(&style).text_color(c.critical).child(problem))),
        )
        // Turning it off is not opening it.
        .children(switch(one, cx).map(|switch| {
            div()
                .id(SharedString::from(format!("switch {id}")))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(switch)
        }))
        .into_any_element()
}

/// Before there is one, a few that many homes have.
fn nothing(cx: &App) -> AnyElement {
    const IDEAS: [(&str, &str); 3] = [
        ("Turn the lights off at night", "Create an automation that turns off all lights at night."),
        ("Warm the home before we get up", "Create an automation that warms up the home before we get up."),
        ("Tell us when the washing is done", "Create an automation that tells us when the washing machine is done."),
    ];
    let style = cx.style();
    let ideas = IDEAS.into_iter().enumerate().map(|(index, (name, ask))| {
        Button::new(("idea", index), name)
            .icon(Icon::Assistant)
            .on_click(move |_, _, cx| hub_chat_ui::ask(ask.into(), cx))
    });
    let words =
        "Tell the assistant what your home should do automatically. It writes the automation and keeps it working.";
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .pt(px(56.))
        .px(px(28.))
        .child(div().text_title(&style).child("No automations"))
        .child(
            div().max_w(px(420.)).text_center().text_body(&style).text_color(style.colors.text_secondary).child(words),
        )
        .child(div().pt(px(14.)).flex().flex_col().items_center().gap(px(8.)).children(ideas))
        .appears("no automations")
        .into_any_element()
}

/// Everything about one of them.
pub struct AutomationPage {
    id: Uuid,
    inside: Loaded<AutomationInside>,
    /// The rules whose reasons somebody wants to see.
    unfolded: HashSet<usize>,
    with_code: bool,
    /// The tests that are in its code, and how they went.
    tests: Loaded<Vec<AutomationTest>>,
    /// What it did with the last days, and what earlier versions would have done, for those that somebody looks at.
    previews: HashMap<Shown, Loaded<Preview>>,
    /// Its settings, as they are in the previews.
    set: Vec<Set>,
    replays: Task<()>,
    trouble: Option<SharedString>,
}

/// A setting and what it is set to.
type Set = (Uuid, Option<bool>, Option<f64>, Option<String>);

/// What a preview is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Shown {
    Now,
    Version(Uuid),
}

impl AutomationPage {
    pub fn new(id: Uuid, cx: &mut Context<Self>) -> Self {
        let (all, house) = (AllAutomations::of(cx), House::of(cx));
        cx.observe(&all, |_, _, cx| cx.notify()).detach();
        cx.observe(&house, |this: &mut Self, _, cx| {
            this.replay(cx);
            cx.notify();
        })
        .detach();
        let fetch = Loaded::fetcher(
            |this: &mut Self| &mut this.inside,
            move |session| async move { session.automation(id).await },
        );
        cx.observe_self(|this, cx| {
            if let Loaded::Ready(inside) = &this.inside {
                House::of(cx).update(cx, |house, cx| house.knows_own(this.id, &inside.own, cx));
            }
        })
        .detach();
        fetch(cx);
        on_change_of(cx, vec![AUTOMATIONS.into(), AUTOMATIONS_NOW.into()], move |_: &mut Self, cx| fetch(cx));
        let run_tests = Loaded::fetcher(
            |this: &mut Self| &mut this.tests,
            move |session| async move { session.automation_tests(id).await },
        );
        run_tests(cx);
        on_change_of(cx, vec![AUTOMATIONS.into()], move |_: &mut Self, cx| run_tests(cx));
        // What was compared with the old version isn't true any more.
        on_change_of(cx, vec![AUTOMATIONS.into()], |this: &mut Self, cx| {
            this.previews.clear();
            cx.notify();
        });
        Self {
            id,
            inside: Loaded::Loading,
            unfolded: HashSet::new(),
            with_code: false,
            tests: Loaded::Loading,
            previews: HashMap::new(),
            set: Vec::new(),
            replays: Task::ready(()),
            trouble: None,
        }
    }

    fn settings(&self, cx: &mut App) -> Vec<Set> {
        let Loaded::Ready(inside) = &self.inside else { return Vec::new() };
        let house = House::of(cx).read(cx);
        let of = |device: &Device| (device.id, device.is_on, device.target, device.mode.clone());
        let made = inside.automation.makes.iter().filter_map(|id| house.device(*id));
        made.filter(|device| device.kind == DeviceKind::Setting).map(|device| of(&device)).collect()
    }

    /// Whoever changes a setting while the last days are open sees at once what that would have done to them.
    fn replay(&mut self, cx: &mut Context<Self>) {
        /// Most people press several times until it is right.
        const PAUSE: Duration = Duration::from_millis(500);
        let set = self.settings(cx);
        if self.previews.is_empty() || set == self.set {
            return;
        }
        self.set = set;
        self.replays = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                let shown: Vec<Shown> = this.previews.keys().copied().collect();
                shown.into_iter().for_each(|shown| this.load_preview(shown, cx));
            });
        });
    }

    pub fn id(&self) -> Uuid {
        self.id
    }

    /// What it does for people, who changed it last, and what is wrong with it.
    fn about(&self, inside: &AutomationInside, cx: &mut Context<Self>) -> Div {
        let (style, one) = (cx.style(), &inside.automation);
        let c = &style.colors;
        let all = AllAutomations::of(cx);
        let is_on = all.read(cx).is_on(one);
        let trouble = all.read(cx).trouble.as_ref().filter(|(id, _)| *id == self.id).map(|(_, words)| words.clone());
        let changed = by(one.changed_by, one.by_assistant, cx);
        let clock = ClockAt::zone(inside.time_zone.as_deref());
        let line = format!("Changed {} by {changed}", clock.ago(one.changed_at));
        let elsewhere = clock
            .is_other()
            .then(|| format!("Times are in the home's time zone. It's {} there now.", clock.time(Timestamp::now())));
        let problem = trouble.or(self.trouble.clone()).or(one.problem.clone().map(Into::into)).map(|problem| {
            let ask = format!("The automation “{}” has a problem: {problem} Find out why and fix it.", one.name);
            let fix = Button::new("fix", "Fix with AI").icon(Icon::Assistant).kind(Kind::Subtle);
            let title = if one.state == AutomationState::Broken { "Not working" } else { "Something went wrong" };
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(Notice::new(Tone::Caution, title).text(problem))
                .child(div().flex().child(fix.on_click(move |_, _, cx| hub_chat_ui::ask(ask.clone(), cx))))
        });
        let state = if is_on { told::state_of(one) } else { "Off" };
        let name = one.name.clone();
        let change = Button::new("change", "Change with AI").icon(Icon::Assistant).on_click(move |_, _, cx| {
            hub_chat_ui::write_about(format!("Change the automation “{name}”: "), cx);
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                Card::new().children([div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().text_reading(&style).child(match one.about.is_empty() {
                                true => one.name.clone(),
                                false => one.about.clone(),
                            }))
                            .child(div().text_caption(&style).child(line))
                            .children(elsewhere.map(|words| div().text_caption(&style).child(words))),
                    )
                    .child(div().flex_none().text_body(&style).text_color(c.text_secondary).child(state))
                    .children(switch(one, cx))]),
            )
            .children(problem)
            .when(may_change(one, cx), |this| {
                this.child(div().flex().flex_wrap().gap(px(8.)).children(window_for(self.id, cx)).child(change))
            })
    }

    /// The values that people set, and the devices that only exist because of it.
    fn makes(&self, title: &'static str, ids: &[Uuid], cx: &mut Context<Self>) -> Option<Div> {
        let house = House::of(cx).read(cx);
        let devices: Vec<Device> = ids.iter().filter_map(|id| house.device(*id)).collect();
        (!devices.is_empty()).then(|| section(title, "", cx).child(Tiles::new(title, devices)))
    }

    /// What each rule is doing, and why.
    fn rules(&self, inside: &AutomationInside, cx: &mut Context<Self>) -> Option<Div> {
        let clock = ClockAt::zone(inside.time_zone.as_deref());
        let rows: Vec<_> =
            inside.rules.iter().enumerate().map(|(index, rule)| self.rule(index, rule, &clock, cx)).collect();
        let card = Card::new().flush().children([div().p(px(4.)).flex().flex_col().children(rows)]);
        (!inside.rules.is_empty()).then(|| section("Rules", "", cx).child(card))
    }

    fn rule(&self, index: usize, rule: &RuleNow, clock: &ClockAt, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let reasons: Vec<&Reason> =
            rule.because.iter().chain(rule.keeps.iter().flat_map(|keeps| &keeps.because)).collect();
        let is_open = self.unfolded.contains(&index);
        let ran = match (rule.times, rule.started_at) {
            (0, _) => None,
            (_, Some(at)) => Some(format!("Last run {}", clock.ago(at))),
            (_, None) => None,
        };
        let since = rule.keeps.as_ref().and_then(|keeps| keeps.since);
        let since = since.map(|since| format!("Since {}", clock.since(since)));
        let next = told::next_change(rule, region(), |at| clock.when(at));
        let next = next.or_else(|| Some(format!("Next run: {}", clock.when(told::next_run(rule)?))));
        let line = [ran, since, next].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let device = rule.keeps.as_ref().and_then(|keeps| House::of(cx).read(cx).device(keeps.device?));
        let by_hand = device.and_then(|device| {
            let by_hand = device.details.by_hand.filter(|by_hand| told::is_about(rule, by_hand))?;
            let until = by_hand.until.map_or_else(|| "the next change".into(), |until| clock.time(until));
            let how = by_hand.by.map_or_else(
                || "manually".into(),
                |by| {
                    let all = AllAutomations::of(cx);
                    let name = by.file.and_then(|file| Some(all.read(cx).in_file(&file)?.name.clone()));
                    name.map_or_else(|| "by another automation".into(), |name| format!("by “{name}”"))
                },
            );
            Some(format!("{} is set {how} until {until}", device.name))
        });
        let mut lines = Vec::new();
        if is_open {
            because(&reasons, 0, clock, &mut lines, cx);
        }
        let has_reasons = !reasons.is_empty();
        div()
            .id(("rule", index))
            .role(Role::Button)
            .aria_label(format!("{}: {}", told::rule(rule, region()), told::doing(rule, region())))
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(8.))
            .py(px(7.))
            .rounded(px(7.))
            .when(has_reasons, |this| {
                this.hover(|this| this.bg(c.subtle_hover)).reachable(cx).on_click(cx.listener(move |this, _, _, cx| {
                    if !this.unfolded.remove(&index) {
                        this.unfolded.insert(index);
                    }
                    cx.notify();
                }))
            })
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .child(div().flex_1().min_w_0().text_body(&style).child(told::rule(rule, region())))
                    .child(div().flex_none().text_strong(&style).child(told::doing(rule, region()))),
            )
            .when(!line.is_empty(), |this| this.child(div().text_caption(&style).child(line)))
            .children(told::decided_by(rule).map(|words| div().text_caption(&style).text_color(c.text).child(words)))
            .children(by_hand.map(|words| div().text_caption(&style).text_color(c.text).child(words)))
            .children(
                rule.problem.clone().map(|problem| div().text_caption(&style).text_color(c.critical).child(problem)),
            )
            .child(
                smooth(SharedString::from(format!("why {index}"))).children(
                    (!lines.is_empty()).then(|| div().pt(px(4.)).flex().flex_col().gap(px(2.)).children(lines)),
                ),
            )
            .into_any_element()
    }

    fn did(&self, inside: &AutomationInside, cx: &mut Context<Self>) -> Option<Div> {
        let (style, clock) = (cx.style(), ClockAt::zone(inside.time_zone.as_deref()));
        let rows = inside.did.iter().take(LAST).map(|did| {
            let (what, says) = told::did(did, region());
            div()
                .px(px(8.))
                .py(px(5.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.))
                        .child(div().flex_1().min_w_0().truncate().text_body(&style).child(what))
                        .child(div().flex_none().text_caption(&style).child(clock.when(did.at))),
                )
                .child(
                    div()
                        .text_caption(&style)
                        .when(did.is_problem, |this| this.text_color(style.colors.critical))
                        .child(says),
                )
        });
        let card = Card::new().flush().children([div().p(px(4.)).flex().flex_col().children(rows)]);
        (!inside.did.is_empty()).then(|| section("Activity", "", cx).child(card))
    }

    /// For whoever wants to know exactly. It is only for reading.
    fn code(&self, inside: &AutomationInside, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let toggle = Button::new("code", if self.with_code { "Hide code" } else { "Show code" })
            .kind(Kind::Subtle)
            .unfolds(self.with_code)
            .on_click(cx.listener(|this, _, _, cx| {
                this.with_code = !this.with_code;
                cx.notify();
            }));
        let mistakes = inside.mistakes.iter().map(|mistake| {
            let line = if mistake.line > 0 { format!("Line {}: ", mistake.line) } else { String::new() };
            div().text_caption(&style).text_color(style.colors.critical).child(format!("{line}{}", mistake.words))
        });
        let mistakes: Vec<_> = mistakes.collect();
        let shown = self.with_code.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .px(px(12.))
                        .text_caption(&style)
                        .child("This is TypeScript. To change it, tell the assistant what you want."),
                )
                .child(Card::new().child(hub_chat_ui::code(
                    inside.code.trim_end(),
                    "typescript",
                    "automation code",
                    cx,
                )))
        });
        section_with("Code", "", Some(toggle), cx).children(mistakes).child(smooth("code unfolds").children(shown))
    }

    /// Shows or hides what it did with the last days, or what a version would have done.
    fn preview(&mut self, shown: Shown, cx: &mut Context<Self>) {
        if self.previews.remove(&shown).is_none() {
            self.previews.insert(shown, Loaded::Loading);
            self.set = self.settings(cx);
            self.load_preview(shown, cx);
        }
        cx.notify();
    }

    /// What is there already stays until the answer comes.
    fn load_preview(&mut self, shown: Shown, cx: &mut Context<Self>) {
        let Loaded::Ready(inside) = &self.inside else { return };
        let code = match shown {
            Shown::Now => None,
            Shown::Version(id) => {
                inside.versions.iter().find(|version| version.id == id).map(|version| version.code.clone())
            }
        };
        let session = Account::session(cx);
        let ask = AskPreview { id: Some(self.id), code, is_on: Some(true), ..AskPreview::default() };
        cx.ask(async move { session.preview_automation(&ask).await }, move |this, answer, cx| {
            // Somebody may have closed it meanwhile.
            if let Some(preview) = this.previews.get_mut(&shown) {
                *preview = match answer {
                    Ok(answer) => Loaded::Ready(answer),
                    Err(error) => Loaded::Failed(failure(&error, cx)),
                };
            }
            cx.notify();
        })
        .detach();
    }

    fn previewed(&self, shown: Shown, names: Option<preview::Names>, cx: &App) -> Option<AnyElement> {
        let style = cx.style();
        Some(match self.previews.get(&shown)? {
            Loaded::Loading => {
                let words =
                    div().text_body(&style).text_color(style.colors.text_secondary).child("Replaying the last 7 days");
                let ring = progress_ring("preview", px(16.), cx);
                div().flex().items_center().gap(px(10.)).child(ring).child(words).into_any_element()
            }
            Loaded::Failed(words) => {
                Notice::new(Tone::Caution, "Couldn't load the preview").text(words.clone()).into_any_element()
            }
            Loaded::Ready(preview) => preview::draw(preview, names, cx).into_any_element(),
        })
    }

    /// What it does on real days. That says more than any rule.
    fn days(&self, inside: &AutomationInside, cx: &mut Context<Self>) -> Option<Div> {
        let is_shown = self.previews.contains_key(&Shown::Now);
        let toggle = Button::new("days", if is_shown { "Hide" } else { "Show" })
            .kind(Kind::Subtle)
            .unfolds(is_shown)
            .on_click(cx.listener(|this, _, _, cx| this.preview(Shown::Now, cx)));
        let shown = self.previewed(Shown::Now, None, cx).map(|shown| Card::new().child(shown));
        let can_run = inside.automation.state != AutomationState::Unknown;
        can_run.then(|| {
            section_with("Last 7 days", "What this automation would have done", Some(toggle), cx)
                .child(smooth("days unfold").children(shown))
        })
    }

    /// What it should do, in sentences, and whether it does. Most automations are too simple to need any.
    fn tests(&self, inside: &AutomationInside, cx: &mut Context<Self>) -> Option<Div> {
        let style = cx.style();
        let c = &style.colors;
        let Loaded::Ready(tests) = &self.tests else { return None };
        let row =
            |test: &AutomationTest| {
                let (icon, color, says) = match &test.problem {
                    None => (Icon::Check, c.added, "Passed"),
                    Some(_) => (Icon::Warning, c.waiting_text, "Failed"),
                };
                div()
                    .flex()
                    .gap(px(10.))
                    .px(px(8.))
                    .py(px(6.))
                    .child(
                        div()
                            .id(SharedString::from(format!("{says}: {}", test.words)))
                            .role(Role::Image)
                            .aria_label(says)
                            .flex_none()
                            .pt(px(3.))
                            .child(icon.size(px(14.)).text_color(color)),
                    )
                    .child(div().flex_1().min_w_0().child(div().text_body(&style).child(test.words.clone())).children(
                        test.problem.as_ref().map(|problem| {
                            div().text_caption(&style).text_color(c.critical).child(told::failed(problem))
                        }),
                    ))
            };
        let failed = tests.iter().find(|test| test.problem.is_some());
        let fix = failed.map(|failed| {
            let ask = format!(
                "A test of the automation “{}” fails: “{}” Find out why and fix it.",
                inside.automation.name, failed.words
            );
            let fix = Button::new("fix test", "Fix with AI").icon(Icon::Assistant).kind(Kind::Subtle);
            div().flex().child(fix.on_click(move |_, _, cx| hub_chat_ui::ask(ask.clone(), cx)))
        });
        let rows = div().p(px(4.)).flex().flex_col().children(tests.iter().map(row));
        let words = "Run in a simulated home before each change is saved";
        (!tests.is_empty())
            .then(|| section("Tests", words, cx).child(Card::new().flush().children([rows])).children(fix))
    }

    fn versions(&self, inside: &AutomationInside, cx: &mut Context<Self>) -> Option<Div> {
        let (style, clock) = (cx.style(), ClockAt::zone(inside.time_zone.as_deref()));
        let is_free = may_change(&inside.automation, cx);
        let row = |(index, version): (usize, &AutomationVersion)| {
            let id = version.id;
            let who = by(version.by, version.by_assistant, cx);
            let restore = (index > 0 && is_free).then(|| {
                Button::new(("restore", index), "Restore").kind(Kind::Subtle).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.restore(id, cx);
                    },
                ))
            });
            let shown = Shown::Version(id);
            let is_other = index > 0 && version.code != inside.code;
            let compare = (is_other && is_free).then(|| {
                let is_shown = self.previews.contains_key(&shown);
                Button::new(("compare", index), "Compare")
                    .kind(Kind::Subtle)
                    .unfolds(is_shown)
                    .on_click(cx.listener(move |this, _, _, cx| this.preview(shown, cx)))
            });
            let names = preview::Names { before: "Now", after: "With this version" };
            let compared = self.previewed(shown, Some(names), cx).map(|shown| div().pt(px(8.)).pb(px(6.)).child(shown));
            let why = if version.why.is_empty() { "Changed".into() } else { version.why.clone() };
            let when = format!("{} by {who}", clock.when(version.at));
            let line = div().child(div().text_body(&style).child(why)).child(div().text_caption(&style).child(when));
            let buttons = (compare.is_some() || restore.is_some())
                .then(|| div().ml(px(-10.)).pt(px(2.)).flex().gap(px(4.)).children(compare).children(restore));
            let below = smooth(SharedString::from(format!("compare {index}"))).children(compared);
            div().px(px(8.)).py(px(5.)).child(line).children(buttons).child(below)
        };
        let rows: Vec<_> = inside.versions.iter().take(LAST).enumerate().map(row).collect();
        let card = Card::new().flush().children([div().p(px(4.)).flex().flex_col().children(rows)]);
        (inside.versions.len() > 1).then(|| section("Version history", "", cx).child(card))
    }

    fn restore(&mut self, version: Uuid, cx: &mut Context<Self>) {
        self.trouble = None;
        let session = Account::session(cx);
        cx.ask(async move { session.restore_automation(version).await }, |this, answer, cx| {
            if let Err(error) = answer {
                this.trouble = Some(failure(&error, cx));
            }
            cx.notify();
        })
        .detach();
    }

    /// Asks before it's gone, with what goes along.
    pub fn delete(&self, window: &mut Window, cx: &mut App) {
        let Loaded::Ready(inside) = &self.inside else { return };
        let (id, name) = (self.id, inside.automation.name.clone());
        let words = match inside.automation.makes.is_empty() {
            true => "You can restore it in Activity.",
            false => "Its settings and virtual devices are deleted, too. You can restore it in Activity.",
        };
        let act = move |cx: &mut App| {
            let session = Account::session(cx);
            AllAutomations::of(cx).update(cx, |_, cx| {
                cx.ask(
                    async move { session.delete_automation(id).await },
                    move |this: &mut AllAutomations, answer, cx| {
                        if let Err(error) = answer {
                            this.trouble = Some((id, failure(&error, cx)));
                            cx.notify();
                        }
                    },
                )
                .detach();
            });
        };
        Sure::ask(format!("Delete “{name}”?"), words, "Delete", "Cancel", act, window, cx);
    }
}

/// One of them between other things, such as on a page of the wiki: what it is for, what it is doing, and its code.
pub struct Glance {
    id: Uuid,
    inside: Loaded<AutomationInside>,
    with_code: bool,
}

impl Glance {
    pub fn new(id: Uuid, with_code: bool, cx: &mut Context<Self>) -> Self {
        let all = AllAutomations::of(cx);
        cx.observe(&all, |_, _, cx| cx.notify()).detach();
        let fetch = Loaded::fetcher(
            |this: &mut Self| &mut this.inside,
            move |session| async move { session.automation(id).await },
        );
        fetch(cx);
        on_change_of(cx, vec![AUTOMATIONS.into(), AUTOMATIONS_NOW.into()], move |_: &mut Self, cx| fetch(cx));
        Self { id, inside: Loaded::Loading, with_code }
    }

    fn rules(inside: &AutomationInside, cx: &App) -> Vec<Div> {
        let style = cx.style();
        let row = |rule: &RuleNow| {
            div()
                .flex()
                .items_baseline()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().text_body(&style).child(told::rule(rule, region())))
                .child(div().flex_none().text_strong(&style).child(told::doing(rule, region())))
        };
        inside.rules.iter().map(row).collect()
    }
}

impl Render for Glance {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let all = AllAutomations::of(cx);
        // Nobody finds out here which of both it is.
        let is_gone = all.read(cx).count().is_some() && all.read(cx).get(self.id).is_none();
        let words = |words: SharedString| div().p(px(14.)).text_body(&style).text_color(c.text_secondary).child(words);
        if is_gone {
            return words("This automation was deleted, or you don't have access to it.".into()).into_any_element();
        }
        let inside = match &self.inside {
            Loaded::Ready(inside) => inside.clone(),
            Loaded::Failed(why) => return words(why.clone()).into_any_element(),
            Loaded::Loading => {
                return div().p(px(14.)).child(progress_ring("loading", px(20.), cx)).into_any_element();
            }
        };
        let (one, id) = (&inside.automation, self.id);
        let is_broken = one.state == AutomationState::Broken;
        let state = div()
            .flex_none()
            .text_body(&style)
            .text_color(if is_broken { c.critical } else { c.text_secondary })
            .child(told::state_of(one));
        let head = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(Icon::Named(AUTOMATION).size(px(18.)).text_color(c.text_secondary))
            .child(div().flex_1().min_w_0().truncate().text_strong(&style).child(one.name.clone()))
            .child(state);
        let code = Button::new("code", if self.with_code { "Hide code" } else { "Show code" })
            .kind(Kind::Subtle)
            .unfolds(self.with_code)
            .on_click(cx.listener(|this, _, _, cx| {
                this.with_code = !this.with_code;
                cx.notify();
            }));
        let open = Button::new("open", "Open")
            .kind(Kind::Subtle)
            .on_click(move |_, _, cx| crate::page::show_automation(id, cx));
        let shown =
            self.with_code.then(|| hub_chat_ui::code(inside.code.trim_end(), "typescript", "automation code", cx));
        div()
            .w_full()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(head)
            .when(!one.about.is_empty(), |this| this.child(div().text_reading(&style).child(one.about.clone())))
            .children(
                one.problem.clone().map(|problem| div().text_caption(&style).text_color(c.critical).child(problem)),
            )
            .children(Self::rules(&inside, cx))
            .child(smooth("code unfolds").children(shown))
            .child(div().flex().gap(px(4.)).child(code).child(open))
            .into_any_element()
    }
}

/// “You”, “Anna” or “the assistant”.
fn by(person: Option<Uuid>, is_assistant: bool, cx: &App) -> String {
    let person = person.and_then(|person| HomePeople::who_did(person, cx));
    match (is_assistant, person) {
        (true, Some(person)) => format!("the assistant for {person}"),
        (true, None) => "the assistant".into(),
        (false, Some(person)) => person.to_owned(),
        (false, None) => "someone".into(),
    }
}

/// Why something is so, each reason below what it is for.
fn because(reasons: &[&Reason], deep: usize, clock: &ClockAt, lines: &mut Vec<AnyElement>, cx: &App) {
    let style = cx.style();
    for reason in reasons.iter().flat_map(|reason| told::named(reason)) {
        let (what, says) = told::reason(reason, region());
        let since = reason.since.map(|since| format!(" since {}", clock.since(since))).unwrap_or_default();
        let line = div()
            .pl(px(10. + 14. * deep as f32))
            .flex()
            .items_baseline()
            .gap(px(12.))
            .text_caption(&style)
            .child(div().flex_1().min_w_0().child(what))
            .child(div().flex_none().text_color(style.colors.text).child(format!("{says}{since}")));
        lines.push(line.into_any_element());
        lines.extend(reason.problem.as_ref().map(|problem| {
            let line = div().pl(px(10. + 14. * deep as f32)).text_caption(&style).text_color(style.colors.critical);
            line.child(problem.clone()).into_any_element()
        }));
        if deep + 1 < DEEPEST {
            because(&reason.because.iter().collect::<Vec<_>>(), deep + 1, clock, lines, cx);
        }
    }
}

impl Render for AutomationPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inside = match &self.inside {
            Loaded::Ready(inside) => inside.clone(),
            Loaded::Failed(words) => {
                return could_not_load("Couldn't load this automation", words.clone()).into_any_element();
            }
            Loaded::Loading => {
                let ring = progress_ring("loading", px(28.), cx);
                return div().size_full().flex().justify_center().p(px(28.)).child(ring).into_any_element();
            }
        };
        let is_wide = window.viewport_size().width > wide(BESIDE);
        let house = House::of(cx).read(cx);
        let is_setting = |id: &Uuid| house.device(*id).is_some_and(|device| device.kind == DeviceKind::Setting);
        let makes = &inside.automation.makes;
        let made = match (makes.iter().any(is_setting), makes.iter().all(is_setting)) {
            (_, true) => "Settings",
            (true, _) => "Settings and devices",
            _ => "Virtual devices",
        };
        let main = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(weekly::of_automation(self.id, cx).map(|times| section("Weekly schedule", "", cx).child(times)))
            .children(self.makes(made, &inside.automation.makes, cx))
            .children(self.rules(&inside, cx))
            .children(self.days(&inside, cx))
            .children(self.tests(&inside, cx))
            .children(self.makes("Uses", &inside.automation.uses, cx))
            .child(self.code(&inside, cx));
        let (did, versions) = (self.did(&inside, cx), self.versions(&inside, cx));
        // A new one has done nothing yet, and then everything else gets the room.
        let is_beside = is_wide && (did.is_some() || versions.is_some());
        let others = div().flex().flex_col().gap(px(14.)).children(did).children(versions);
        let below = match is_beside {
            true => div()
                .flex()
                .items_start()
                .gap(px(24.))
                .child(div().flex_1().min_w_0().child(main))
                .child(div().w(wide(320.)).flex_none().child(others)),
            false => div().flex().flex_col().gap(px(14.)).child(main).child(others),
        };
        let column = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .w_full()
            .max_w(px(WIDEST))
            .mx_auto()
            .child(self.about(&inside, cx))
            .child(below)
            .appears("automation");
        div()
            .id("automation")
            .size_full()
            .scrolls()
            .px(PAGE_EDGE)
            .pt(px(18.))
            .pb(px(32.))
            .child(column)
            .into_any_element()
    }
}
