//! What is going to happen with a device, why it starts when it does, and the window where somebody schedules a change.

use gpui_kit::component::date_picker::DatePickerState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Window, div, px};
use hub_app::{
    can_undo,
    moments::{now, said_of, timestamp, until},
};
use hub_client::protocol::house::{Command, Device, DeviceKind, Later};
use hub_ui::{
    ActiveStyle, Button, Choice, DateField, FormGroup, Icon, Kind, Notice, Picked, Slider, StyledText, Tone,
    close_dialog, date_state, dialog_buttons, dialog_content, form_block, form_row, open_dialog, region,
};
use hub_views::house::{
    self,
    later::{Plannable, about, becomes, out_of_reach, plannable, warming},
    step,
};
use jiff::{Timestamp, ToSpan};
use uuid::Uuid;

use crate::{
    automations::AllAutomations,
    history::Place,
    state::{House, act},
    weekly,
};

const WIDTH: f32 = 400.;

/// Everything that is going to happen with a device, and the way to add to that. None if nothing can be.
pub(crate) fn upcoming(device: &Device, place: Place, cx: &mut App) -> Option<AnyElement> {
    let style = cx.style();
    let later = &device.details.later;
    // How fast a room gets warm only matters for what comes, or for whoever wants to know everything.
    let pace = device.details.pace.as_ref().filter(|_| !later.is_empty() || place == Place::Page);
    let can_plan = !plannable(device).is_empty();
    let (weekly, every_week) = (weekly::list(device, cx), weekly::first(device, cx));
    if !can_plan && later.is_empty() && pace.is_none() && weekly.is_none() && every_week.is_none() {
        return None;
    }
    let is_own = House::of(cx).read(cx).is_own(device.id);
    let rows: Vec<_> = later.iter().enumerate().map(|(index, later)| row(device, index, later, is_own, cx)).collect();
    let of = device.clone();
    // Alone, they are more of the things that the device can do.
    let is_alone = later.is_empty() && weekly.is_none() && place != Place::Page;
    let schedule = can_plan.then(|| {
        let schedule = Button::new("schedule", "Schedule a change").icon(Icon::Clock);
        schedule.on_click(move |_, window, cx| open(&of, window, cx))
    });
    let has_buttons = schedule.is_some() || every_week.is_some();
    let buttons = div().flex().flex_wrap().gap(px(8.)).when(is_alone, |it| it.justify_center());
    let buttons = has_buttons.then(|| buttons.children(schedule).children(every_week));
    let cold = out_of_reach(device, region()).map(|words| Notice::new(Tone::Caution, "Not enough power").text(words));
    let pace = pace.map(|pace| div().text_caption(&style).child(warming(pace, region())));
    let title = (!rows.is_empty()).then(|| div().text_strong(&style).child("Upcoming"));
    let part = div().flex().flex_col().gap(px(8.)).children(title).children(rows).children(pace);
    Some(part.children(cold).children(buttons).children(weekly).into_any_element())
}

fn row(device: &Device, index: usize, later: &Later, is_own: bool, cx: &mut App) -> AnyElement {
    let style = cx.style();
    let (of, plan) = (device.clone(), later.clone());
    let cancel = later.is_planned.then(|| {
        let cancel = Button::icon_only(("cancel", index), Icon::Close, "Cancel this change").kind(Kind::Subtle);
        cancel.on_click(move |_, window, cx| {
            act(&of, plan.cancels(), window, cx);
            let (id, again) = (of.id, plan.command.clone().later(plan.at));
            if !is_own {
                can_undo(async move |session| session.use_device(id, &again, true).await, cx);
            }
        })
    });
    let name = later.automation.as_ref().or(device.details.made_by.as_ref());
    let all = AllAutomations::of(cx).read(cx);
    let name = name.and_then(|file| all.in_file(file)).map(|automation| automation.name.clone());
    let about = about(device, later, name.as_deref(), Timestamp::now(), until);
    let words = div()
        .flex()
        .items_baseline()
        .gap(px(10.))
        .child(div().flex_1().min_w_0().truncate().text_body(&style).child(becomes(device, &later.command, region())))
        .child(div().flex_none().text_body(&style).child(said_of(later.at)));
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div().flex_1().min_w_0().child(words).children(about.map(|about| div().text_caption(&style).child(about))),
        )
        .children(cancel)
        .into_any_element()
}

fn open(device: &Device, window: &mut Window, cx: &mut App) {
    let (title, device) = (format!("Schedule a change for {}", device.name), device.clone());
    open_dialog(title, px(WIDTH), move |window, cx| cx.new(|cx| Schedules::new(&device, window, cx)), window, cx);
}

struct Schedules {
    house: Entity<House>,
    id: Uuid,
    /// Which of the things that can be planned.
    chosen: usize,
    target: f64,
    level: f64,
    mode: usize,
    when: Entity<DatePickerState>,
}

impl Schedules {
    fn new(device: &Device, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe_in(&house, window, |this, house, window, cx| match house.read(cx).device(this.id) {
            Some(_) => cx.notify(),
            None => close_dialog(window, cx),
        })
        .detach();
        let when = date_state(true, window, cx);
        when.update(cx, |when, cx| {
            // The next full hour that isn't almost there already.
            let soon = now().saturating_add(90.minutes());
            when.set_date_time(soon.date().at(soon.hour(), 0, 0, 0), window, cx);
        });
        cx.observe(&when, |_, _, cx| cx.notify()).detach();
        let modes = &device.details.modes;
        let now = device.mode.as_ref().and_then(|now| modes.iter().position(|mode| mode == now));
        // Nobody plans what is so already.
        let mode = if now == Some(0) && modes.len() > 1 { 1 } else { 0 };
        let (target, level) = (device.target.unwrap_or_default(), device.level.unwrap_or(50.));
        Self { house, id: device.id, chosen: 0, target, level, mode, when }
    }

    fn at(&self, cx: &App) -> Option<Timestamp> {
        let at = timestamp(self.when.read(cx).date_time().start()?)?;
        (at > Timestamp::now()).then_some(at)
    }

    fn command(&self, device: &Device) -> Option<Command> {
        Some(match plannable(device).get(self.chosen)? {
            Plannable::Mode => Command::to("mode", device.details.modes.get(self.mode)?.clone()),
            Plannable::Target => Command::to("target", self.target),
            Plannable::Level => Command::to("level", self.level),
            Plannable::Plain(name) => Command::new(name),
        })
    }

    /// Where somebody says how warm, how far or which one.
    fn value(&self, what: Plannable, device: &Device, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        match what {
            Plannable::Plain(_) => None,
            Plannable::Mode => {
                let modes = device.details.modes.iter().map(|mode| Picked::from(house::plain(mode))).collect();
                let this = cx.entity();
                let label = if device.kind == DeviceKind::Setting { "Option" } else { "Mode" };
                let choice = Choice::new("mode", modes, Some(self.mode)).label(label).on_pick(move |index, _, cx| {
                    this.update(cx, |this, cx| {
                        this.mode = index;
                        cx.notify();
                    });
                });
                Some(choice.into_any_element())
            }
            Plannable::Level => {
                let this = cx.entity();
                let slide = move |share: f32, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| {
                        this.level = f64::from((share * 100.).round());
                        cx.notify();
                    });
                };
                let line = Slider::new("level", house::level(device.kind), self.level as f32 / 100., slide);
                Some(form_block().child(line.words(format!("{}%", self.level.round()))).into_any_element())
            }
            Plannable::Target => {
                let turn = |id: &'static str, icon: &'static str, words: &'static str, turns: f64| {
                    let device = Device { target: Some(self.target), ..device.clone() };
                    Button::icon_only(id, Icon::Named(icon), words).on_click(cx.listener(move |this, _, _, cx| {
                        this.target = step(&device, turns).to.as_f64().unwrap_or(this.target);
                        cx.notify();
                    }))
                };
                let number = house::measure(self.target, device.unit.as_deref(), region());
                let number = div().min_w(px(56.)).text_center().text_strong(&style).child(number);
                let (less, more) = (turn("less", "minus", "Decrease", -1.), turn("more", "add", "Increase", 1.));
                let stepper = div().flex().items_center().gap(px(8.)).child(less).child(number).child(more);
                let label = if device.kind == DeviceKind::Climate { "Temperature" } else { "Value" };
                Some(form_row(label, stepper, cx).into_any_element())
            }
        }
    }
}

impl Render for Schedules {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(device) = self.house.read(cx).device(self.id) else { return div() };
        let all = plannable(&device);
        let at = self.at(cx);
        let change = (all.len() > 1).then(|| {
            let (this, names) = (cx.entity(), all.iter().map(|one| Picked::from(one.name(&device))).collect());
            Choice::new("change", names, Some(self.chosen)).label("Change").on_pick(move |index, _, cx| {
                this.update(cx, |this, cx| {
                    this.chosen = index;
                    cx.notify();
                });
            })
        });
        let what = all.get(self.chosen).copied();
        let value = what.and_then(|what| self.value(what, &device, cx));
        let form = FormGroup::new().children(change).children(value).child(DateField::new(&self.when, "Date and time"));
        let form = match (at, what) {
            (None, _) => form.note("Choose a time in the future."),
            (Some(_), Some(Plannable::Target)) if device.details.pace.is_some() => {
                let work = if device.mode.as_deref() == Some("cool") { "Cooling" } else { "Heating" };
                form.note(format!("{work} starts before that, so that the room has this temperature in time."))
            }
            _ => form,
        };
        let command = self.command(&device).zip(at).map(|(command, at)| command.later(at));
        let needs = command.is_none().then_some("Select a date and time");
        let schedule = Button::new("save", "Schedule").primary().needs(needs).on_click(move |_, window, cx| {
            if let Some(command) = command.clone() {
                act(&device, command, window, cx);
                close_dialog(window, cx);
            }
        });
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let form = dialog_content(form, window, cx);
        div().flex().flex_col().gap(px(18.)).child(form).child(dialog_buttons(schedule, cancel, None, cx))
    }
}
