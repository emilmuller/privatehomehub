//! A form for one column of a table: what it is called, what it holds and what it means.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Task, Window, div, px};
use hub_client::protocol::{
    Audience,
    tables::{ColumnKind, TableChange, TableColumn},
};
use hub_fields_ui::values::name_of;
use hub_ui::{
    Asked, Button, Choice, Field, FormGroup, Kind, Notice, Picked, Tone, close_dialog, dialog_buttons, dialog_content,
    open_dialog, smooth,
};

use super::{seen_by_one_of, table::TablePage};

/// What somebody can choose for a new one.
const KINDS: [ColumnKind; 7] = [
    ColumnKind::Text,
    ColumnKind::Number,
    ColumnKind::YesOrNo,
    ColumnKind::Date,
    ColumnKind::Time,
    ColumnKind::Moment,
    ColumnKind::Thing,
];

/// Opens it for a column in the tables of these people, or for a new one in one of them. What somebody saves there goes
/// through `page`, where it can be undone.
pub fn edit_column(
    page: Entity<TablePage>,
    of: Vec<Audience>,
    column: Option<TableColumn>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = if column.is_some() { "Edit column" } else { "New column" };
    let make = move |window: &mut Window, cx: &mut App| {
        let form = cx.new(|cx| ColumnForm::new(page, of, column, window, cx));
        let first = form.read(cx).first();
        window.defer(cx, move |window, cx| first.update(cx, |field, cx| field.focus(window, cx)));
        Asked::from(form)
    };
    open_dialog(title, px(460.), make, window, cx);
}

struct ColumnForm {
    page: Entity<TablePage>,
    of: Vec<Audience>,
    /// The one of them who gets a new one.
    chosen: usize,
    /// Nothing for a new one.
    before: Option<TableColumn>,
    title: Entity<InputState>,
    about: Entity<InputState>,
    kind: usize,
    saving: Option<Task<()>>,
    trouble: Option<SharedString>,
}

impl ColumnForm {
    fn new(
        page: Entity<TablePage>,
        of: Vec<Audience>,
        before: Option<TableColumn>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut line = |text: Option<&String>, hint: &'static str| {
            let text = text.cloned().unwrap_or_default();
            let line = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text));
            cx.subscribe_in(&line, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.save(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            line
        };
        let title = line(before.as_ref().map(|column| &column.title), "Required");
        let about = line(before.as_ref().map(|column| &column.about), "Optional");
        Self { page, of, chosen: 0, before, title, about, kind: 0, saving: None, trouble: None }
    }

    /// One that the hub or a rule of the table needs keeps its name.
    fn has_fixed_name(&self) -> bool {
        self.before.as_ref().is_some_and(|column| !column.is_own)
    }

    fn first(&self) -> Entity<InputState> {
        if self.has_fixed_name() { self.about.clone() } else { self.title.clone() }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let (title, about) = (written(&self.title), written(&self.about));
        if self.saving.is_some() || title.is_empty() {
            return;
        }
        let changes = match &self.before {
            None => vec![TableChange::AddColumn { title, about, kind: KINDS[self.kind] }],
            Some(before) => {
                let column = before.name.clone();
                let explain = (about != before.about)
                    .then(|| TableChange::Explain { column: Some(column.clone()), about: about.clone() });
                // Its name comes last, because everything else asks for it by the one that it has now.
                let rename = (title != before.title).then(|| TableChange::RenameColumn { column, title });
                explain.into_iter().chain(rename).collect()
            }
        };
        if changes.is_empty() {
            return close_dialog(window, cx);
        }
        let meant = self.before.as_ref().map(|before| before.about.clone()).unwrap_or_default();
        self.run(changes, meant, window, cx);
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = &self.before {
            self.run(vec![TableChange::RemoveColumn { column: before.name.clone() }], String::new(), window, cx);
        }
    }

    /// `meant` is what the column meant before, to change it back.
    fn run(&mut self, changes: Vec<TableChange>, meant: String, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page.clone();
        let of = if self.before.is_some() { &self.of[..] } else { &self.of[self.chosen..=self.chosen] };
        let changes = of.iter().flat_map(|of| changes.iter().map(|change| (*of, change.clone()))).collect();
        let answer = page.update(cx, |page, cx| page.change_all(changes, meant, cx));
        self.trouble = None;
        self.saving = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = None;
                match answer {
                    Ok(()) => close_dialog(window, cx),
                    Err(why) => this.trouble = Some(why),
                }
                page.update(cx, |page, cx| page.said(Ok(()), cx));
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for ColumnForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_name = !self.title.read(cx).value().trim().is_empty();
        let name = (!self.has_fixed_name()).then(|| Field::new(&self.title, "Name"));
        let kind = self.before.is_none().then(|| {
            let this = cx.weak_entity();
            let kinds = KINDS.iter().map(|kind| Picked::from(name_of(*kind))).collect();
            Choice::new("kind", kinds, Some(self.kind)).label("Type").on_pick(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.kind = index;
                    cx.notify();
                });
            })
        });
        let seen_by = (self.before.is_none() && self.of.len() > 1).then(|| {
            let this = cx.weak_entity();
            seen_by_one_of(&self.of, self.chosen, cx).on_pick(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.chosen = index;
                    cx.notify();
                });
            })
        });
        let save = Button::new("save-column", if self.before.is_some() { "Save" } else { "Add" })
            .primary()
            .needs((!has_name).then_some("Enter a name"))
            .busy(self.saving.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel =
            Button::cancel("cancel-column").kind(Kind::Standard).on_click(|_, window, cx| close_dialog(window, cx));
        let delete = self.before.as_ref().filter(|column| column.is_own).map(|_| {
            Button::new("delete-column", "Delete")
                .kind(Kind::Danger)
                .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx)))
                .into_any_element()
        });
        let about = Field::new(&self.about, "Description").hint("Your assistant reads it before it uses the table.");
        let fields = FormGroup::new().children(name).children(kind).child(about);
        let seen_by = seen_by.map(|seen_by| FormGroup::new().child(seen_by));
        let fields = div().flex().flex_col().gap(px(16.)).child(fields).children(seen_by);
        let trouble = self.trouble.clone().map(|why| Notice::new(Tone::Critical, "Couldn't save").text(why));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(dialog_content(fields, window, cx))
            .child(smooth("trouble").in_gap(px(16.)).children(trouble))
            .child(dialog_buttons(save, cancel, delete, cx))
    }
}
