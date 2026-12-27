//! The rows of a table beside each other, only as many of them drawn as are in view.

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, Edges, ElementId, Entity, FontWeight, MouseButton, Pixels, Point, SharedString, Subscription,
    TextAlign, WeakEntity, Window, canvas, div, px,
};
use hub_app::{AccessChip, Fact, seen_by, seen_by_whom};
use hub_client::protocol::{
    Audience,
    tables::{ColumnKind, TableCell, TableColumn, TableRow, TableRows},
};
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
/// The column that says who can see each row is beside the first one, which says what the row is about.
const ACCESS: usize = 1;
const ACCESS_WIDTH: f32 = 170.;

pub struct Grid {
    page: WeakEntity<TablePage>,
    pub columns: Arc<Vec<TableColumn>>,
    pub rows: Vec<TableRow>,
    /// How many there are in all, with what somebody looks for.
    pub count: u64,
    pub can_change: bool,
    pub can_add_columns: bool,
    pub is_about_things: bool,
    /// Everybody who has a table of this name, the most people first.
    pub of: Vec<Audience>,
    /// Whether the rows are for different people, so that each has to say for whom it is.
    has_access: bool,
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

/// Somebody writes in a cell. The rows can move in the meantime, so it goes with what tells its row from all others.
pub struct Editing {
    pub row: Which,
    pub column: usize,
    pub was: Option<String>,
    /// What the field had in it at first.
    pub before: SharedString,
    pub text: Entity<InputState>,
    pub has_failed: bool,
    pub is_saving: bool,
    pub _typing: Subscription,
}

/// Who sees a row, and its key. The rows of different people can have the same key.
pub type Which = (Audience, Vec<String>);

impl Grid {
    pub fn new(page: WeakEntity<TablePage>) -> Self {
        Self {
            page,
            columns: Arc::default(),
            rows: Vec::new(),
            count: 0,
            can_change: false,
            can_add_columns: false,
            is_about_things: false,
            of: Vec::new(),
            has_access: false,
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
        (self.count, self.can_change, self.can_add_columns) = (table.count, table.can_change, table.can_add_columns);
        self.is_about_things = table.is_about_things;
        let has_access = table.card.seen_by.len() > 1;
        let is_other = self.has_access != has_access || *self.columns != table.columns;
        (self.of, self.has_access) = (table.of, has_access);
        if goes_on {
            self.rows.extend(table.rows);
        } else {
            self.rows = table.rows;
        }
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

    /// Which of the columns stands here in the grid. Nothing if it says who can see the rows.
    pub fn at(&self, place: usize) -> Option<usize> {
        match place {
            _ if !self.has_access => Some(place),
            ACCESS => None,
            _ => Some(if place > ACCESS { place - 1 } else { place }),
        }
    }

    /// The names of the columns that people have added.
    pub fn own_titles(&self) -> Vec<String> {
        self.columns.iter().filter(|column| column.is_own).map(|column| column.title.clone()).collect()
    }

    /// Whether the values of this column can be changed. In a table of the hub, those are the ones that somebody has added.
    pub fn can_edit(&self, column: usize) -> bool {
        self.can_change || self.columns.get(column).is_some_and(|column| column.is_own)
    }

    /// There is so much room for all columns. Says whether that is different from before.
    pub fn fit(&mut self, room: Pixels) -> bool {
        let is_other = (self.room - room).abs() > px(1.);
        self.room = room;
        is_other
    }

    /// Columns share what is left, those with words more of it than those with numbers.
    fn width(&self, place: usize) -> Pixels {
        let Some(at) = self.at(place) else { return px(ACCESS_WIDTH) };
        let wanted = |at: usize| self.wanted.get(at).copied().unwrap_or(WIDTHS.0);
        let takes = |at: usize| match self.columns.get(at).map(|column| column.kind) {
            Some(ColumnKind::Text | ColumnKind::Thing | ColumnKind::Other) => wanted(at) * 3.,
            _ => wanted(at),
        };
        let all: f32 = (0..self.columns.len()).map(wanted).sum();
        let shares: f32 = (0..self.columns.len()).map(takes).sum();
        // The table adds an empty column at its end.
        let access = if self.has_access { ACCESS_WIDTH } else { 0. };
        let left = (self.room.as_f32() - access - all - 14.).max(0.);
        px((wanted(at) + left * takes(at) / shares.max(1.)).floor())
    }

    pub fn row_of(&self, (of, key): &Which) -> Option<usize> {
        self.rows.iter().position(|row| !key.is_empty() && row.of == *of && row.key == *key)
    }

    fn is_edited(&self, row: usize, column: usize) -> bool {
        let row = &self.rows[row];
        let is_here =
            |editing: &Editing| editing.column == column && (row.of, &row.key) == (editing.row.0, &editing.row.1);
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

/// Who can see something small, for beside it.
fn seen_by_sign(id: impl Into<ElementId>, of: Audience, cx: &App) -> AccessChip {
    AccessChip::of(id, of, seen_by_whom(of, cx), [Fact::in_the_database()]).icon_only()
}

impl TableDelegate for Grid {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len() + usize::from(self.has_access)
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, place: usize, _: &App) -> Column {
        let Some(at) = self.at(place) else {
            return Column {
                key: "visible to".into(),
                name: "Visible to".into(),
                width: self.width(place),
                paddings: Some(Edges::default()),
                min_width: px(56.),
                ..Column::default()
            };
        };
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
            width: self.width(place),
            // The cells have a menu and a field that go up to their edges.
            paddings: Some(Edges::default()),
            min_width: px(56.),
            ..Column::default()
        }
    }

    fn perform_sort(&mut self, place: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let Some(column) = self.at(place).and_then(|at| self.columns.get(at)) else { return };
        self.sort = match sort {
            ColumnSort::Ascending => Some((column.name.clone(), false)),
            ColumnSort::Descending => Some((column.name.clone(), true)),
            ColumnSort::Default => None,
        };
        let page = self.page.clone();
        cx.defer(move |cx| drop(page.update(cx, |page, cx| page.look_again(cx))));
    }

    fn render_th(&mut self, place: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let style = cx.style();
        let column = self.at(place).map(|at| &self.columns[at]);
        let title = column.map_or("Visible to".into(), |column| SharedString::from(column.title.clone()));
        let about = column.map_or(SharedString::default(), |column| column.about.clone().into());
        // Others who see the table don't know of this column.
        let only = column.map_or(&[][..], |column| &column.only).iter().enumerate();
        let only = only.map(|(at, of)| seen_by_sign(("column-access", at), *of, cx)).collect::<Vec<_>>();
        div()
            .id(("title", place))
            .flex_1()
            .min_w_0()
            .pl(SIDE)
            .flex()
            .items_center()
            .gap(px(6.))
            .text_caption(&style)
            .font_weight(FontWeight::MEDIUM)
            .child(div().min_w_0().truncate().child(title))
            .children(only)
            .when(!about.is_empty(), |this| {
                this.tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx))
            })
    }

    fn render_td(
        &mut self,
        row: usize,
        place: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let page = self.page.clone();
        let cell = div().id(("cell", place)).relative().size_full().flex().items_center().gap(px(10.)).px(SIDE);
        let cell = cell.right_click_menu(move |_, cx| deeds(&page, row, place, cx));
        let Some(at) = self.at(place) else {
            let of = self.rows[row].of;
            let chip = AccessChip::of("row-access", of, seen_by_whom(of, cx), [Fact::in_the_database()]);
            return cell.child(chip.plain()).into_any_element();
        };
        if self.is_edited(row, at)
            && let Some(editing) = &self.editing
        {
            return self.field(editing, cx).into_any_element();
        }
        let style = cx.style();
        let c = &style.colors;
        let is_number = self.columns[at].kind == ColumnKind::Number;
        let said = |(at, said): (usize, &TableCell)| {
            // One line is enough to know it again.
            let text: SharedString = said.reads().lines().next().unwrap_or_default().to_owned().into();
            let sign = said.of.map(|of| seen_by_sign(("value-access", at), of, cx));
            let value = div().min_w_0().flex().items_center().gap(px(5.));
            value.child(div().min_w_0().truncate().child(text)).children(sign)
        };
        let values = &self.rows[row].cells[at];
        let values = std::iter::once(values).chain(&values.others).enumerate().map(said).collect::<Vec<_>>();
        let below = (self.selected == Some((row, place))).then(|| {
            let place = self.place.clone();
            let keep = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| place.set(bounds.bottom_left());
            canvas(keep, |_, (), _, _| {}).absolute().inset_0()
        });
        cell.text_body(&style)
            .when(at > 0 && !is_number, |this| this.text_color(c.text_secondary))
            .when(is_number, |this| this.justify_end())
            .children(values)
            .children(below)
            .into_any_element()
    }

    fn cell_label(&self, row: usize, place: usize, cx: &App) -> Option<SharedString> {
        let row = self.rows.get(row)?;
        match self.at(place) {
            Some(at) => Some(row.cells.get(at)?.reads().to_owned().into()),
            None => Some(seen_by(row.of, cx)),
        }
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
            is_own: true,
            only: Vec::new(),
            choices: Vec::new(),
        };
        let cell = |text: &str| TableCell { is: Some(text.into()), ..TableCell::default() };
        let row = TableRow {
            of: Audience::Home,
            key: Vec::new(),
            cells: vec![cell("12"), cell("Replaced the valve"), cell(&"a".repeat(500))],
        };
        let widths = widths(&[column("Id"), column("Work"), column("Notes")], &[row]);
        assert_eq!((widths[0], widths[2]), (WIDTHS.0, WIDTHS.1));
        assert!(widths[1] > 150. && widths[1] < 250.);
    }
}
