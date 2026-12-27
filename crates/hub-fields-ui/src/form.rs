//! The small window for one field: what it is called, what it says, who can see it and where that is from.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{Account, Circles, Loaded, can_undo, did_not_work, failure, gone, online, seen_by_means, visible_to};
use hub_client::{
    Session,
    protocol::{
        Audience,
        tables::{ColumnKind, Field as Known, FieldBefore, RowOrigin, SetField, TableCell, TableColumn},
    },
};
use hub_ui::{
    Asked, Button, Choice, Field, FormGroup, Kind, LongField, Notice, Picked, Tone, close_dialog, dialog_buttons,
    dialog_content, form_block, form_words, open_one_beside, smooth,
};
use uuid::Uuid;

use crate::{
    origins,
    values::{choices, example, to_write},
};

const WIDTH: gpui_kit::Pixels = px(460.);

/// So many names are suggested at once.
const MOST_SUGGESTED: usize = 6;

/// Opens it for a field that is there.
pub fn edit(thing: Uuid, field: Known, others: Vec<String>, window: &mut Window, cx: &mut App) {
    let key = format!("field:{thing}:{}:{}:{}", field.of, field.table, field.column.name);
    let make = move |window: &mut Window, cx: &mut App| {
        Asked::from(cx.new(|cx| Form::new(thing, Some(field), others, window, cx)))
    };
    open_one_beside(key, "Edit detail", WIDTH, make, window, cx);
}

/// Opens it for a field that other things like this one have. `of` are those who see it there.
pub fn fill(
    (thing, name): (Uuid, SharedString),
    of: Audience,
    column: TableColumn,
    others: Vec<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let key = format!("fill-field:{thing}:{}", column.name);
    let make = move |window: &mut Window, cx: &mut App| {
        let form = cx.new(|cx| {
            let mut form = Form::new(thing, None, others, window, cx);
            form.title.update(cx, |title, cx| title.set_value(column.title.clone(), window, cx));
            form.value = Value::of(Some((&column, &TableCell::default())), window, cx);
            (form.of, form.like) = (of, Some(column));
            form
        });
        Asked::from(form)
    };
    open_one_beside(key, format!("Add detail about {name}"), WIDTH, make, window, cx);
}

/// Opens it for another one. `people` are those who should see it, if they are not the only one, and `others` are the
/// names of fields that things like this one have.
pub fn add(
    (thing, name): (Uuid, SharedString),
    others: Vec<String>,
    people: Vec<Uuid>,
    window: &mut Window,
    cx: &mut App,
) {
    let make = move |window: &mut Window, cx: &mut App| {
        let form = cx.new(|cx| {
            let mut form = Form::new(thing, None, others, window, cx);
            form.suggest(people, cx);
            form
        });
        let first = form.read(cx).title.clone();
        window.defer(cx, move |window, cx| first.update(cx, |field, cx| field.focus(window, cx)));
        Asked::from(form)
    };
    open_one_beside(format!("new-field:{thing}"), format!("Add detail about {name}"), WIDTH, make, window, cx);
}

struct Form {
    thing: Uuid,
    of: Audience,
    /// Nothing for a new one.
    before: Option<Known>,
    /// What others have, if it is for that.
    like: Option<TableColumn>,
    others: Vec<String>,
    title: Entity<InputState>,
    value: Value,
    origins: Loaded<Vec<RowOrigin>>,
    /// Whether somebody has said who can see it. Until then the app may suggest it.
    has_chosen: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

/// What a field holds says how people write it.
enum Value {
    Long(Entity<TextareaState>),
    Short(Entity<InputState>),
    Chosen(Vec<TableCell>, Option<usize>),
}

impl Value {
    fn of(field: Option<(&TableColumn, &TableCell)>, window: &mut Window, cx: &mut Context<Form>) -> Self {
        let long = |text: SharedString, window: &mut Window, cx: &mut Context<Form>| {
            let state = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            Self::Long(state)
        };
        let Some((column, is)) = field else { return long("".into(), window, cx) };
        let choices = choices(column);
        if !choices.is_empty() {
            let chosen = choices.iter().position(|choice| choice.is == is.is);
            return Self::Chosen(choices, chosen);
        }
        let text = to_write(column, is);
        if matches!(column.kind, ColumnKind::Text | ColumnKind::Other) {
            return long(text, window, cx);
        }
        Self::Short(line(example(column), &text, window, cx))
    }

    /// The way somebody has written it. Nothing if it is empty.
    fn written(&self, cx: &App) -> Option<String> {
        let text = match self {
            Self::Long(state) => state.read(cx).value().to_string(),
            Self::Short(state) => state.read(cx).value().to_string(),
            Self::Chosen(choices, chosen) => choices.get((*chosen)?)?.is.clone()?,
        };
        Some(text.trim().to_owned()).filter(|text| !text.is_empty())
    }
}

/// A field with one line, in which Enter saves.
fn line(example: &'static str, text: &str, window: &mut Window, cx: &mut Context<Form>) -> Entity<InputState> {
    let text = text.to_owned();
    let field = cx.new(|cx| InputState::new(window, cx).placeholder(example).default_value(text));
    cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| match event {
        InputEvent::PressEnter { .. } => this.save(window, cx),
        InputEvent::Change => cx.notify(),
        _ => {}
    })
    .detach();
    field
}

impl Form {
    fn new(
        thing: Uuid,
        before: Option<Known>,
        others: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = before.as_ref().map(|field| field.column.title.clone()).unwrap_or_default();
        let title = line("", &title, window, cx);
        let value = Value::of(before.as_ref().map(|field| (&field.column, &field.is)), window, cx);
        if let Some(field) = &before {
            let row = (field.of, field.table.clone(), vec![thing.to_string()]);
            origins::load(row, |this: &mut Self| &mut this.origins, cx);
        }
        let of = before.as_ref().map_or(Audience::Private, |field| field.of);
        let origins = Loaded::default();
        Self {
            thing,
            of,
            before,
            like: None,
            others,
            title,
            value,
            origins,
            has_chosen: false,
            busy: false,
            trouble: None,
        }
    }

    /// Suggests that those who look after somebody together all see it.
    fn suggest(&mut self, people: Vec<Uuid>, cx: &mut Context<Self>) {
        let me = cx.global::<Account>().me.person.id;
        if people.len() < 2 || !people.contains(&me) {
            return;
        }
        let is_they = |others: &[Uuid]| others.len() == people.len() && others.iter().all(|one| people.contains(one));
        if let Some(group) = Circles::all(cx).iter().find(|circle| is_they(&circle.people)) {
            self.of = Audience::Circle(group.id);
            return;
        }
        let session = Account::session(cx);
        let made = online(cx, async move { session.choose_people(None, people).await });
        cx.spawn(async move |this, cx| {
            // Without an answer it stays private, which is never wrong.
            let Ok(circle) = made.await else { return };
            _ = this.update(cx, |this, cx| {
                let audience = Audience::Circle(circle.id);
                Circles::learn(circle, cx);
                if !this.has_chosen {
                    this.of = audience;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn written_title(&self, cx: &App) -> String {
        self.title.read(cx).value().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// What the hub should do. Nothing if it is all as it was.
    fn changed(&self, cx: &App) -> Option<SetField> {
        let (title, is) = (self.written_title(cx), self.value.written(cx));
        let Some(before) = &self.before else {
            let like = self.like.as_ref().filter(|column| column.title == title);
            return Some(SetField { of: self.of, title, is, kind: like.map(|column| column.kind), before: None });
        };
        let was = match &self.value {
            Value::Chosen(..) => before.is.is.clone(),
            _ => Some(to_write(&before.column, &before.is).trim().to_owned()),
        };
        let is_same = is == was;
        if is_same && title == before.column.title && self.of == before.of {
            return None;
        }
        // With another name it is another column, and that can hold what this one does.
        let kind = is_same.then_some(before.column.kind);
        Some(SetField { of: self.of, title, is, kind, before: Some(was_there(before)) })
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.written_title(cx).is_empty() || self.value.written(cx).is_none() {
            return;
        }
        let Some(new) = self.changed(cx) else { return close_dialog(window, cx) };
        (self.busy, self.trouble) = (true, None);
        let (session, thing) = (Account::session(cx), self.thing);
        let answer = online(cx, async move { session.set_field(thing, &new).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(done) => {
                        if let Some(deed) = done.deed {
                            can_undo(async move |session: Session| session.undo_change(deed).await.map(drop), cx);
                        }
                        close_dialog(window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(before) = &self.before else { return };
        let title = before.column.title.clone();
        let none =
            SetField { of: before.of, title: title.clone(), is: None, kind: None, before: Some(was_there(before)) };
        let (session, thing) = (Account::session(cx), self.thing);
        let answer = online(cx, async move { session.set_field(thing, &none).await });
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            cx.update(|cx| match answer {
                Ok(done) => {
                    let Some(deed) = done.deed else { return };
                    let back = async move |session: Session| session.undo_change(deed).await.map(drop);
                    gone(format!("Deleted “{title}”"), back, cx);
                }
                Err(error) => did_not_work("Couldn't delete the detail.", &error, cx),
            });
        })
        .detach();
        close_dialog(window, cx);
    }

    /// The names of other fields that go on the way somebody has begun to write.
    fn suggestions(&self, cx: &mut Context<Self>) -> Option<Div> {
        let begun = self.written_title(cx).to_lowercase();
        let fits = |other: &&String| {
            let other = other.to_lowercase();
            other.contains(&begun) && other != begun
        };
        let names: Vec<String> = self.others.iter().filter(fits).take(MOST_SUGGESTED).cloned().collect();
        let buttons = names.into_iter().enumerate().map(|(at, name)| {
            let choose = name.clone();
            Button::new(("suggested", at), name).small().on_click(cx.listener(move |this, _, window, cx| {
                this.title.update(cx, |title, cx| title.set_value(choose.clone(), window, cx));
                if let Value::Long(value) = &this.value {
                    value.update(cx, |value, cx| value.focus(window, cx));
                }
                cx.notify();
            }))
        });
        let buttons: Vec<Button> = buttons.collect();
        (!buttons.is_empty()).then(|| form_block().flex().flex_wrap().gap(px(6.)).children(buttons))
    }

    fn value(&self, cx: &mut Context<Self>) -> AnyElement {
        const LABEL: &str = "Details";
        match &self.value {
            Value::Long(state) => LongField::new(state, LABEL).height(px(64.)).into_any_element(),
            Value::Short(state) => Field::new(state, LABEL).into_any_element(),
            Value::Chosen(choices, chosen) => {
                // Without a value there is no field.
                let words = choices.iter().filter(|choice| choice.is.is_some());
                let words = words.map(|choice| Picked::from(choice.reads().to_owned())).collect();
                let this = cx.weak_entity();
                let pick = move |index: usize, _: &mut Window, cx: &mut App| {
                    _ = this.update(cx, |this, cx| {
                        if let Value::Chosen(_, chosen) = &mut this.value {
                            *chosen = Some(index);
                        }
                        cx.notify();
                    });
                };
                Choice::new("value", words, *chosen).label(LABEL).in_form().on_pick(pick).into_any_element()
            }
        }
    }

    /// Where this value is from. What is only known of the whole row counts if nothing is known of this column.
    fn sources(&self, cx: &App) -> Option<Div> {
        let (before, origins) = (self.before.as_ref()?, self.origins.ready()?);
        let own = |origin: &&RowOrigin| origin.columns.contains(&before.column.title);
        let own: Vec<&RowOrigin> = origins.iter().filter(own).collect();
        let whole = || origins.iter().filter(|origin| origin.columns.is_empty()).collect();
        origins::list(if own.is_empty() { whole() } else { own }, before.of, cx)
    }
}

fn was_there(field: &Known) -> FieldBefore {
    let (table, column) = (field.table.clone(), field.column.name.clone());
    FieldBefore { of: field.of, table, column, is: field.is.is.clone() }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_whole = !self.written_title(cx).is_empty() && self.value.written(cx).is_some();
        let this = cx.weak_entity();
        let audience = visible_to("audience", self.of, cx, move |audience, _, cx| {
            _ = this.update(cx, |this, cx| {
                (this.of, this.has_chosen) = (audience, true);
                cx.notify();
            });
        });
        let means = form_words(seen_by_means(self.of, cx), cx);
        let save = Button::new("save", if self.before.is_some() { "Save" } else { "Add" })
            .kind(Kind::Primary)
            .needs((!is_whole).then_some("Fill in both fields"))
            .busy(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let delete = self.before.is_some().then(|| {
            Button::new("delete", "Delete")
                .kind(Kind::Danger)
                .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx)))
                .into_any_element()
        });
        let fields = FormGroup::new()
            .child(Field::new(&self.title, "Label"))
            .children(self.suggestions(cx))
            .child(self.value(cx));
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(fields)
            .child(FormGroup::new().child(div().w_full().child(audience).child(means)))
            .child(smooth("sources").children(self.sources(cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(dialog_content(content, window, cx))
            .child(smooth("trouble").in_gap(px(16.)).children(trouble))
            .child(dialog_buttons(save, cancel, delete, cx))
    }
}
