//! The rows of a table beside each other, only as many of them drawn as are in view.

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, Edges, Entity, FontWeight, MouseButton, Pixels, Point, SharedString, Subscription, TextAlign,
    WeakEntity, Window, canvas, div, px,
};
use hub_client::protocol::tables::{ColumnKind, TableColumn, TableRow, TableRows};
use hub_ui::{ActiveStyle, RightClickMenu, StyledText};

use super::table::{TablePage, deeds};

pub const ROW: Pixels = px(40.);
const SIDE: Pixels = px(14.);
/// How wide a column can get by itself. Whoever wants more of it pulls at its edge.
const WIDTHS: (f32, f32) = (92., 340.);
/// About as much as a letter takes.
const LETTER: f32 = 7.4;
/// For the sides of a cell and the arrow that says how the rows are sorted.
const AROUND: f32 = 48.;
/// So many rows say how wide the columns should be.
const MEASURED: usize = 60;

pub struct Grid {
    page: WeakEntity<TablePage>,
    pub columns: Arc<Vec<TableColumn>>,
    pub rows: Vec<TableRow>,
    /// How many there are in all, with what somebody looks for.
    pub count: u64,
    pub can_change: bool,
    /// The column that somebody has sorted by, and whether the largest come first.
    pub sort: Option<(String, bool)>,
    pub is_loading: bool,
    pub editing: Option<Editing>,
    /// How wide the columns want to be, and how much room there is for all of them.
    wanted: Vec<f32>,
    room: Pixels,
    pub selected: Option<(usize, usize)>,
    /// Below the selected cell, for a menu that belongs to it.
    pub place: Rc<Cell<Point<Pixels>>>,
}

/// Somebody writes in a cell. The rows can move in the meantime, so it goes with the key of its row.
pub struct Editing {
    pub key: Vec<String>,
    pub column: usize,
    pub was: Option<String>,
    /// What the field had in it at first.
    pub before: SharedString,
    pub text: Entity<InputState>,
    pub has_failed: bool,
    pub is_saving: bool,
    pub _typing: Subscription,
}

impl Grid {
    pub fn new(page: WeakEntity<TablePage>) -> Self {
        Self {
            page,
            columns: Arc::default(),
            rows: Vec::new(),
            count: 0,
            can_change: false,
            sort: None,
            is_loading: false,
            editing: None,
            wanted: Vec::new(),
            room: px(0.),
            selected: None,
            place: Rc::default(),
        }
    }

    /// Takes what the hub has sent. With `goes_on` these are the rows behind those that are there. Says whether the columns
    /// are others now.
    pub fn take(&mut self, table: TableRows, goes_on: bool) -> bool {
        self.is_loading = false;
        (self.count, self.can_change) = (table.count, table.can_change);
        if goes_on {
            self.rows.extend(table.rows);
        } else {
            self.rows = table.rows;
        }
        let is_other = *self.columns != table.columns;
        if is_other {
            self.columns = Arc::new(table.columns);
        }
        // An empty table says nothing about how wide its columns should be.
        if is_other || (self.wanted.is_empty() && !self.rows.is_empty()) {
            self.wanted = widths(&self.columns, &self.rows);
            return true;
        }
        false
    }

    /// There is so much room for all columns. Says whether that is different from before.
    pub fn fit(&mut self, room: Pixels) -> bool {
        let is_other = (self.room - room).abs() > px(1.);
        self.room = room;
        is_other
    }

    /// Columns share what is left, those with words more of it than those with numbers.
    fn width(&self, at: usize) -> Pixels {
        let wanted = |at: usize| self.wanted.get(at).copied().unwrap_or(WIDTHS.0);
        let takes = |at: usize| match self.columns.get(at).map(|column| column.kind) {
            Some(ColumnKind::Text | ColumnKind::Thing | ColumnKind::Other) => wanted(at) * 3.,
            _ => wanted(at),
        };
        let all: f32 = (0..self.columns.len()).map(wanted).sum();
        let shares: f32 = (0..self.columns.len()).map(takes).sum();
        // The table adds an empty column at its end.
        let left = (self.room.as_f32() - all - 14.).max(0.);
        px((wanted(at) + left * takes(at) / shares.max(1.)).floor())
    }

    pub fn row_of(&self, key: &[String]) -> Option<usize> {
        self.rows.iter().position(|row| !key.is_empty() && row.key == key)
    }

    fn is_edited(&self, row: usize, column: usize) -> bool {
        let is_here = |editing: &Editing| editing.column == column && self.rows[row].key == editing.key;
        self.editing.as_ref().is_some_and(is_here)
    }

    fn field(&self, editing: &Editing, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let line = if editing.has_failed { c.critical } else { c.accent };
        let input = Input::new(&editing.text)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .readonly(editing.is_saving)
            .px(px(0.))
            .py(px(0.))
            .text_color(c.text)
            .letters(style.metrics.body);
        div()
            .size_full()
            .flex()
            .items_center()
            .px(SIDE - px(2.))
            .border_2()
            .border_color(line)
            .bg(c.field_focused)
            // The table would take the keys back.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(input)
    }
}

fn widths(columns: &[TableColumn], rows: &[TableRow]) -> Vec<f32> {
    let letters = |at: usize| {
        let cells = rows.iter().take(MEASURED).filter_map(|row| row.cells.get(at));
        cells.map(|cell| cell.reads().chars().take(80).count()).max().unwrap_or(0)
    };
    let width = |(at, column): (usize, &TableColumn)| {
        let most = letters(at).max(column.title.chars().count());
        (most as f32 * LETTER + AROUND).clamp(WIDTHS.0, WIDTHS.1)
    };
    columns.iter().enumerate().map(width).collect()
}

impl TableDelegate for Grid {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, at: usize, _: &App) -> Column {
        let Some(column) = self.columns.get(at) else { return Column::default() };
        let is_number = column.kind == ColumnKind::Number;
        let sort = match &self.sort {
            Some((name, true)) if *name == column.name => ColumnSort::Descending,
            Some((name, false)) if *name == column.name => ColumnSort::Ascending,
            _ => ColumnSort::Default,
        };
        Column {
            key: column.name.clone().into(),
            name: column.title.clone().into(),
            align: if is_number { TextAlign::Right } else { TextAlign::Left },
            sort: Some(sort),
            width: self.width(at),
            // The cells have a menu and a field that go up to their edges.
            paddings: Some(Edges::default()),
            min_width: px(56.),
            ..Column::default()
        }
    }

    fn perform_sort(&mut self, at: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let Some(column) = self.columns.get(at) else { return };
        self.sort = match sort {
            ColumnSort::Ascending => Some((column.name.clone(), false)),
            ColumnSort::Descending => Some((column.name.clone(), true)),
            ColumnSort::Default => None,
        };
        let page = self.page.clone();
        cx.defer(move |cx| drop(page.update(cx, |page, cx| page.look_again(cx))));
    }

    fn render_th(&mut self, at: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let style = cx.style();
        let column = &self.columns[at];
        let about: SharedString = column.about.clone().into();
        div()
            .id(("title", at))
            .flex_1()
            .min_w_0()
            .pl(SIDE)
            .truncate()
            .text_caption(&style)
            .font_weight(FontWeight::MEDIUM)
            .child(column.title.clone())
            .when(!about.is_empty(), |this| {
                this.tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx))
            })
    }

    fn render_td(
        &mut self,
        row: usize,
        at: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if self.is_edited(row, at)
            && let Some(editing) = &self.editing
        {
            return self.field(editing, cx).into_any_element();
        }
        let style = cx.style();
        let c = &style.colors;
        let (cell, column) = (&self.rows[row].cells[at], &self.columns[at]);
        // One line is enough to know it again.
        let text: SharedString = cell.reads().lines().next().unwrap_or_default().to_owned().into();
        let is_number = column.kind == ColumnKind::Number;
        let place = (self.selected == Some((row, at))).then(|| {
            let place = self.place.clone();
            let keep = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| place.set(bounds.bottom_left());
            canvas(keep, |_, (), _, _| {}).absolute().inset_0()
        });
        let page = self.page.clone();
        div()
            .id(("cell", at))
            .relative()
            .size_full()
            .flex()
            .items_center()
            .px(SIDE)
            .text_body(&style)
            .when(at > 0 && !is_number, |this| this.text_color(c.text_secondary))
            .when(is_number, |this| this.justify_end())
            .child(div().min_w_0().truncate().child(text))
            .children(place)
            .right_click_menu(move |_, cx| deeds(&page, row, at, cx))
            .into_any_element()
    }

    fn cell_label(&self, row: usize, at: usize, _: &App) -> Option<SharedString> {
        Some(self.rows.get(row)?.cells.get(at)?.reads().to_owned().into())
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let words = if self.is_loading { "" } else { "No rows" };
        div().w_full().py(px(26.)).flex().justify_center().text_note(&cx.style()).child(words)
    }

    fn has_more(&self, _: &App) -> bool {
        !self.is_loading && (self.rows.len() as u64) < self.count
    }

    fn load_more(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        if std::mem::replace(&mut self.is_loading, true) {
            return;
        }
        let page = self.page.clone();
        cx.defer(move |cx| drop(page.update(cx, |page, cx| page.go_on(cx))));
    }

    fn cell_text(&self, row: usize, at: usize, cx: &App) -> String {
        self.cell_label(row, at, cx).unwrap_or_default().into()
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::tables::TableCell;

    use super::*;

    #[test]
    fn columns_are_as_wide_as_what_stands_in_them() {
        let column = |title: &str| TableColumn {
            name: title.to_lowercase(),
            title: title.into(),
            about: String::new(),
            kind: ColumnKind::Text,
            is_required: false,
            is_fixed: false,
            has_default: false,
            choices: Vec::new(),
        };
        let cell = |text: &str| TableCell { is: Some(text.into()), ..TableCell::default() };
        let row =
            TableRow { key: Vec::new(), cells: vec![cell("12"), cell("Replaced the valve"), cell(&"a".repeat(500))] };
        let widths = widths(&[column("Id"), column("Work"), column("Notes")], &[row]);
        assert_eq!((widths[0], widths[2]), (WIDTHS.0, WIDTHS.1));
        assert!(widths[1] > 150. && widths[1] < 250.);
    }
}
