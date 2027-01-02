//! What a device does every week at the same times: the list on its page, and the window to change one of them. An
//! automation does the work, which the hub writes from what is chosen here.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, Role, SharedString, Toggled, Window, div, px};
use hub_app::{Account, AskHub, can_undo, did_not_work, failure};
use hub_client::protocol::house::{Command, Day, Device, InScene, SetSchedule, WeeklyChange};
use hub_ui::{
    ActiveStyle, Button, Field, FormGroup, FormOption, Icon, Kind, Notice, Reachable, StyledText, Tone, close_dialog,
    dialog_buttons, dialog_content, form_block, form_words, high, open_dialog, region,
};
use hub_views::house::{
    main_of, name_within, parts,
    scenes::{as_in, at_first, set},
    schedules::{self, becomes, of_device, short},
};
use hub_words::read_time;
use jiff::civil::Time;
use uuid::Uuid;

use crate::{
    arrange::{may_arrange, named},
    scene::to_set,
    state::House,
};

const WIDTH: f32 = 440.;
/// Shows how to write one.
const MORNING: Time = Time::constant(6, 30, 0, 0);

/// Whether something can happen with it every week, and this person can choose that.
fn may_change(device: &Device, all: &[Device], cx: &mut App) -> bool {
    let house = House::of(cx).read(cx);
    let fits = device.reachable && !house.is_own(device.id) && house.schedules().is_some();
    fits && may_arrange(cx) && !possible(device, all).is_empty()
}

/// The device and its settings, as far as a schedule can set them.
fn possible(main: &Device, all: &[Device]) -> Vec<Device> {
    [main].into_iter().chain(parts(main, all).settings).filter(|it| at_first(it).is_some()).cloned().collect()
}

/// The button for the first time of a device that has no weekly schedule yet.
pub(crate) fn first(device: &Device, cx: &mut App) -> Option<Button> {
    let all = House::of(cx).read(cx).devices()?;
    let has_some = !of_device(device, House::of(cx).read(cx).schedules()?, &all).is_empty();
    let of = device.clone();
    (!has_some && may_change(device, &all, cx)).then(|| {
        Button::new("weekly", "Weekly schedule")
            .icon(Icon::Calendar)
            .on_click(move |_, window, cx| open(&of, None, window, cx))
    })
}

/// The part of a device's window about its weekly schedule. None if there is no schedule.
pub(crate) fn list(device: &Device, cx: &mut App) -> Option<AnyElement> {
    let (times, style) = (times(device, cx)?, cx.style());
    let title = div().text_strong(&style).child("Weekly schedule");
    Some(div().flex().flex_col().gap(px(8.)).pt(px(10.)).child(title).child(times).into_any_element())
}

/// The same for the automation that has the schedule. None for any other.
pub(crate) fn of_automation(automation: Uuid, cx: &mut App) -> Option<Div> {
    let house = House::of(cx).read(cx);
    let (all, mut schedules) = (house.devices()?, house.schedules()?.iter());
    let of = schedules.find(|one| one.automation == automation)?.setup.as_ref()?.device;
    let device = all.iter().find(|device| device.id == of)?;
    times(main_of(device, &all).unwrap_or(device), cx)
}

/// Every time at which something happens, the earliest of the day first.
fn times(device: &Device, cx: &mut App) -> Option<Div> {
    let house = House::of(cx).read(cx);
    let all = house.devices()?;
    let mine = of_device(device, house.schedules()?, &all).into_iter();
    let mine: Vec<Place> =
        mine.map(|(one, set)| Place { automation: one.automation, set: set.clone(), index: None }).collect();
    let (latest, may) = (mine.last().cloned()?, may_change(device, &all, cx));
    let rows = mine.iter().flat_map(|place| {
        place
            .set
            .changes
            .iter()
            .enumerate()
            .map(|(index, change)| (Place { index: Some(index), ..place.clone() }, change))
    });
    let mut rows: Vec<(Place, &WeeklyChange)> = rows.collect();
    rows.sort_by_key(|(_, change)| change.at);
    let of = device.clone();
    let rows = rows.into_iter().enumerate().map(|(index, (place, change))| {
        let (of, days) = (device.clone(), schedules::days(&change.days, region().first_weekday));
        FormOption::new(("weekly", index), format!("{}, {days}", region().time(change.at)))
            .text(becomes(change, device, &all, region()))
            .icon(Icon::Clock, cx)
            .when(may, |row| row.on_click(move |_, window, cx| open(&of, Some(place.clone()), window, cx)))
    });
    let rows: Vec<_> = rows.collect();
    let add = may.then(|| {
        let add = Button::new("add-time", "Add a time").icon(Icon::Add).kind(Kind::Subtle);
        div().flex().child(add.on_click(move |_, window, cx| open(&of, Some(latest.clone()), window, cx)))
    });
    Some(div().flex().flex_col().gap(px(8.)).child(FormGroup::new().children(rows)).children(add))
}

/// The schedule that somebody changes, and which of its times. Without one, they add to it.
#[derive(Clone)]
struct Place {
    automation: Uuid,
    set: SetSchedule,
    index: Option<usize>,
}

fn open(device: &Device, place: Option<Place>, window: &mut Window, cx: &mut App) {
    let (title, device) = (format!("Weekly schedule for {}", device.name), device.clone());
    let form = move |window: &mut Window, cx: &mut App| cx.new(|cx| Form::new(&device, place, window, cx));
    open_dialog(title, px(WIDTH), form, window, cx);
}

struct Form {
    house: Entity<House>,
    main: Uuid,
    place: Option<Place>,
    at: Entity<InputState>,
    days: Vec<Day>,
    /// The device and its settings the way they will be, without those that stay as they are.
    devices: Vec<Device>,
    is_saving: bool,
    trouble: Option<SharedString>,
}

impl Form {
    fn new(main: &Device, place: Option<Place>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe_in(&house, window, |this, house, window, cx| match house.read(cx).device(this.main) {
            Some(_) => cx.notify(),
            None => close_dialog(window, cx),
        })
        .detach();
        let known = place.as_ref().and_then(|place| place.set.changes.get(place.index?)).cloned();
        let time = known.as_ref().map(|known| region().time(known.at)).unwrap_or_default();
        let at = cx.new(|cx| InputState::new(window, cx).placeholder(region().time(MORNING)).default_value(time));
        cx.subscribe_in(&at, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        let (days, devices) = match known {
            Some(known) => {
                let all = house.read(cx).devices().unwrap_or_default();
                let found = |one: &InScene| Some(as_in(all.iter().find(|it| it.id == one.device)?, &one.to));
                let days = if known.days.is_empty() { Day::ALL.to_vec() } else { known.days.clone() };
                (days, known.to.iter().filter_map(found).collect())
            }
            None => {
                at.update(cx, |at, cx| at.focus(window, cx));
                (Day::ALL.to_vec(), at_first(main).into_iter().collect())
            }
        };
        Self { house, main: main.id, place, at, days, devices, is_saving: false, trouble: None }
    }

    /// What somebody has chosen, or what is missing.
    fn change(&self, cx: &App) -> Result<WeeklyChange, String> {
        let text = self.at.read(cx).value();
        let at = read_time(&text).ok_or_else(|| format!("Enter a time, such as {}", region().time(MORNING)))?;
        if self.days.is_empty() {
            return Err("Select at least one day".into());
        }
        let days = if self.days.len() == Day::ALL.len() { Vec::new() } else { self.days.clone() };
        let to = |device: &Device| Some(InScene { device: device.id, to: device.in_scene()? });
        let to: Vec<_> = self.devices.iter().filter_map(to).collect();
        if to.is_empty() {
            return Err("Select what changes".into());
        }
        Ok(WeeklyChange { at, days, to })
    }

    /// The whole schedule with what is chosen here.
    fn schedule(&self, cx: &App) -> Result<SetSchedule, String> {
        let change = self.change(cx)?;
        let none = || SetSchedule { device: self.main, changes: Vec::new() };
        let before = self.place.as_ref().map(|place| &place.set);
        let mut set = before.cloned().unwrap_or_else(none);
        match self.place.as_ref().and_then(|place| set.changes.get_mut(place.index?)) {
            Some(known) => *known = change,
            None => set.changes.push(change),
        }
        if before == Some(&set) {
            return Err("Nothing is different".into());
        }
        schedules::sort(&mut set.changes, region().first_weekday);
        Ok(set)
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(set) = self.schedule(cx) else { return };
        if self.is_saving {
            return;
        }
        (self.is_saving, self.trouble) = (true, None);
        cx.notify();
        let (session, automation) = (Account::session(cx), self.place.as_ref().map(|place| place.automation));
        cx.ask_in(window, async move { session.set_schedule(automation, &set).await }, |this, answer, window, cx| {
            this.is_saving = false;
            match answer {
                Ok(_) => close_dialog(window, cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    fn toggle(&mut self, id: Uuid, cx: &mut Context<Self>) {
        match self.devices.iter().position(|device| device.id == id) {
            Some(at) => drop(self.devices.remove(at)),
            None => self.devices.extend(self.house.read(cx).device(id).as_ref().and_then(at_first)),
        }
        self.trouble = None;
        cx.notify();
    }

    fn row(&self, main: &Device, device: &Device, cx: &mut Context<Self>) -> Div {
        let id = device.id;
        let chosen = self.devices.iter().find(|one| one.id == id);
        let name = if id == main.id { main.name.clone() } else { name_within(device, main) };
        let toggle = cx.listener(move |this: &mut Self, (): &(), _, cx| this.toggle(id, cx));
        let this = cx.weak_entity();
        let change = move |command: &Command, cx: &mut App| {
            _ = this.update(cx, |this, cx| {
                if let Some(shown) = this.devices.iter_mut().find(|one| one.id == id) {
                    set(shown, command);
                    this.trouble = None;
                    cx.notify();
                }
            });
        };
        to_set(device, name, chosen, move |window, cx| toggle(&(), window, cx), change, cx)
    }

    /// The seven days beside each other.
    fn week(&self, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let day = |day: Day| {
            let is_picked = self.days.contains(&day);
            div()
                .id(named(day.name(), self.main))
                .role(Role::CheckBox)
                .aria_label(day.name())
                .aria_toggled(if is_picked { Toggled::True } else { Toggled::False })
                .flex()
                .flex_1()
                .flex_basis(px(0.))
                .min_w_0()
                .items_center()
                .justify_center()
                .h(high(28.))
                .rounded_full()
                .text_body(&style)
                .map(|this| match is_picked {
                    true => this.bg(c.accent_ground).text_color(c.on_accent).hover(|this| this.bg(c.accent_hover)),
                    false => this.bg(c.control).hover(|this| this.bg(c.control_hover)),
                })
                .child(short(day))
                .on_click(cx.listener(move |this, _, _, cx| {
                    match this.days.iter().position(|one| *one == day) {
                        Some(at) => drop(this.days.remove(at)),
                        None => this.days.push(day),
                    }
                    this.days.sort();
                    cx.notify();
                }))
                .reachable(cx)
        };
        let days: Vec<_> = Day::from(region().first_weekday).map(day).collect();
        div().flex().gap(px(4.)).children(days)
    }
}

/// Takes one time out of a schedule, which somebody can undo.
fn remove(place: &Place, window: &mut Window, cx: &mut App) {
    let (mut less, before, automation) = (place.set.clone(), place.set.clone(), place.automation);
    let Some(index) = place.index.filter(|index| *index < less.changes.len()) else { return };
    less.changes.remove(index);
    // Without any time, its automation goes too.
    let again = (!less.changes.is_empty()).then_some(automation);
    let session = Account::session(cx);
    House::of(cx).update(cx, |_, cx| {
        cx.ask(async move { session.set_schedule(Some(automation), &less).await }, move |_, answer, cx| match answer {
            Ok(_) => can_undo(async move |session| session.set_schedule(again, &before).await.map(drop), cx),
            Err(error) => did_not_work("Couldn't change the schedule.", &error, cx),
        })
        .detach();
    });
    close_dialog(window, cx);
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = self.house.read(cx).devices().unwrap_or_default();
        let Some(main) = self.house.read(cx).device(self.main) else { return div() };
        let time = form_block().child(Field::new(&self.at, "Time"));
        let when = FormGroup::new().title("When").child(time).child(form_block().child(self.week(cx)));
        // What is chosen already stays here also while it can't be.
        let mut possible = possible(&main, &all);
        let more = self.devices.iter().filter(|one| !possible.iter().any(|it| it.id == one.id)).cloned();
        possible.extend(more.collect::<Vec<_>>());
        let rows: Vec<Div> = possible.iter().map(|device| self.row(&main, device, cx)).collect();
        let what = FormGroup::new().title("What changes").children(rows);
        let words = "An automation does this every week at this time. In between, you can change everything as usual.";
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't save it").text(words));
        let content = div().flex().flex_col().gap(px(18.)).child(when).child(what).child(form_words(words, cx));
        let needs = self.schedule(cx).err().map(SharedString::from);
        let save = Button::new("save", "Save").primary().needs(needs).busy(self.is_saving);
        let save = save.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let known = self.place.clone().filter(|place| place.index.is_some());
        let gone = known.map(|place| {
            let gone = Button::new("remove", "Remove").icon(Icon::Delete).kind(Kind::Subtle);
            gone.on_click(move |_, window, cx| remove(&place, window, cx)).into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(dialog_content(content.children(trouble), window, cx))
            .child(dialog_buttons(save, cancel, gone, cx))
    }
}
