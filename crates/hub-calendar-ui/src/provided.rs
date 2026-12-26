//! What there is to choose about a calendar that another part of the hub fills. The part says what, and this draws it.

use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, ElementId, Entity, EventEmitter, SharedString, Window, div, px};
use hub_app::{PlacePicked, PlaceSearch};
use hub_client::protocol::{
    Location,
    calendar::{OptionKind, ProviderAbout, ProviderOption},
};
use hub_ui::{ActiveStyle, Choice, DateField, StyledText, date_state, switch};
use jiff::civil::Date;
use serde_json::{Map, Value};

/// One field for each option of a provider.
pub struct Choices {
    pub about: ProviderAbout,
    chosen: Map<String, Value>,
    /// Those that remember more than what was chosen, by the id of the option.
    places: Vec<(String, Entity<PlaceSearch>)>,
    days: Vec<(String, Entity<DatePickerState>)>,
}

/// Something else was chosen.
pub struct Chosen;

impl EventEmitter<Chosen> for Choices {}

impl Choices {
    pub fn new(about: ProviderAbout, options: &Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let chosen = options.as_object().cloned().unwrap_or_default();
        let (mut places, mut days) = (vec![], vec![]);
        for option in &about.options {
            let (id, now) = (option.id.clone(), chosen.get(&option.id).cloned());
            match &option.kind {
                OptionKind::Place { any } => {
                    let now = now.and_then(|now| serde_json::from_value::<Location>(now).ok());
                    let field = cx.new(|cx| {
                        PlaceSearch::new(option.name.clone(), any.clone(), now, window, cx).with_saved(window, cx)
                    });
                    let changed = id.clone();
                    cx.subscribe(&field, move |this, _, PlacePicked(place), cx| {
                        this.set(&changed, place.as_ref().and_then(|place| serde_json::to_value(place).ok()), cx);
                    })
                    .detach();
                    places.push((id, field));
                }
                OptionKind::Day => {
                    let state = date_state(false, window, cx);
                    if let Some(day) = now.and_then(|now| serde_json::from_value::<Date>(now).ok()) {
                        state.update(cx, |state, cx| state.set_date_time(day.at(0, 0, 0, 0), window, cx));
                    }
                    let changed = id.clone();
                    cx.subscribe(&state, move |this, _, event: &DatePickerEvent, cx| {
                        let DatePickerEvent::Change(at) = event;
                        this.set(&changed, at.start().map(|at| Value::String(at.date().to_string())), cx);
                    })
                    .detach();
                    days.push((id, state));
                }
                OptionKind::Switch { .. } | OptionKind::Choice { .. } | OptionKind::Unknown => {}
            }
        }
        Self { about, chosen, places, days }
    }

    /// What to save.
    pub fn options(&self) -> Value {
        Value::Object(self.chosen.clone())
    }

    /// A name that says what was chosen, such as `Weather in Las Palmas`.
    pub fn name(&self) -> String {
        let place = |(id, _): &(String, _)| self.chosen.get(id)?.get("address")?.as_str().map(str::to_owned);
        match self.places.iter().find_map(place) {
            Some(address) => format!("{} in {}", self.about.name, address.split(',').next().unwrap_or_default()),
            None => self.about.name.clone(),
        }
    }

    fn set(&mut self, id: &str, value: Option<Value>, cx: &mut Context<Self>) {
        match value {
            Some(value) => _ = self.chosen.insert(id.to_owned(), value),
            None => _ = self.chosen.remove(id),
        }
        cx.emit(Chosen);
        cx.notify();
    }

    fn field(&self, option: &ProviderOption, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, now) = (option.id.clone(), self.chosen.get(&option.id));
        let name = ElementId::from(SharedString::from(format!("option-{id}")));
        let this = cx.weak_entity();
        let change = move |value: Option<Value>, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.set(&id, value, cx));
        };
        Some(match &option.kind {
            OptionKind::Switch { default } => {
                let on = now.and_then(Value::as_bool).unwrap_or(*default);
                let change = move |on, _: &mut Window, cx: &mut App| change(Some(Value::Bool(on)), cx);
                switch(name, option.name.clone(), on, cx, change).into_any_element()
            }
            OptionKind::Choice { any, choices } => {
                let mut names = vec![any.clone().into()];
                names.extend(choices.iter().map(|choice| choice.name.clone().into()));
                let is_now = |id: &str| choices.iter().position(|choice| choice.id == id).map(|index| index + 1);
                let selected = now.and_then(Value::as_str).map_or(Some(0), is_now);
                let ids: Vec<_> = choices.iter().map(|choice| choice.id.clone()).collect();
                Choice::new(name, names, selected)
                    .label(option.name.clone())
                    // It is gone, or belongs to somebody else.
                    .placeholder("No longer available")
                    .on_pick(move |index, _, cx| {
                        change(index.checked_sub(1).map(|index| Value::String(ids[index].clone())), cx);
                    })
                    .into_any_element()
            }
            OptionKind::Place { .. } => {
                self.places.iter().find(|(id, _)| *id == option.id)?.1.clone().into_any_element()
            }
            OptionKind::Day => {
                let state = &self.days.iter().find(|(id, _)| *id == option.id)?.1;
                DateField::new(state, option.name.clone()).optional("All").into_any_element()
            }
            OptionKind::Unknown => return None,
        })
    }
}

impl Render for Choices {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let options = self.about.options.clone();
        let mut rows: Vec<AnyElement> = vec![];
        let mut days: Vec<AnyElement> = vec![];
        // Days stand side by side, because they mostly come in pairs.
        let beside = |days: &mut Vec<AnyElement>| {
            let days = std::mem::take(days);
            (!days.is_empty()).then(|| div().flex().gap(px(12.)).children(days).into_any_element())
        };
        for option in &options {
            let Some(field) = self.field(option, cx) else { continue };
            let words = option.about.clone();
            let about = (!words.is_empty()).then(|| div().text_caption(&style).child(words));
            let row = div().flex().flex_col().flex_1().min_w_0().gap(px(5.)).child(field).children(about);
            if option.kind == OptionKind::Day {
                days.push(row.into_any_element());
            } else {
                rows.extend(beside(&mut days));
                rows.push(row.into_any_element());
            }
        }
        rows.extend(beside(&mut days));
        div().flex().flex_col().gap(px(14.)).children(rows)
    }
}
