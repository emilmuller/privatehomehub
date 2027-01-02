//! What else is on the page of a device because it belongs to it, such as the fan speed, the presets and the frost
//! protection of a heat pump.

use gpui_kit::component::date_picker::DatePickerState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::moments::{timestamp, until};
use hub_client::protocol::house::{Command, Device, DeviceKind, Period};
use hub_ui::{
    ActiveStyle, Button, DateField, FormGroup, Icon, Kind, Notice, StyledText, Tone, close_dialog, date_state,
    dialog_buttons, dialog_content, form_block, form_row, on_off, open_dialog, region,
};
use hub_views::house::{self, Parts, explained, name_within};
use jiff::{Timestamp, ToSpan};
use serde_json::json;
use uuid::Uuid;

use crate::{
    air,
    arrange::named,
    controls::{self, at_once},
    scene,
    state::{House, act},
};

/// What people set most often, with pictures where there are some. Two airflows are beside each other.
pub fn settings(main: &Device, parts: &Parts, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let (mut all, mut narrow, mut plain) = (Vec::new(), Vec::new(), Vec::new());
    for part in &parts.settings {
        let name = name_within(part, main);
        match air::picture(part, name.clone(), &at_once(), window, cx) {
            Some(picture) if air::is_narrow(part) => narrow.push(div().flex_1().min_w_0().child(picture)),
            Some(picture) => all.push(picture),
            None => plain.extend(row(part, name, cx)),
        }
    }
    if !narrow.is_empty() {
        all.push(div().flex().gap(px(8.)).children(narrow).into_any_element());
    }
    if !plain.is_empty() {
        all.push(FormGroup::new().children(plain).into_any_element());
    }
    all
}

/// A setting in a line: its name, and what there is to choose or to set.
fn row(part: &Device, name: String, cx: &mut App) -> Option<AnyElement> {
    let acts = at_once();
    let level = (part.kind == DeviceKind::Fan).then(|| controls::level(part, &acts, &cx.style())).flatten();
    if let Some(level) = level {
        return Some(form_block().child(level).into_any_element());
    }
    let value = match controls::stepper(part, &acts, cx) {
        Some(stepper) => stepper.into_any_element(),
        None => controls::mode(part, &acts)?.into_any_element(),
    };
    Some(form_row(name, value, cx).into_any_element())
}

/// The presets that the device brings, those that people have made for it here, and the way to add one.
pub fn presets(main: &Device, parts: &Parts, cx: &mut App) -> Option<AnyElement> {
    let own = scene::only_for(main, cx);
    let may_save = !parts.settings.is_empty() && scene::may_make(cx);
    if parts.presets.is_empty() && own.is_empty() && !may_save {
        return None;
    }
    let style = cx.style();
    let given = parts.presets.iter().map(|preset| ((*preset).clone(), name_within(preset, main)));
    let chips = scene::named_scenes(given.chain(own.into_iter().map(|scene| (scene.clone(), scene.name))));
    let of = main.clone();
    let save = may_save.then(|| {
        Button::new("save-preset", "Save current settings")
            .icon(Icon::Add)
            .kind(Kind::Subtle)
            .on_click(move |_, window, cx| scene::open_for(&of, window, cx))
    });
    // A device with one setting, such as a lamp, has nothing that somebody would call a preset.
    let has_presets = !parts.presets.is_empty() || !parts.settings.is_empty();
    let title = div().text_strong(&style).child(if has_presets { "Presets" } else { "Scenes" });
    let part =
        div().flex().flex_col().gap(px(8.)).child(title).child(chips).children(save.map(|it| div().flex().child(it)));
    Some(part.into_any_element())
}

/// What the device does by itself, such as a frost protection, with its limits as long as it's on.
pub fn switches(main: &Device, parts: &Parts, cx: &mut App) -> Option<AnyElement> {
    let rows: Vec<AnyElement> =
        parts.switches.iter().flat_map(|(part, limits)| switch(main, part, limits, cx)).collect();
    (!rows.is_empty()).then(|| FormGroup::new().children(rows).into_any_element())
}

fn switch(main: &Device, part: &Device, limits: &[&Device], cx: &mut App) -> Vec<AnyElement> {
    let style = cx.style();
    let name = name_within(part, main);
    let period = part.details.period.as_ref().map(|period| house::period(period, Timestamp::now(), until));
    let words = period.or_else(|| explained(part, limits, region()));
    let is_on = part.is_on == Some(true);
    let of = part.clone();
    let value = match part.can("period") {
        true => set_period(part).into_any_element(),
        false => on_off(named("on", part.id), name.clone(), is_on, cx, move |on, window, cx| {
            act(&of, Command::new(if on { "on" } else { "off" }), window, cx);
        })
        .into_any_element(),
    };
    let about = div()
        .flex_1()
        .min_w_0()
        .child(div().text_body(&style).child(name))
        .children(words.map(|words| div().text_caption(&style).child(words)));
    let head = form_block().flex().items_center().gap(px(14.)).child(about).child(div().flex_none().child(value));
    let limits = limits.iter().filter(|_| is_on).filter_map(|limit| row(limit, name_within(limit, part), cx));
    let limits: Vec<_> = limits.collect();
    [head.into_any_element()].into_iter().chain(limits).collect()
}

/// The buttons for something that is on from one day to another.
fn set_period(part: &Device) -> Div {
    let is_set = part.details.period.is_some() || part.is_on == Some(true);
    let (of, ends) = (part.clone(), part.clone());
    let set = Button::new(named("set", part.id), if is_set { "Change" } else { "Set dates" })
        .on_click(move |_, window, cx| open(&of, window, cx));
    let end = is_set.then(|| {
        Button::icon_only(named("end", part.id), Icon::Close, "Turn off")
            .kind(Kind::Subtle)
            .on_click(move |_, window, cx| act(&ends, Command::new("off"), window, cx))
    });
    div().flex().items_center().gap(px(4.)).child(set).children(end)
}

/// What it measures and how it is, one line each.
pub fn facts(main: &Device, parts: &Parts, cx: &mut App) -> Option<AnyElement> {
    let is_worth_it = |fact: &&&Device| fact.what.as_deref() != Some("problem") && fact.reachable;
    let style = cx.style();
    let rows = parts.facts.iter().filter(is_worth_it).filter_map(|fact| {
        let how = house::how(fact, region());
        let how = div().text_body(&style).text_color(style.colors.text_secondary).child(how);
        (!house::says_nothing(fact)).then(|| form_row(name_within(fact, main), how, cx).into_any_element())
    });
    let rows: Vec<_> = rows.collect();
    (!rows.is_empty()).then(|| FormGroup::new().children(rows).into_any_element())
}

/// What is wrong with it, in the words of its maker.
pub fn fault(parts: &Parts) -> Option<Notice> {
    let fault = parts.fault()?;
    let words = fault.details.says.clone().unwrap_or_else(|| "The device reports a problem.".into());
    Some(Notice::new(Tone::Critical, "Device fault").text(words))
}

// From one day to another

const WIDTH: f32 = 400.;

fn open(part: &Device, window: &mut Window, cx: &mut App) {
    let (title, part) = (SharedString::from(part.name.clone()), part.clone());
    open_dialog(title, px(WIDTH), move |window, cx| cx.new(|cx| Dates::new(&part, window, cx)), window, cx);
}

struct Dates {
    house: Entity<House>,
    id: Uuid,
    from: Entity<DatePickerState>,
    until: Entity<DatePickerState>,
}

impl Dates {
    fn new(part: &Device, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe_in(&house, window, |this, house, window, cx| match house.read(cx).device(this.id) {
            Some(_) => cx.notify(),
            None => close_dialog(window, cx),
        })
        .detach();
        let now = hub_app::moments::now();
        let Period { from, until } = part.details.period.unwrap_or_default();
        let local = |at: Option<Timestamp>| Some(jiff::tz::TimeZone::system().to_datetime(at?));
        let from = local(from).unwrap_or(now);
        let until = local(until).unwrap_or_else(|| from.saturating_add(7.days()));
        let [from, until] = [from, until].map(|at| {
            let state = date_state(true, window, cx);
            state.update(cx, |state, cx| state.set_date_time(at.date().at(at.hour(), at.minute(), 0, 0), window, cx));
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            state
        });
        Self { house, id: part.id, from, until }
    }

    /// What to send, or what is wrong with the dates.
    fn command(&self, cx: &App) -> Result<Command, &'static str> {
        let at = |state: &Entity<DatePickerState>| timestamp(state.read(cx).date_time().start()?);
        let (from, until) = at(&self.from).zip(at(&self.until)).ok_or("Select a start and an end")?;
        if until <= from.max(Timestamp::now()) {
            return Err("The end has to be in the future and after the start");
        }
        Ok(Command::to("period", json!(Period { from: Some(from), until: Some(until) })))
    }
}

impl Render for Dates {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(part) = self.house.read(cx).device(self.id) else { return div() };
        let command = self.command(cx);
        let form =
            FormGroup::new().child(DateField::new(&self.from, "Start")).child(DateField::new(&self.until, "End"));
        let form = match (&command, explained(&part, &[], region())) {
            (Err(wrong), _) => form.note(*wrong),
            (Ok(_), Some(words)) => form.note(words),
            (Ok(_), None) => form,
        };
        let needs = command.as_ref().err().copied();
        let save = Button::new("save", "Save").primary().needs(needs).on_click(move |_, window, cx| {
            if let Ok(command) = &command {
                act(&part, command.clone(), window, cx);
                close_dialog(window, cx);
            }
        });
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let form = dialog_content(form, window, cx);
        div().flex().flex_col().gap(px(18.)).child(form).child(dialog_buttons(save, cancel, None, cx))
    }
}
