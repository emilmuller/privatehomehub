//! Lamps and appliances that aren't smart themselves: the window where people say what one is and which plug or bulbs
//! control it, and the part of its page that shows those. Everything else about them is as with any other device.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, Role, SharedString, Subscription, Window, div, px};
use hub_app::{Account, AskHub, can_restore, can_undo, did_not_work, failure};
use hub_client::{
    Session,
    protocol::house::{ChangeAppliance, Device, DeviceKind, NewAppliance, Role as Does},
};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Choice, Field, FormGroup, FormOption, Icon, Kind, Link, Notice, Picked, Reachable, StyledText,
    Tone, close_dialog, close_dialog_then, dialog_buttons, dialog_content_above, form_block, form_clickable, form_name, high,
    motion::Appears, open_dialog, region, smooth,
};
use hub_views::house::{self, TYPES, Type, appliances_before, effect, groups, made_of, noun};
use uuid::Uuid;

use crate::{
    arrange::{OTHER_ROOMS, may_arrange, named},
    controls, signs,
    state::House,
};

const WIDTH: f32 = 520.;
/// So many types stand side by side.
const COLUMNS: u16 = 4;
/// The list has at least this many, and everything in the same room. Somebody has to ask for the others.
const FEW: usize = 6;
/// From so many on, there is a field to find one.
const MANY: usize = 12;
const SEARCH: &str = "Search devices";

/// Whether this device can become a lamp or an appliance that people see instead of it.
pub fn can_show_as(device: &Device, cx: &mut App) -> bool {
    device.can_be_part() && device.part_of.is_none() && may_arrange(cx)
}

/// Opens the window for a new one. It can begin with what controls it, such as a plug, and be in a room.
pub fn open_new(part: Option<&Device>, room: Option<Uuid>, window: &mut Window, cx: &mut App) {
    let (part, title) = (part.cloned(), if part.is_some() { "Show as lamp or appliance" } else { "New lamp or appliance" });
    let make = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            let mut form = Form::new(None, window, cx);
            form.room = room;
            if let Some(part) = part {
                form.begin_with(&part, window, cx);
            }
            form
        })
    };
    open_dialog(title, px(WIDTH), make, window, cx);
}

/// Opens the same window for one that there is.
pub fn edit(appliance: &Device, window: &mut Window, cx: &mut App) {
    let of = appliance.clone();
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Form::new(Some(&of), window, cx));
    open_dialog(format!("Edit {}", appliance.name), px(WIDTH), make, window, cx);
}

/// What controls it stays, and is on its own again.
pub fn remove(appliance: &Device, cx: &mut App) {
    let (id, name) = (appliance.id, appliance.name.clone());
    let parts = appliance.parts.as_ref().map_or(0, Vec::len);
    House::of(cx).update(cx, |_, cx| {
        let session = Account::session(cx);
        cx.ask(async move { session.remove_appliance(id).await }, move |house, answer, cx| match answer {
            Ok(deleted) => {
                house.has_removed(id, cx);
                let words = match parts {
                    0 => format!("{name} removed"),
                    1 => format!("{name} removed. The device that controlled it is still there"),
                    _ => format!("{name} removed. The devices that controlled it are still there"),
                };
                can_restore(&words, deleted.change, cx);
            }
            Err(error) => did_not_work(&format!("Couldn't remove {name}."), &error, cx),
        })
        .detach();
    });
}

/// Takes one device out of what controls an appliance.
pub fn take_out(part: Uuid, cx: &mut App) {
    House::of(cx).update(cx, |house, cx| {
        let Some(appliance) = house.device(part).and_then(|part| house.device(part.part_of?)) else { return };
        let before = ChangeAppliance { parts: appliance.parts.clone(), ..ChangeAppliance::default() };
        let parts = appliance.parts.into_iter().flatten().filter(|id| *id != part).collect();
        let change = ChangeAppliance { parts: Some(parts), ..ChangeAppliance::default() };
        let (session, id) = (Account::session(cx), appliance.id);
        cx.ask(async move { session.change_appliance(id, &change).await }, move |_, answer, cx| match answer {
            Ok(_) => can_undo_all(None, vec![(id, before)], cx),
            Err(error) => did_not_work("Couldn't remove the device.", &error, cx),
        })
        .detach();
    });
}

/// Lets Ctrl+Z remove the one that somebody has just made, and make the others as they were.
fn can_undo_all(made: Option<Uuid>, before: Vec<(Uuid, ChangeAppliance)>, cx: &mut App) {
    let back = async move |session: Session| {
        if let Some(made) = made {
            session.remove_appliance(made).await?;
        }
        for (id, before) in before {
            session.change_appliance(id, &before).await?;
        }
        Ok(())
    };
    can_undo(back, cx);
}

/// What controls an appliance, or the appliance that a device is a part of. A dialog makes room for what opens from it.
pub fn belongs(device: &Device, is_dialog: bool, cx: &mut App) -> Option<AnyElement> {
    let all = House::of(cx).read(cx).devices().unwrap_or_default();
    let line = |id: &str, of: &Device, text: String| {
        let (key, of) = (named(id, of.id), of.clone());
        FormOption::new(key, of.name.clone())
            .text(text)
            .faint(!of.reachable)
            .picture(signs::badge(&of, px(30.), &cx.style()))
            .on_click(move |_, window, cx| {
                let of = of.clone();
                match is_dialog {
                    true => close_dialog_then(window, cx, move |window, cx| controls::open(&of, window, cx)),
                    false => controls::open(&of, window, cx),
                }
            })
    };
    if let Some(whole) = device.part_of.and_then(|id| all.iter().find(|one| one.id == id)) {
        let group = FormGroup::new().title("Part of");
        return Some(group.child(line("whole", whole, house::how(whole, region()))).into_any_element());
    }
    device.parts.as_ref()?;
    let parts = made_of(device, &all);
    let is_empty = parts.is_empty();
    let lines: Vec<_> = parts.into_iter().map(|(part, does)| line("part", part, how_part(part, does))).collect();
    let group = FormGroup::new().title("Controlled by").children(lines);
    let of = device.clone();
    let change = move |window: &mut Window, cx: &mut App| {
        let of = of.clone();
        match is_dialog {
            true => close_dialog_then(window, cx, move |window, cx| edit(&of, window, cx)),
            false => edit(&of, window, cx),
        }
    };
    let may_change = may_arrange(cx);
    let group = match (is_empty, may_change) {
        (true, true) => {
            let select = Button::new("select-parts", "Select devices").icon(Icon::Add).kind(Kind::Subtle);
            group.child(form_clickable(select.on_click(move |_, window, cx| change(window, cx))))
        }
        (true, false) => group.child(form_block().text_body(&cx.style()).child("No devices")),
        (false, true) => group.aside(Link::new("edit-parts", "Edit", move |_, window, cx| change(window, cx))),
        (false, false) => group,
    };
    Some(group.into_any_element())
}

/// How a plug or a bulb is, and what it is there for if that isn't clear.
fn how_part(part: &Device, does: Does) -> String {
    let how = house::how(part, region());
    match does {
        Does::Main => how,
        Does::Power if how.is_empty() => "Power".into(),
        Does::Power => format!("Power · {how}"),
    }
}

/// Why an appliance can't be used at the moment, and what to do. None if that is as with any other device.
pub fn why_offline(appliance: &Device, all: &[Device]) -> Option<String> {
    appliance.parts.as_ref()?;
    Some(match made_of(appliance, all).as_slice() {
        [] => format!("Select the plug, switch or bulbs that control this {}.", noun(appliance.kind)),
        [(one, _)] => format!("“{}” is offline. Check that it has power.", one.name),
        _ => "All devices that control it are offline. Check that they have power.".into(),
    })
}

/// Where the first of these is that is in a room.
fn room_of(parts: &[Uuid], all: &[Device]) -> Option<Uuid> {
    parts.iter().find_map(|id| all.iter().find(|device| device.id == *id)?.room_id)
}

struct Form {
    house: Entity<House>,
    /// The one that somebody edits. None for a new one.
    id: Option<Uuid>,
    /// What it was called and what controlled it when the window opened.
    before: Option<Device>,
    name: Entity<InputState>,
    /// The name that it got here, as long as nobody has typed another.
    suggested: SharedString,
    chosen: Option<&'static Type>,
    parts: Vec<Uuid>,
    /// Those stand first in the list, so that none of them moves away under the pointer.
    first: Vec<Uuid>,
    room: Option<Uuid>,
    /// Somebody has chosen the room. Otherwise it is that of the first device.
    is_room_chosen: bool,
    search: Entity<InputState>,
    shows_all: bool,
    is_asked: bool,
    trouble: Option<SharedString>,
    _typing: [Subscription; 2],
}

impl Form {
    fn new(appliance: Option<&Device>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(SEARCH));
        let typing = [&name, &search].map(|field| {
            cx.subscribe_in(field, window, |this, field, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } if *field == this.name => this.save(window, cx),
                _ => {}
            })
        });
        let parts = appliance.and_then(|one| one.parts.clone()).unwrap_or_default();
        Self {
            house,
            id: appliance.map(|one| one.id),
            before: appliance.cloned(),
            name,
            suggested: SharedString::default(),
            chosen: appliance.and_then(|one| Type::of(one.kind, one.what.as_deref())),
            first: parts.clone(),
            parts,
            room: None,
            is_room_chosen: false,
            search,
            shows_all: false,
            is_asked: false,
            trouble: None,
            _typing: typing,
        }
    }

    /// People often call a plug what is plugged in. Otherwise, such as with “Smart plug”, the type says more.
    fn begin_with(&mut self, part: &Device, window: &mut Window, cx: &mut Context<Self>) {
        (self.parts, self.first) = (vec![part.id], vec![part.id]);
        self.chosen = Type::guess(&part.name);
        if self.chosen.is_none() {
            self.suggested = part.name.clone().into();
        }
        self.name.update(cx, |name, cx| name.set_value(part.name.clone(), window, cx));
    }

    fn choose(&mut self, one: &'static Type, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen = Some(one);
        let now = self.name.read(cx).value();
        if self.id.is_none() && (now.trim().is_empty() || now == self.suggested) {
            // “Other” is no name for anything.
            self.suggested = one.what.map_or("", |_| one.name).into();
            let name = self.suggested.clone();
            self.name.update(cx, |field, cx| field.set_value(name, window, cx));
        }
        cx.notify();
    }

    fn toggle(&mut self, part: Uuid, cx: &mut Context<Self>) {
        match self.parts.iter().position(|one| *one == part) {
            Some(at) => drop(self.parts.remove(at)),
            None => self.parts.push(part),
        }
        cx.notify();
    }

    fn kind(&self) -> DeviceKind {
        let before = self.before.as_ref().map(|one| one.kind);
        self.chosen.map(|one| one.kind).or(before).unwrap_or(DeviceKind::Light)
    }

    fn what(&self) -> Option<String> {
        match self.chosen {
            Some(one) => one.what.map(str::to_owned),
            None => self.before.as_ref().and_then(|one| one.what.clone()),
        }
    }

    /// Where it will be.
    fn room(&self, all: &[Device]) -> Option<Uuid> {
        if self.is_room_chosen { self.room } else { room_of(&self.parts, all).or(self.room) }
    }

    /// Devices in this room are the likely ones. It doesn't change with what somebody ticks, which would move the list away
    /// under the pointer.
    fn likely_room(&self, all: &[Device]) -> Option<Uuid> {
        match &self.before {
            Some(one) => one.room_id,
            None if self.is_room_chosen => self.room,
            None => self.room.or_else(|| room_of(&self.first, all)),
        }
    }

    /// What is still missing before it can be saved.
    fn lacks(&self, cx: &App) -> Option<&'static str> {
        if self.id.is_some() {
            return None;
        }
        match self.chosen {
            _ if self.name.read(cx).value().trim().is_empty() => Some("Enter a name"),
            None => Some("Select a type"),
            Some(_) => None,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_asked || self.lacks(cx).is_some() {
            return;
        }
        (self.is_asked, self.trouble) = (true, None);
        cx.notify();
        let (session, kind, what, parts) = (Account::session(cx), self.kind(), self.what(), self.parts.clone());
        let all = self.house.read(cx).devices().unwrap_or_default();
        let (id, name, room) = (self.id, self.name.read(cx).value().trim().to_owned(), self.room(&all));
        let before = appliances_before(&all, id, &parts);
        let saved = hub_app::online(cx, async move {
            match id {
                Some(id) => {
                    let change = ChangeAppliance { kind: Some(kind), what: Some(what), parts: Some(parts) };
                    session.change_appliance(id, &change).await
                }
                None => session.add_appliance(&NewAppliance { name, kind, what, parts, room }).await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await;
            this.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(saved) => {
                        can_undo_all(id.is_none().then_some(saved.id), before, cx);
                        close_dialog(window, cx);
                    }
                    Err(error) => (this.is_asked, this.trouble) = (false, Some(failure(&error, cx))),
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// The name and the room. One that there is has both in its menu, as all devices do.
    fn about(&self, all: &[Device], cx: &mut Context<Self>) -> Option<FormGroup> {
        if self.id.is_some() {
            return None;
        }
        let icon = signs::named(self.chosen.map_or("idea", |one| one.icon)).size(px(24.)).painted();
        let sign = div().flex().flex_none().items_center().justify_center().size(px(36.)).child(icon);
        let layout = self.house.read(cx).layout();
        let now = self.room(all);
        let (mut rooms, mut options) = (vec![None], vec![Picked::from("No room")]);
        for (floor, on) in groups(&layout) {
            for (index, room) in on.into_iter().enumerate() {
                let option = Picked::from(room.name.clone());
                let heading = floor.map_or(OTHER_ROOMS, |floor| &floor.name).to_owned();
                let begins = index == 0 && !layout.floors.is_empty();
                options.push(if begins { option.heading(heading) } else { option });
                rooms.push(Some(room.id));
            }
        }
        let selected = rooms.iter().position(|room| *room == now);
        let this = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let room = rooms.get(index).copied().flatten();
            _ = this.update(cx, |this: &mut Self, cx| {
                (this.room, this.is_room_chosen) = (room, true);
                cx.notify();
            });
        };
        let room = Choice::new("room", options, selected).label("Room").on_pick(pick);
        let name = form_name(sign, Field::new(&self.name, "Name"));
        Some(FormGroup::new().child(name).children((!layout.rooms.is_empty()).then_some(room)))
    }

    /// Everything that it can be, as pictures.
    fn types(&self, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = style.colors.clone();
        let types = TYPES.iter().enumerate().map(|(index, one)| {
            let is_chosen = self.chosen == Some(one);
            let ring = div()
                .absolute()
                .inset_0()
                .rounded(px(10.))
                .border_1()
                .border_color(c.accent)
                .bg(c.accent.opacity(0.1))
                .shown(SharedString::from(format!("type {index} chosen")), is_chosen);
            div()
                .id(("type", index))
                .role(Role::RadioButton)
                .aria_label(one.name)
                .aria_selected(is_chosen)
                .relative()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(7.))
                .min_w_0()
                .pt(px(11.))
                .pb(px(9.))
                .px(px(4.))
                .rounded(px(10.))
                .hover(|this| this.bg(c.subtle_hover))
                .reachable(cx)
                .on_click(cx.listener(move |this, _, window, cx| this.choose(one, window, cx)))
                .child(ring)
                .child(signs::named(one.icon).size(px(32.)).painted().flex_none())
                .child(div().w_full().text_center().truncate().text_caption(&style).child(one.name))
        });
        let types: Vec<_> = types.collect();
        let grid = div().id("types").role(Role::RadioGroup).aria_label("Type").w_full().p(px(6.));
        let grid = grid.grid().grid_cols(COLUMNS).gap(px(2.)).children(types);
        div().child(FormGroup::new().title("Type").child(grid))
    }

    fn line(&self, device: &Device, all: &[Device], cx: &mut Context<Self>) -> FormOption {
        let id = device.id;
        let other = device.part_of.filter(|whole| Some(*whole) != self.id);
        let other = other.and_then(|whole| all.iter().find(|one| one.id == whole));
        let place = self.house.read(cx).room_of(device);
        let text = match other {
            Some(other) => vec![format!("Controls {}", other.name)],
            None => place.into_iter().chain([house::how(device, region())]).filter(|it| !it.is_empty()).collect(),
        };
        FormOption::new(named("controls-it", id), device.name.clone())
            .text(text.join(" · "))
            .picture(signs::icon(device).size(px(20.)).flex_none())
            .ticked(self.parts.contains(&id))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(id, cx)))
    }

    /// All plugs, switches and bulbs, those first that are likely.
    fn devices(&self, all: &[Device], cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let here = self.likely_room(all);
        let is_shown = |one: &&Device| one.can_be_part() && (!one.hidden || self.first.contains(&one.id));
        let mut able: Vec<&Device> = all.iter().filter(is_shown).collect();
        let is_far = |one: &Device| match self.first.contains(&one.id) {
            true => 0,
            // One that has a place already is less likely.
            false if one.part_of.is_some() => 3,
            false => 2 - u8::from(here.is_some() && one.room_id == here),
        };
        // A plug says less about itself than a lamp that is one already.
        able.sort_by_key(|one| {
            (is_far(one), one.room.clone(), one.kind == DeviceKind::Light, one.name.to_lowercase())
        });
        let asked = self.search.read(cx).value().to_lowercase();
        let has_search = able.len() > MANY;
        let count = able.len();
        let is_found = |one: &Device| {
            let text = format!("{} {}", one.name, one.room.as_deref().unwrap_or_default()).to_lowercase();
            asked.split_whitespace().all(|word| text.contains(word))
        };
        let is_cut = !self.shows_all && asked.trim().is_empty();
        let shown = able.into_iter().enumerate().filter(|(index, one)| {
            let is_likely = *index < FEW || is_far(one) < 2 || self.parts.contains(&one.id);
            if is_cut { is_likely } else { is_found(one) }
        });
        let lines: Vec<_> = shown.map(|(_, one)| (one.id, self.line(one, all, cx))).collect();
        let more = (is_cut && count > lines.len()).then(|| {
            let more = Button::new("all-devices", format!("Show all {count} devices")).kind(Kind::Subtle);
            form_clickable(more.on_click(cx.listener(|this, _, _, cx| {
                this.shows_all = true;
                cx.notify();
            })))
        });
        let empty = lines.is_empty().then(|| {
            let words = if count == 0 { "No plugs, switches or bulbs" } else { "No devices found" };
            form_block().text_body(&style).text_color(style.colors.text_secondary).child(words)
        });
        let search = has_search.then(|| Field::new(&self.search, SEARCH).bare().icon(Icon::Search));
        let lines = lines.into_iter().map(|(_, line)| line);
        let group = FormGroup::new().title("Controlled by");
        div().child(group.children(search).children(lines).children(empty).children(more))
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = self.house.read(cx).devices().unwrap_or_default();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .children(self.about(&all, cx))
            .child(self.types(cx))
            .child(self.devices(&all, cx));
        let is_new = self.id.is_none();
        let save = Button::new("save", if is_new { "Create" } else { "Save" })
            .primary()
            .busy(self.is_asked)
            .needs(self.lacks(cx))
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let trouble = self.trouble.clone().map(|why| Notice::new(Tone::Critical, "Couldn't save").text(why));
        // In view wherever somebody is in the list, and nothing moves away under the pointer when it says something else.
        let effect = effect(self.kind(), &self.parts, &all);
        let effect = div().px(CARD_EDGE).min_h(high(34.)).text_caption(&cx.style()).child(effect);
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(dialog_content_above(px(48.), content, window, cx))
            .child(effect)
            .child(smooth("trouble").in_gap(px(14.)).children(trouble))
            .child(dialog_buttons(save, cancel, None, cx))
    }
}
