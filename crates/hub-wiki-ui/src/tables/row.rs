//! A form with all values of one row, or for a new one.

use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Task, Window, div, px};
use hub_app::Loaded;
use hub_client::protocol::{
    Audience,
    tables::{ChangedCell, ColumnKind, NewCell, RowOrigin, TableChange, TableColumn, TableRow},
};
use hub_ui::{
    Asked, Button, Choice, Field, Kind, Notice, Picked, Tone, close_dialog, dialog_buttons, dialog_content,
    open_dialog, smooth,
};

use super::{
    origins,
    table::{TablePage, choices, to_write},
};

/// Opens it. What somebody saves there goes through `page`, where it can be undone. `table` is whose it is, and its name.
pub fn edit_row(
    page: Entity<TablePage>,
    table: (Audience, String),
    columns: Arc<Vec<TableColumn>>,
    row: Option<TableRow>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = if row.is_some() { "Edit row" } else { "New row" };
    let make = move |window: &mut Window, cx: &mut App| {
        let form = cx.new(|cx| RowForm::new(page, table, &columns, row, window, cx));
        let focus = form.focus_handle(cx);
        Asked::focused(form, focus)
    };
    open_dialog(title, px(460.), make, window, cx);
}

struct RowForm {
    page: Entity<TablePage>,
    of: Audience,
    /// Nothing for a new one.
    row: Option<TableRow>,
    values: Vec<Value>,
    /// Where they are from.
    origins: Loaded<Vec<RowOrigin>>,
    saving: Option<Task<()>>,
    trouble: Option<SharedString>,
    focus: FocusHandle,
}

struct Value {
    column: TableColumn,
    was: Option<String>,
    input: In,
}

enum In {
    Text { state: Entity<InputState>, before: SharedString },
    Chosen(Option<usize>),
}

/// What somebody could write in an empty field.
fn example(column: &TableColumn) -> &'static str {
    match column.kind {
        _ if column.has_default => "Automatic",
        ColumnKind::Date => "14 Oct 2026",
        ColumnKind::Time => "14:30",
        ColumnKind::Moment => "14 Oct 2026, 14:30",
        _ => "",
    }
}

impl RowForm {
    fn new(
        page: Entity<TablePage>,
        (of, name): (Audience, String),
        columns: &[TableColumn],
        row: Option<TableRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let value = |(at, column): (usize, &TableColumn)| {
            let cell = row.as_ref().and_then(|row| row.cells.get(at)).cloned().unwrap_or_default();
            // Nobody can change a part of a text.
            if column.is_fixed || cell.is_cut {
                return None;
            }
            let choices = choices(column);
            let input = if choices.is_empty() {
                let before = to_write(column, &cell);
                let state =
                    cx.new(|cx| InputState::new(window, cx).placeholder(example(column)).default_value(before.clone()));
                In::Text { state, before }
            } else {
                let is_there = row.is_some() || !column.has_default;
                In::Chosen(choices.iter().position(|choice| is_there && choice.is == cell.is))
            };
            Some(Value { column: column.clone(), was: cell.is, input })
        };
        let values = columns.iter().enumerate().filter_map(value).collect();
        if let Some(row) = row.as_ref().filter(|row| !row.key.is_empty()) {
            origins::load((of, name, row.key.clone()), |this: &mut Self| &mut this.origins, cx);
        }
        let origins = Loaded::default();
        Self { page, of, row, values, origins, saving: None, trouble: None, focus: cx.focus_handle() }
    }

    /// What is different from before. For a new row, this is everything that somebody has filled in.
    fn changed(&self, cx: &App) -> Vec<ChangedCell> {
        let changed = self.values.iter().filter_map(|value| {
            let is = match &value.input {
                In::Text { state, before } => {
                    let text = state.read(cx).value();
                    if text == *before {
                        return None;
                    }
                    Some(text.to_string()).filter(|text| !text.trim().is_empty())
                }
                In::Chosen(chosen) => choices(&value.column).get((*chosen)?)?.is.clone(),
            };
            let now = NewCell { column: value.column.name.clone(), is };
            (now.is != value.was).then(|| ChangedCell { was: value.was.clone(), now })
        });
        changed.collect()
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.is_some() {
            return;
        }
        let cells = self.changed(cx);
        let change = match &self.row {
            Some(_) if cells.is_empty() => return close_dialog(window, cx),
            Some(row) => TableChange::Set { key: row.key.clone(), cells },
            None => TableChange::Add { cells: cells.into_iter().map(|cell| cell.now).collect() },
        };
        let page = self.page.clone();
        let answer = page.update(cx, |page, cx| page.change(change, cx));
        self.saving = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(()) => {
                        close_dialog(window, cx);
                        page.update(cx, |page, cx| page.said(Ok(()), cx));
                    }
                    Err(why) => (this.saving, this.trouble) = (None, Some(why)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn field(&self, at: usize, value: &Value, cx: &mut Context<Self>) -> AnyElement {
        let column = &value.column;
        let label = column.title.clone();
        match &value.input {
            In::Text { state, .. } => {
                let field = Field::new(state, label);
                if column.about.is_empty() { field } else { field.hint(column.about.clone()) }.into_any_element()
            }
            In::Chosen(chosen) => {
                let choices = choices(column);
                let words = choices.iter().map(|choice| match &choice.is {
                    Some(_) => Picked::from(choice.reads().to_owned()),
                    None => Picked::from("Empty"),
                });
                let this = cx.weak_entity();
                let choice = Choice::new(("value", at), words.collect(), *chosen)
                    .label(label)
                    .placeholder(if column.has_default { "Automatic" } else { "Choose" });
                choice
                    .on_pick(move |index, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.values[at].input = In::Chosen(Some(index));
                            cx.notify();
                        });
                    })
                    .into_any_element()
            }
        }
    }
}

impl Focusable for RowForm {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let first = self.values.iter().find_map(|value| match &value.input {
            In::Text { state, .. } => Some(state.focus_handle(cx)),
            In::Chosen(_) => None,
        });
        first.unwrap_or_else(|| self.focus.clone())
    }
}

impl Render for RowForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fields = (0..self.values.len()).map(|at| self.field(at, &self.values[at], cx)).collect::<Vec<_>>();
        let trouble =
            self.trouble.clone().map(|why| Notice::new(Tone::Critical, "Couldn't save").text(why).into_any_element());
        let save = Button::new("save-row", if self.row.is_some() { "Save" } else { "Add" })
            .primary()
            .busy(self.saving.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel =
            Button::cancel("cancel-row").kind(Kind::Standard).on_click(|_, window, cx| close_dialog(window, cx));
        let from = self.origins.ready().and_then(|origins| origins::list(origins, self.of, &self.page, cx));
        let from = smooth("origins").in_gap(px(14.)).children(from);
        let fields = div().flex().flex_col().gap(px(14.)).pb(px(6.)).children(fields).child(from);
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(dialog_content(fields, window, cx))
            .child(smooth("trouble").children(trouble))
            .child(dialog_buttons(save, cancel, None, cx))
    }
}
