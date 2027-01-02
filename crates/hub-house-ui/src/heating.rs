//! The temperature of a room: the window where people choose what measures it and what heats the room, and what the room
//! says about it. An automation does the work, which the hub writes from what is chosen here.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, AskHub, did_not_work, failure};
use hub_client::protocol::house::{Device, DeviceKind, Room, RoomHeating, SetRoomHeating};
use hub_ui::{
    ActiveStyle, Button, FormGroup, FormOption, Icon, Kind, Notice, StyledText, Sure, Tone, close_dialog,
    close_dialog_then, dialog_buttons, dialog_content, form_words, open_dialog, region,
};
use hub_views::house::{
    electricity::is_flat,
    heating::{self, best_first, choices, explained, savings, suggested, target_of},
};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    add, arrange::named, automations::AllAutomations, controls, electricity::Prices, page, signs, state::House,
};

const WIDTH: f32 = 480.;
/// With so few devices in the room itself, those of other rooms are there from the beginning.
const FEW: usize = 1;

/// Whether this person can choose what heats a room.
pub fn may_set(cx: &mut App) -> bool {
    add::may_add(cx) && House::of(cx).read(cx).has_heating()
}

/// What keeps the temperature of a room, and the thermostat that it is set with.
pub fn of_room(room: Uuid, cx: &mut App) -> Option<(RoomHeating, Option<Device>)> {
    let house = House::of(cx);
    let heating = house.read(cx).heating(room)?.clone();
    let makes = AllAutomations::of(cx).read(cx).get(heating.automation).map(|one| one.makes.clone());
    let makes = makes.unwrap_or_default();
    let devices = makes.into_iter().filter_map(|id| house.read(cx).device(id));
    let thermostat = devices.into_iter().find(|device| device.kind == DeviceKind::Climate);
    Some((heating, thermostat))
}

/// What a room does about its temperature right now, such as `19.2°, heating to 21° with “Heater”`.
pub fn says(room: Uuid, cx: &mut App) -> Option<String> {
    let (heating, thermostat) = of_room(room, cx)?;
    let all = House::of(cx).read(cx).devices().unwrap_or_default();
    Some(heating::heating_now(&thermostat?, heating.setup.as_ref(), &all, Timestamp::now(), region()))
}

/// The devices as people see them in their rooms, where one thermostat stands for all that it uses.
pub fn in_rooms(all: Vec<Device>, cx: &mut App) -> Vec<Device> {
    let house = House::of(cx);
    let rooms: Vec<Uuid> = house.read(cx).heated().iter().map(|heating| heating.room).collect();
    if rooms.is_empty() {
        return all;
    }
    let heated = rooms.into_iter().filter_map(|room| of_room(room, cx));
    let heated: Vec<_> =
        heated.map(|(heating, thermostat)| (heating, thermostat.map(|thermostat| thermostat.id))).collect();
    heating::in_rooms(all, &heated, &house.read(cx).layout())
}

/// What the thermostat of a room is doing. Nothing for any other device.
pub fn thermostat_says(device: &Device, cx: &mut App) -> Option<AnyElement> {
    let style = cx.style();
    let room = room_of(device, cx)?;
    Some(div().text_body(&style).text_center().child(says(room, cx)?).into_any_element())
}

/// Everything that the thermostat of a room uses, and the way to change that. Nothing for any other device.
pub fn in_thermostat(device: &Device, cx: &mut App) -> Option<AnyElement> {
    let style = cx.style();
    let room = room_of(device, cx)?;
    let house = House::of(cx);
    let setup = house.read(cx).heating(room).and_then(|heating| heating.setup.clone()).unwrap_or_default();
    let links = |words: &'static str, ids: &[Uuid], cx: &mut App| {
        let devices: Vec<Device> = ids.iter().filter_map(|id| house.read(cx).device(*id)).collect();
        let link = |device: Device| {
            Button::new(named("uses", device.id), device.name.clone())
                .icon(signs::icon(&device))
                .on_click(move |_, window, cx| controls::open(&device, window, cx))
        };
        (!devices.is_empty()).then(|| {
            let links = div().flex().flex_wrap().gap(px(6.)).children(devices.into_iter().map(link));
            div().flex().flex_col().gap(px(8.)).child(div().text_strong(&style).child(words)).child(links)
        })
    };
    let used = [("Measured by", &setup.sensors), ("Heated by", &setup.heaters), ("Cooled by", &setup.coolers)];
    let used = used.map(|(words, ids)| links(words, ids, cx));
    let edit = may_set(cx).then(|| {
        let edit = Button::new("heating", "Edit heating and cooling").icon(Icon::Named("thermostat"));
        let edit = edit.on_click(move |_, window, cx| {
            close_dialog_then(window, cx, move |window, cx| open(room, None, window, cx));
        });
        div().flex().child(edit)
    });
    let used = div().flex().flex_col().gap(px(18.)).children(used.into_iter().flatten());
    Some(used.children(edit).into_any_element())
}

/// The room that this thermostat is there for.
pub fn room_of(device: &Device, cx: &mut App) -> Option<Uuid> {
    let file = device.details.made_by.as_ref()?;
    let automation = AllAutomations::of(cx).read(cx).in_file(file)?.id;
    House::of(cx).read(cx).heated_by(automation)
}

/// Whether a room has a sensor for the temperature and something that may heat. A thermostat alone needs nobody.
pub fn is_worth_it(room: Uuid, cx: &mut App) -> bool {
    let house = House::of(cx);
    let (is_there, all) = (house.read(cx).heating(room).is_some(), house.read(cx).devices().unwrap_or_default());
    let here: Vec<&Device> = all.iter().filter(|device| device.room_id == Some(room) && !device.hidden).collect();
    let is_sensor = |device: &&Device| device.kind == DeviceKind::Sensor && device.measures_warmth();
    !is_there && here.iter().any(|device| is_sensor(device)) && here.iter().any(|device| device.can_heat())
}

/// Opens the window for a room. `setup` is what somebody has had elsewhere, such as in Home Assistant.
pub fn open(room: Uuid, setup: Option<SetRoomHeating>, window: &mut Window, cx: &mut App) {
    let layout = House::of(cx).read(cx).layout();
    let Some(room) = layout.room(room).cloned() else { return };
    let title = format!("Heating and cooling in {}", layout.full_name(&room));
    open_dialog(title, px(WIDTH), move |_, cx| cx.new(|cx| Heating::new(room, setup, cx)), window, cx);
}

/// The room that this would heat, if somebody has put its devices into one and may set it up.
pub fn room_for(setup: &SetRoomHeating, cx: &mut App) -> Option<Uuid> {
    let house = House::of(cx).read(cx);
    let room = setup.sensors.iter().copied().chain(setup.at_work()).find_map(|id| house.device(id)?.room_id);
    room.filter(|_| may_set(cx))
}

/// What people choose devices for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    Measures,
    Heats,
    Cools,
}

impl Use {
    const ALL: [Self; 3] = [Self::Measures, Self::Heats, Self::Cools];

    fn fits(self) -> fn(&Device) -> bool {
        match self {
            Self::Measures => Device::measures_warmth,
            Self::Heats => Device::can_heat,
            Self::Cools => Device::can_cool,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Measures => "Measured by",
            Self::Heats => "Heated by",
            Self::Cools => "Cooled by",
        }
    }

    fn without(self) -> &'static str {
        match self {
            Self::Measures => "No device measures the temperature. Add a temperature sensor",
            Self::Heats => "No device can heat a room. Add a thermostat, a heat pump or a smart plug with a heater",
            Self::Cools => "No device can cool a room. Add a heat pump or a smart plug with a fan",
        }
    }

    fn of(self, setup: &SetRoomHeating) -> &Vec<Uuid> {
        match self {
            Self::Measures => &setup.sensors,
            Self::Heats => &setup.heaters,
            Self::Cools => &setup.coolers,
        }
    }

    fn change(self, setup: &mut SetRoomHeating) -> &mut Vec<Uuid> {
        match self {
            Self::Measures => &mut setup.sensors,
            Self::Heats => &mut setup.heaters,
            Self::Cools => &mut setup.coolers,
        }
    }
}

struct Heating {
    house: Entity<House>,
    prices: Entity<Prices>,
    room: Room,
    setup: SetRoomHeating,
    /// What there is already.
    known: Option<RoomHeating>,
    /// For each [`Use`], whether the devices of other rooms are there, too.
    with_others: [bool; 3],
    /// What was chosen when this opened. It's among the first, and stays there without its tick.
    chosen: Vec<Uuid>,
    /// Most homes only heat, so people add the rest.
    with_cooling: bool,
    is_saving: bool,
    trouble: Option<SharedString>,
}

impl Heating {
    fn new(room: Room, setup: Option<SetRoomHeating>, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        let prices = Prices::of(cx);
        cx.observe(&prices, |_, _, cx| cx.notify()).detach();
        let known = house.read(cx).heating(room.id).cloned();
        let all = house.read(cx).devices().unwrap_or_default();
        let setup = setup.or_else(|| known.as_ref().and_then(|known| known.setup.clone()));
        let setup = setup.unwrap_or_else(|| suggested(&all, room.id));
        let with_others = Use::ALL.map(|what| {
            let (here, others) = choices(&all, room.id, what.fits());
            let chosen = others.iter().filter(|device| what.of(&setup).contains(&device.id)).count();
            here.len() + chosen <= FEW
        });
        let chosen = Use::ALL.iter().flat_map(|what| what.of(&setup)).copied().collect();
        let with_cooling = !setup.coolers.is_empty();
        Self { house, prices, room, setup, known, with_others, chosen, with_cooling, is_saving: false, trouble: None }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.is_saving, self.trouble) = (true, None);
        cx.notify();
        let mut setup = self.setup.clone();
        if self.known.is_none() {
            let all = self.house.read(cx).devices().unwrap_or_default();
            setup.target = Some(target_of(&setup, None, &all));
        }
        let (room, session) = (self.room.id, Account::session(cx));
        let save = async move { session.heat_room(room, &setup).await };
        cx.ask_in(window, save, |this, answer, window, cx| {
            this.is_saving = false;
            match answer {
                Ok(_) => close_dialog(window, cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    fn remove(&self, automation: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Remove heating and cooling in {}?", self.room.name);
        let words =
            "A heater on a plug turns off, and a heat pump keeps its settings. You can restore this in Activity.";
        let act = move |cx: &mut App| {
            let session = Account::session(cx);
            House::of(cx).update(cx, |_, cx| {
                cx.ask(async move { session.delete_automation(automation).await }, |_, answer, cx| {
                    if let Err(error) = answer {
                        did_not_work("Couldn't remove the heating and cooling.", &error, cx);
                    }
                })
                .detach();
            });
        };
        close_dialog_then(window, cx, move |window, cx| {
            Sure::ask(title, words, "Remove", "Cancel", act, window, cx);
        });
    }

    /// Other automations that do something with the same heaters. Nobody should have to find that out in a cold room.
    fn also_used(&self, all: &[Device], cx: &mut Context<Self>) -> Vec<String> {
        let (automations, own) = (AllAutomations::of(cx), self.known.as_ref().map(|known| known.automation));
        let automations = automations.read(cx);
        let heaters = self.setup.at_work().filter_map(|id| all.iter().find(|device| device.id == id));
        heaters
            .flat_map(|heater| {
                let others = automations.about(heater.id).into_iter().filter(|one| Some(one.id) != own);
                others.map(|one| {
                    format!("The automation “{}” also uses “{}” and may want something else.", one.name, heater.name)
                })
            })
            .collect()
    }

    /// The devices to choose from.
    fn group(&self, what: Use, all: &[Device], cx: &mut Context<Self>) -> FormGroup {
        let (here, others) = choices(all, self.room.id, what.fits());
        let (chosen, others): (Vec<_>, Vec<_>) =
            others.into_iter().partition(|device| self.chosen.contains(&device.id));
        let with_others = self.with_others[what as usize];
        let shown = here.iter().chain(&chosen).chain(others.iter().filter(|_| with_others));
        let rows: Vec<_> = shown.map(|device| self.line(device, what, cx)).collect();
        let more = (!with_others && !others.is_empty()).then(|| {
            let words = format!("Show {} in other rooms", others.len());
            let more = Button::new(("more", what as usize), words).kind(Kind::Subtle);
            let more = more.on_click(cx.listener(move |this, _, _, cx| {
                this.with_others[what as usize] = true;
                cx.notify();
            }));
            div().flex().px(px(6.)).py(px(4.)).child(more)
        });
        let nothing = rows.is_empty() && more.is_none();
        let group = FormGroup::new().title(what.title()).children(rows);
        group.children(nothing.then(|| form_words(what.without(), cx).pt(px(12.)))).children(more)
    }

    /// Whether the price of electricity counts. Only for homes where it differs, and where the hub knows it.
    fn by_price(&self, cx: &mut Context<Self>) -> Option<FormGroup> {
        let prices = self.prices.read(cx);
        let is_different = prices.contract().is_some() && !is_flat(&prices.days());
        let saved = self.setup.save_when_expensive;
        if !is_different && saved.is_none() {
            return None;
        }
        let mut choices = vec![(None, "As usual".to_owned())];
        choices.extend(savings(region()).map(|(degrees, words)| (Some(degrees), words)));
        if !choices.iter().any(|(degrees, _)| *degrees == saved) {
            // Somebody has chosen it in an app that counts in other degrees.
            choices.push((saved, "Other".to_owned()));
        }
        let options = choices.into_iter().enumerate().map(|(index, (degrees, words))| {
            let option = FormOption::new(("by-price", index), words).chosen(degrees == saved);
            option.on_click(cx.listener(move |this, _, _, cx| {
                this.setup.save_when_expensive = degrees;
                this.trouble = None;
                cx.notify();
            }))
        });
        Some(FormGroup::new().title("While electricity is expensive").children(options))
    }

    fn line(&self, device: &Device, what: Use, cx: &mut Context<Self>) -> FormOption {
        let (id, is_chosen) = (device.id, what.of(&self.setup).contains(&device.id));
        let house = self.house.read(cx);
        // A heater can only follow one room.
        let layout = house.layout();
        let others = layout.rooms.iter().filter(|room| what != Use::Measures && room.id != self.room.id);
        let follows = others.into_iter().find(|room| {
            let setup = house.heating(room.id).and_then(|heating| heating.setup.as_ref());
            setup.is_some_and(|setup| setup.at_work().any(|other| other == id))
        });
        let about = match follows {
            Some(room) => Some(format!("Used in {}", layout.full_name(room))),
            None => {
                let place = (device.room_id != Some(self.room.id))
                    .then(|| house.room_of(device).unwrap_or_else(|| "Not in a room".into()));
                let offline = (!device.reachable).then(|| "Offline".to_owned());
                let about: Vec<String> = place.into_iter().chain(offline).collect();
                (!about.is_empty()).then(|| about.join(" · "))
            }
        };
        let is_taken = follows.is_some() && !is_chosen;
        let option = FormOption::new(named(what.title(), id), device.name.clone())
            .picture(signs::icon(device).size(px(20.)).flex_none())
            .ticked(is_chosen)
            .faint(is_taken);
        let option = match about {
            Some(about) => option.text(about),
            None => option,
        };
        if is_taken {
            return option.settled();
        }
        option.on_click(cx.listener(move |this, _, _, cx| {
            let of = what.change(&mut this.setup);
            match is_chosen {
                true => of.retain(|one| *one != id),
                false => of.push(id),
            }
            if what != Use::Measures {
                let all = this.house.read(cx).devices().unwrap_or_default();
                best_first(what.change(&mut this.setup), &all);
            }
            this.trouble = None;
            cx.notify();
        }))
    }
}

impl Render for Heating {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = self.house.read(cx).devices().unwrap_or_default();
        let style = cx.style();
        let automation = self.known.as_ref().map(|known| known.automation);
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let remove = automation.map(|automation| {
            let remove = Button::new("remove", "Remove").icon(Icon::Delete).kind(Kind::Subtle);
            let remove = remove.on_click(cx.listener(move |this, _, window, cx| this.remove(automation, window, cx)));
            remove.into_any_element()
        });
        let around = div().flex().flex_col().gap(px(14.));
        // Somebody has had more in mind than there is to choose here.
        if let Some(RoomHeating { automation, setup: None, .. }) = self.known {
            let words = "The automation that heats this room was changed and does more than what you can choose here. \
                Tell the assistant what should be different.";
            let words = div().text_body(&style).child(words);
            let show = Button::new("show", "Show automation").primary().on_click(move |_, window, cx| {
                page::show_automation(automation, cx);
                close_dialog(window, cx);
            });
            return around.child(dialog_content(words, window, cx)).child(dialog_buttons(show, cancel, remove, cx));
        }
        let shown = Use::ALL.into_iter().filter(|what| *what != Use::Cools || self.with_cooling);
        let groups: Vec<_> = shown.map(|what| self.group(what, &all, cx)).collect();
        let add_cooling = (!self.with_cooling).then(|| {
            let add = Button::new("cooling", "Add cooling").icon(Icon::Named("snow")).kind(Kind::Subtle);
            let add = add.on_click(cx.listener(|this, _, _, cx| {
                this.with_cooling = true;
                cx.notify();
            }));
            div().flex().child(add)
        });
        let by_price = self.by_price(cx);
        let thermostat = of_room(self.room.id, cx).and_then(|(_, thermostat)| thermostat);
        let target = target_of(&self.setup, thermostat.as_ref(), &all);
        let mut explained = explained(&self.setup, target, &all, region());
        explained.extend(self.also_used(&all, cx));
        let is_new = self.known.is_none();
        let happens = (!explained.is_empty()).then(|| {
            let start = is_new.then(|| {
                let target = hub_views::house::measure(target, Some("°C"), region());
                format!("The target temperature is {target} at first. You can change it in the room at any time.")
            });
            let lines = explained.into_iter().chain(start).enumerate().map(|(index, words)| {
                div().px(px(14.)).when(index == 0, |it| it.pt(px(11.))).pb(px(9.)).text_body(&style).child(words)
            });
            FormGroup::new().title("What happens").child(div().flex().flex_col().children(lines))
        });
        let measures = |id: Uuid| all.iter().any(|device| device.id == id && device.measures_warmth());
        let needs = if self.setup.at_work().next().is_none() {
            Some("Select what heats or cools the room")
        } else if self.setup.sensors.is_empty() && !self.setup.at_work().any(measures) {
            Some("Select what measures the temperature")
        } else {
            let same = self.known.as_ref().and_then(|known| known.setup.as_ref()) == Some(&self.setup);
            same.then_some("Nothing is different")
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't save it").text(words));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .children(groups)
            .children(add_cooling)
            .children(by_price)
            .children(happens)
            .children(trouble);
        let save = Button::new("save", "Save").primary().needs(needs).busy(self.is_saving);
        let save = save.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        around.child(dialog_content(content, window, cx)).child(dialog_buttons(save, cancel, remove, cx))
    }
}
