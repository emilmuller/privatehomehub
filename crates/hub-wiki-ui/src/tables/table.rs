//! One table: what it is for, its rows to read and to change, what its columns mean, and how the assistant should use it.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::component::Sizable;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::{DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, Context, Entity, EventEmitter, Focusable, KeyDownEvent, Pixels,
    SharedString, Subscription, Task, WeakEntity, Window, canvas, div, px,
};
use hub_app::{
    AccessChip, Account, AskHub, Fact, Loaded, can_undo, failure, gone, on_change_of, online, seen_by, seen_by_whom,
    words::many,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        tables::{
            ChangedCell, Field as Known, MOST_TABLE_ROWS, NewCell, TABLE_ROWS, TableCard, TableCell, TableChange,
            TableChanged, TableColumn, TableRow, TableRows, TableView,
        },
        wiki::{AppliesTo, Topic},
    },
};
use hub_elements_ui::ask_to_change;
use hub_fields_ui::{
    edit as edit_detail, fill as fill_detail,
    values::{choices, kind_of, to_write},
};
use hub_instructions_ui::Instructions;
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Field, Icon, Kind, Notice, PAGE_EDGE, Picked, Scrolls, Segmented, StyledText,
    Tone, Toolbar, intro, open_menu, page_column, paper, screen, smooth,
};

use uuid::Uuid;

use super::{
    all_of,
    column::edit_column,
    grid::{Editing, Grid, ROW, Which},
    row::edit_row,
};
use crate::reading::Leads;

/// Between the last letter and the question to the hub.
const PAUSE: Duration = Duration::from_millis(200);
/// Whatever has more letters is not read in a cell.
const LONG: usize = 90;

const NOT_APART: &str = "Nothing tells the rows of this table apart. Ask your assistant to change them.";

/// What somebody looks at of a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Rows,
    Columns,
    Instructions,
}

/// Which rows are asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// The first ones, because somebody looks for something else now.
    Anew,
    /// As many as are there, because some of them have changed.
    Again,
    /// The next ones.
    More,
}

pub struct TablePage {
    name: String,
    card: Loaded<TableCard>,
    grid: Entity<TableState<Grid>>,
    shown: Shown,
    search: Entity<InputState>,
    searching: Option<Task<()>>,
    /// Counts the questions to the hub. Only the answer to the last one is wanted.
    asked: usize,
    instructions: Option<Entity<Instructions>>,
    explaining: Option<Explaining>,
    trouble: Option<SharedString>,
    room: Rc<Cell<Pixels>>,
}

/// Somebody writes what the table is for.
struct Explaining {
    was: String,
    text: Entity<InputState>,
    is_busy: bool,
    _typing: Subscription,
}

/// How somebody changes a value.
enum Way {
    /// Where it stands, in the table of these people.
    Here(Audience),
    /// As a detail of the thing that the row is about, for only some of those who see the row.
    Detail(Uuid, Known),
    /// The same for one that isn't there yet.
    NewDetail(Uuid, Audience),
    /// Not at all, and why.
    No(SharedString),
}

/// How something is undone.
enum Back {
    Deed(Uuid),
    Change(Audience, String, TableChange),
}

impl Back {
    /// Undoes them all, the last one first.
    async fn all(all: Vec<Self>, session: Session) -> Result<(), Error> {
        for back in all.into_iter().rev() {
            match back {
                Self::Deed(deed) => drop(session.undo_change(deed).await?),
                Self::Change(of, table, change) => drop(session.change_wiki_table(of, &table, &change).await?),
            }
        }
        Ok(())
    }
}

impl EventEmitter<Leads> for TablePage {}

impl TablePage {
    pub fn new(name: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let page = cx.weak_entity();
        let grid = cx.new(|cx| {
            TableState::new(Grid::new(page), window, cx)
                .cell_selectable(true)
                .row_selectable(false)
                .row_header(false)
                .col_selectable(false)
                .col_movable(false)
        });
        cx.observe(&grid, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&grid, window, Self::on_grid).detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.searching = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PAUSE).await;
                    let _ = this.update(cx, |this, cx| this.fetch(Ask::Anew, cx));
                }));
            }
        })
        .detach();
        let from = vec!["wiki".into(), "entities".into(), name.into(), format!("{name}_details").into()];
        on_change_of(cx, from, |this, cx| this.fetch(Ask::Again, cx));
        let mut this = Self {
            name: name.into(),
            card: Loaded::Loading,
            grid,
            shown: Shown::Rows,
            search,
            searching: None,
            asked: 0,
            instructions: None,
            explaining: None,
            trouble: None,
            room: Rc::default(),
        };
        this.fetch(Ask::Anew, cx);
        this
    }

    pub fn title(&self) -> Option<SharedString> {
        self.card.ready().map(|card| card.title.clone().into())
    }

    fn grid<'a>(&self, cx: &'a App) -> &'a Grid {
        self.grid.read(cx).delegate()
    }

    /// Something else is looked for now, or in another order.
    pub fn look_again(&mut self, cx: &mut Context<Self>) {
        self.fetch(Ask::Anew, cx);
    }

    /// Somebody comes to the end of what is there.
    pub fn go_on(&mut self, cx: &mut Context<Self>) {
        self.fetch(Ask::More, cx);
    }

    fn fetch(&mut self, ask: Ask, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let grid = self.grid(cx);
        let there = grid.rows.len() as u64;
        let view = TableView {
            from: if ask == Ask::More { there } else { 0 },
            find: self.search.read(cx).value().trim().to_owned(),
            sort: grid.sort.as_ref().map(|(column, _)| column.clone()),
            descending: grid.sort.as_ref().is_some_and(|(_, descending)| *descending),
            most: (ask == Ask::Again && there > TABLE_ROWS).then_some(there.min(MOST_TABLE_ROWS)),
        };
        let (session, name) = (Account::session(cx), self.name.clone());
        cx.ask(async move { session.table(&name, &view).await }, move |this, answer, cx| {
            if this.asked != asked {
                return;
            }
            match answer {
                Ok(table) => this.arrived(table, ask, cx),
                Err(error) if error.is_not_found() => cx.emit(Leads::Away),
                Err(error) => {
                    let words = failure(&error, cx);
                    this.grid.update(cx, |grid, _| grid.delegate_mut().is_loading = false);
                    match &this.card {
                        Loaded::Ready(_) => this.trouble = Some(words),
                        _ => this.card = Loaded::Failed(words),
                    }
                }
            }
            cx.notify();
        })
        .detach();
    }

    fn arrived(&mut self, table: TableRows, ask: Ask, cx: &mut Context<Self>) {
        self.card = Loaded::Ready(table.card.clone());
        self.grid.update(cx, |grid, cx| {
            if grid.delegate_mut().take(table, ask == Ask::More) {
                grid.refresh(cx);
            }
            if ask == Ask::Anew && !grid.delegate().rows.is_empty() {
                grid.scroll_to_row(0, cx);
            }
            cx.notify();
        });
    }

    fn on_grid(
        &mut self,
        grid: &Entity<TableState<Grid>>,
        event: &TableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match *event {
            TableEvent::SelectCell(row, column) => {
                grid.update(cx, |grid, _| grid.delegate_mut().selected = Some((row, column)));
            }
            TableEvent::ClearSelection => grid.update(cx, |grid, _| grid.delegate_mut().selected = None),
            // The cell says where it is when it is drawn next.
            TableEvent::DoubleClickedCell(row, column) => {
                cx.on_next_frame(window, move |this, window, cx| this.edit(row, column, 0, window, cx));
            }
            _ => {}
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, column)) = self.grid(cx).selected else { return };
        if self.grid(cx).editing.is_some() {
            if event.keystroke.key == "escape" {
                self.stop_editing(window, cx);
            }
            return;
        }
        let keys = &event.keystroke;
        match keys.key.as_str() {
            "enter" | "f2" => self.edit(row, column, 0, window, cx),
            "delete" | "backspace" => self.empty(row, column, window, cx),
            "c" if keys.modifiers.secondary(cx) => self.copy(row, column, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        self.grid.update(cx, |grid, cx| {
            grid.delegate_mut().editing = None;
            window.focus(&grid.focus_handle(cx), cx);
            cx.notify();
        });
        cx.notify();
    }

    fn copy(&self, row: usize, column: usize, cx: &mut App) {
        let text = self.grid(cx).cell_text(row, column, cx);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// How somebody can change a value by hand.
    fn way(&self, row: &TableRow, column: &TableColumn, cell: &TableCell, cx: &App) -> Way {
        let grid = self.grid(cx);
        // What is only for some of those who see the row belongs to the thing that it is about.
        let thing = row.key.first().filter(|_| grid.is_about_things).and_then(|key| key.parse().ok());
        match (cell.of, thing) {
            _ if column.is_fixed => Way::No("This value is filled in automatically.".into()),
            _ if row.key.is_empty() => Way::No(NOT_APART.into()),
            _ if cell.is_cut => Way::No("This text is too long to edit here. Ask your assistant to change it.".into()),
            (Some(of), Some(thing)) => {
                let is_from_hub = self.card.ready().is_some_and(|card| card.is_from_hub);
                let table = if is_from_hub { format!("{}_details", self.name) } else { self.name.clone() };
                let is = TableCell { of: None, others: Vec::new(), ..cell.clone() };
                Way::Detail(thing, Known { of, table, column: column.clone(), is })
            }
            _ if column.only.is_empty() || column.only.contains(&row.of) => Way::Here(row.of),
            (_, Some(thing)) => Way::NewDetail(thing, column.only[0]),
            _ => {
                let of = all_of(&column.only, cx);
                Way::No(format!("Only rows that are visible to {of} have “{}”.", column.title).into())
            }
        }
    }

    fn refuse(&mut self, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.trouble = Some(why.into());
        cx.notify();
    }

    /// Changes one of the values in a cell, which can be there for different people. `place` is where it is in the grid.
    fn edit(&mut self, row: usize, place: usize, which: usize, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.grid(cx);
        let Some(at) = grid.at(place).filter(|at| grid.can_edit(*at)) else { return };
        let Some((line, column)) = grid.rows.get(row).zip(grid.columns.get(at)) else { return };
        let Some(cell) = values(&line.cells[at]).nth(which) else { return };
        let of = match self.way(line, column, cell, cx) {
            Way::Here(of) => of,
            Way::Detail(thing, known) => return edit_detail(thing, known, grid.own_titles(), window, cx),
            Way::NewDetail(thing, of) => {
                let name = line.cells.first().map(|cell| cell.reads().to_owned()).unwrap_or_default();
                return fill_detail((thing, name.into()), of, column.clone(), grid.own_titles(), window, cx);
            }
            Way::No(why) => return self.refuse(why, cx),
        };
        let (key, was) = ((of, line.key.clone()), cell.is.clone());
        let choices = choices(column);
        if !choices.is_empty() {
            let place = grid.place.get();
            let options = choices.iter().map(|choice| {
                let words = if choice.is.is_none() { "Empty".into() } else { choice.reads().to_owned() };
                Picked::from(words).chosen(choice.is == was)
            });
            let (options, this, name) = (options.collect(), cx.weak_entity(), column.name.clone());
            let pick = move |index: usize, _: &mut Window, cx: &mut App| {
                let now = NewCell { column: name.clone(), is: choices[index].is.clone() };
                let cells = vec![ChangedCell { was: was.clone(), now }];
                let _ = this.update(cx, |this, cx| this.set(key.clone(), at, cells, cx));
            };
            return open_menu(place, options, pick, window, cx);
        }
        if cell.reads().lines().count() > 1 || cell.reads().chars().count() > LONG {
            let row = line.clone();
            return self.edit_row(Some(row), window, cx);
        }
        let before = to_write(column, cell);
        let text = cx.new(|cx| InputState::new(window, cx).default_value(before.clone()));
        text.update(cx, |text, cx| {
            text.focus(window, cx);
            text.set_selected_range(0..before.len(), cx);
        });
        let typing = cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.done(true, window, cx),
            InputEvent::Blur => this.done(false, window, cx),
            _ => {}
        });
        let editing =
            Editing { row: key, column: at, was, before, text, has_failed: false, is_saving: false, _typing: typing };
        self.grid.update(cx, |grid, cx| {
            grid.delegate_mut().editing = Some(editing);
            cx.notify();
        });
    }

    /// Somebody has written what should stand in a cell. After Enter the keys go on with the table.
    fn done(&mut self, by_key: bool, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.grid(cx);
        let Some(editing) = grid.editing.as_ref().filter(|editing| !editing.is_saving) else { return };
        let text = editing.text.read(cx).value();
        if text == editing.before {
            return match by_key {
                true => self.stop_editing(window, cx),
                false => self.grid.update(cx, |grid, cx| {
                    grid.delegate_mut().editing = None;
                    cx.notify();
                }),
            };
        }
        let Some(column) = grid.columns.get(editing.column) else { return };
        let is = Some(text.to_string()).filter(|text| !text.trim().is_empty());
        let cells = vec![ChangedCell { was: editing.was.clone(), now: NewCell { column: column.name.clone(), is } }];
        let (of, key) = editing.row.clone();
        self.grid.update(cx, |grid, cx| {
            if let Some(editing) = &mut grid.delegate_mut().editing {
                editing.is_saving = true;
            }
            if by_key {
                window.focus(&grid.focus_handle(cx), cx);
            }
        });
        let answer = self.change(of, TableChange::Set { key, cells }, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.grid.update(cx, |grid, cx| {
                    let editing = &mut grid.delegate_mut().editing;
                    match (&answer, editing) {
                        (Ok(()), editing) => *editing = None,
                        (Err(_), Some(editing)) => (editing.has_failed, editing.is_saving) = (true, false),
                        _ => {}
                    }
                    cx.notify();
                });
                this.said(answer, cx);
            });
        })
        .detach();
    }

    /// Changes a value for one that was chosen. It is there at once.
    fn set(&mut self, which: Which, at: usize, cells: Vec<ChangedCell>, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| {
            let grid = grid.delegate_mut();
            if let (Some(row), Some(cell)) = (grid.row_of(&which), cells.first()) {
                let choice = choices(&grid.columns[at]).into_iter().find(|choice| choice.is == cell.now.is);
                let others = std::mem::take(&mut grid.rows[row].cells[at].others);
                grid.rows[row].cells[at] = TableCell { others, ..choice.unwrap_or_default() };
            }
            cx.notify();
        });
        let (of, key) = which;
        self.change_and_say(of, TableChange::Set { key, cells }, cx);
    }

    fn empty(&mut self, row: usize, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.grid(cx);
        let Some(at) = grid.at(place).filter(|at| grid.can_edit(*at)) else { return };
        let Some((line, column)) = grid.rows.get(row).zip(grid.columns.get(at)) else { return };
        let cell = &line.cells[at];
        if cell.is.is_none() {
            return;
        }
        let of = match self.way(line, column, cell, cx) {
            Way::Here(_) if column.is_required => return self.refuse("This value is required.", cx),
            Way::Here(of) => of,
            Way::No(why) => return self.refuse(why, cx),
            // Its form says who sees it, and has a button for this.
            Way::Detail(..) | Way::NewDetail(..) => return self.edit(row, place, 0, window, cx),
        };
        let now = NewCell { column: column.name.clone(), is: None };
        let (which, cells) = ((of, line.key.clone()), vec![ChangedCell { was: cell.is.clone(), now }]);
        self.set(which, at, cells, cx);
    }

    fn remove(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(line) = self.grid(cx).rows.get(row) else { return };
        let (of, key) = (line.of, line.key.clone());
        if key.is_empty() {
            return self.refuse(NOT_APART, cx);
        }
        self.change_and_say(of, TableChange::Remove { key }, cx);
    }

    fn change_and_say(&mut self, of: Audience, change: TableChange, cx: &mut Context<Self>) {
        let answer = self.change(of, change, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| this.said(answer, cx));
        })
        .detach();
    }

    /// Changes something in the table of these people, so that it can be undone.
    pub fn change(&self, of: Audience, change: TableChange, cx: &mut Context<Self>) -> Task<Result<(), SharedString>> {
        self.change_all(vec![(of, change)], String::new(), cx)
    }

    /// Changes several things one after the other, which are undone together. `meant` is what the table or the column meant
    /// before, because another meaning is changed back like any other.
    pub fn change_all(
        &self,
        changes: Vec<(Audience, TableChange)>,
        meant: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SharedString>> {
        let (session, name) = (Account::session(cx), self.name.clone());
        let is_gone = changes.iter().find_map(|(_, change)| match change {
            TableChange::Remove { .. } => Some("Row deleted"),
            TableChange::RemoveColumn { .. } => Some("Column deleted"),
            _ => None,
        });
        let answer = online(cx, async move {
            let mut back = Vec::new();
            for (of, change) in &changes {
                // What was done before one that failed stays, and can be undone too.
                match (session.change_wiki_table(*of, &name, change).await, change) {
                    (Ok(TableChanged { deed: Some(deed) }), _) => back.push(Back::Deed(deed)),
                    (Ok(_), TableChange::Explain { column, .. }) => {
                        let before = TableChange::Explain { column: column.clone(), about: meant.clone() };
                        back.push(Back::Change(*of, name.clone(), before));
                    }
                    (Ok(_), _) => {}
                    (Err(error), _) => return Ok((back, Some(error))),
                }
            }
            Ok((back, None))
        });
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            cx.update(|cx| {
                let (back, error) = answer.map_err(|error| failure(&error, cx))?;
                if !back.is_empty() {
                    let back = move |session: Session| Back::all(back, session);
                    match is_gone {
                        Some(words) => gone(words, back, cx),
                        None => can_undo(back, cx),
                    }
                }
                error.map_or(Ok(()), |error| Err(failure(&error, cx)))
            })
        })
    }

    /// What came of a change. The rows are fetched again in any case, so that they show how things are.
    pub fn said(&mut self, answer: Result<(), SharedString>, cx: &mut Context<Self>) {
        self.trouble = answer.err();
        self.fetch(Ask::Again, cx);
        cx.notify();
    }

    /// A form with all values of a row, or for a new one.
    fn edit_row(&mut self, row: Option<TableRow>, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.grid(cx);
        // Values that can't be changed in the row itself are left out.
        let is_open = |at: usize, column: &TableColumn| match &row {
            _ if !grid.can_edit(at) || column.is_fixed => false,
            Some(row) => matches!(self.way(row, column, &row.cells[at], cx), Way::Here(_)),
            None => true,
        };
        let columns = grid.columns.iter().enumerate().filter(|(at, column)| is_open(*at, column));
        let columns = columns.map(|(at, column)| (at, column.clone())).collect();
        edit_row(cx.entity(), (self.name.clone(), grid.of.clone()), columns, row, window, cx);
    }

    fn explain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.card.ready().map(|card| card.about.clone()).unwrap_or_default();
        let text =
            cx.new(|cx| InputState::new(window, cx).placeholder("What this table is for").default_value(was.clone()));
        text.update(cx, |text, cx| text.focus(window, cx));
        let typing = cx.subscribe(&text, |this, _, event, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.explained(cx);
            }
        });
        self.explaining = Some(Explaining { was, text, is_busy: false, _typing: typing });
        cx.notify();
    }

    fn explained(&mut self, cx: &mut Context<Self>) {
        let Some(explaining) = self.explaining.as_mut().filter(|explaining| !explaining.is_busy) else { return };
        let about = explaining.text.read(cx).value().trim().to_owned();
        let was = explaining.was.clone();
        if about == was {
            self.explaining = None;
            return cx.notify();
        }
        explaining.is_busy = true;
        let explain = |of: &Audience| (*of, TableChange::Explain { column: None, about: about.clone() });
        let changes = self.grid(cx).of.iter().map(explain).collect();
        let answer = self.change_all(changes, was, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match (&answer, &mut this.explaining) {
                    (Err(_), Some(explaining)) => explaining.is_busy = false,
                    (_, explaining) => *explaining = None,
                }
                this.said(answer, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The field in place of the words that it changes.
    fn explaining(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let explaining = self.explaining.as_ref()?;
        let cancel = Button::cancel("cancel-explaining").kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
            this.explaining = None;
            cx.notify();
        }));
        let save = Button::new("save-explaining", "Save")
            .primary()
            .busy(explaining.is_busy)
            .on_click(cx.listener(|this, _, _, cx| this.explained(cx)));
        let field = div().flex_1().min_w_0().child(Field::new(&explaining.text, "Description").bare());
        let line = div().w_full().max_w(px(760.)).flex().items_center().gap(px(8.));
        Some(line.child(field).child(cancel).child(save).into_any_element())
    }

    /// What it is for, who can see it, and how large it is.
    fn head(&self, card: &TableCard, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let can_explain = !card.is_from_hub;
        let about = self.explaining(cx).unwrap_or_else(|| {
            let edit = |button: Button, cx: &mut Context<Self>| {
                button.on_click(cx.listener(|this, _, window, cx| this.explain(window, cx)))
            };
            match (card.about.is_empty(), can_explain) {
                (true, true) => edit(Button::new("explain", "Add description").kind(Kind::Subtle).icon(Icon::Add), cx)
                    .into_any_element(),
                (true, false) => div().into_any_element(),
                (false, _) => {
                    let pencil = Button::icon_only("explain", Icon::Edit, "Edit description");
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().max_w(px(760.)).text_body(&style).child(card.about.clone()))
                        .children(can_explain.then(|| edit(pencil, cx)))
                        .into_any_element()
                }
            }
        });
        let count = self.grid(cx).count.max(if self.is_searching(cx) { 0 } else { card.rows });
        let rows = many(count as usize, "row", "rows");
        // Otherwise each row says it.
        let chip = Some(&card.seen_by).filter(|seen_by| seen_by.len() == 1).map(|seen_by| {
            let of = seen_by[0];
            AccessChip::of("table-access", of, seen_by_whom(of, cx), [Fact::in_the_database()]).plain()
        });
        let facts = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(16.))
            .gap_y(px(4.))
            .text_caption(&style)
            .children(chip)
            .child(rows)
            .child(div().text_code(&style).text_color(c.text_tertiary).child(card.name.clone()));
        div().flex().flex_col().items_start().gap(px(8.)).child(about).child(facts).into_any_element()
    }

    fn is_searching(&self, cx: &App) -> bool {
        !self.search.read(cx).value().trim().is_empty()
    }

    fn rows(&self, cx: &mut Context<Self>) -> AnyElement {
        let radius = cx.style().metrics.card_radius;
        // How much room there is turns out while it is drawn.
        let (room, this) = (self.room.clone(), cx.weak_entity());
        let measure = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            if (room.replace(bounds.size.width) - bounds.size.width).abs() > px(1.) {
                let this = this.clone();
                cx.defer(move |cx| drop(this.update(cx, |this, cx| this.fit(cx))));
            }
        };
        let rows = self.grid(cx).rows.len();
        let whole = ROW * (rows.max(2) + 1) as f32 + px(16.);
        let table = DataTable::new(&self.grid).bordered(false).with_size(gpui_kit::component::Size::Large);
        div()
            .id("rows")
            .flex_1()
            .min_h_0()
            .w_full()
            .px(PAGE_EDGE)
            .pb(PAGE_EDGE)
            .on_key_down(cx.listener(Self::on_key))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h_full()
                    .max_h(whole)
                    .rounded(radius)
                    .overflow_hidden()
                    .child(paper(radius))
                    .child(canvas(measure, |_, (), _, _| {}).absolute().inset_0())
                    .child(div().size_full().px(px(1.)).child(table)),
            )
            .into_any_element()
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        let room = self.room.get();
        self.grid.update(cx, |grid, cx| {
            if grid.delegate_mut().fit(room) {
                grid.refresh(cx);
                cx.notify();
            }
        });
    }

    fn columns(&self, card: &TableCard, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let grid = self.grid(cx);
        let (columns, all, can_add) = (grid.columns.clone(), grid.of.clone(), grid.can_add_columns);
        let lines = columns.iter().enumerate().map(|(at, column)| {
            let facts = [
                Some(kind_of(column)),
                column.is_required.then_some("Required"),
                (column.is_fixed || column.has_default).then_some("Filled in automatically"),
            ];
            let facts = facts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let edit = (!card.is_from_hub || column.is_own).then(|| {
                let (column, of) =
                    (column.clone(), if column.only.is_empty() { all.clone() } else { column.only.clone() });
                Button::icon_only(("edit-column", at), Icon::Edit, "Edit column").on_click(cx.listener(
                    move |_, _, window, cx| edit_column(cx.entity(), of.clone(), Some(column.clone()), window, cx),
                ))
            });
            let only = column.only.iter().enumerate().map(|(at, of)| {
                AccessChip::of(("column-access", at), *of, seen_by_whom(*of, cx), [Fact::in_the_database()]).plain()
            });
            let only = only.collect::<Vec<_>>();
            let about = (!column.about.is_empty()).then(|| div().text_body(&style).child(column.about.clone()));
            div()
                .id(("column", at))
                .flex()
                .items_start()
                .gap(px(8.))
                .pl(px(16.))
                .pr(px(10.))
                .py(px(11.))
                .when(at > 0, |this| this.border_t_1().border_color(c.divider))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(div().text_strong(&style).child(column.title.clone()))
                                .child(div().text_code(&style).text_color(c.text_tertiary).child(column.name.clone())),
                        )
                        .children(about)
                        .child(
                            div().text_caption(&style).flex().flex_wrap().gap_x(px(14.)).child(facts).children(only),
                        ),
                )
                .children(edit)
        });
        let lines = lines.collect::<Vec<_>>();
        let new = can_add.then(|| {
            let new = Button::new("new-column", "New column").kind(Kind::Subtle).icon(Icon::Add);
            let of = all.clone();
            let new = new.on_click(cx.listener(move |_, _, window, cx| {
                edit_column(cx.entity(), of.clone(), None, window, cx);
            }));
            div().flex().ml(CARD_EDGE - Button::EDGE).child(new)
        });
        let about = "Your assistant reads these descriptions before it uses the table.";
        let lines = div().flex().flex_col().gap(px(10.)).child(Card::new().flush().children(lines)).children(new);
        self.from_top_to_bottom(about, lines, cx)
    }

    /// What is read from the top to the bottom, unlike the rows. It begins where everything above it does.
    fn from_top_to_bottom(&self, about: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
        let column = page_column().mx_0().gap(px(14.)).child(intro(about, cx)).child(content);
        div()
            .id("about-the-table")
            .flex_1()
            .min_h_0()
            .w_full()
            .scrolls()
            .px(PAGE_EDGE)
            .pt(px(6.))
            .pb(px(48.))
            .child(column)
            .into_any_element()
    }

    fn instructions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (of, name) = (self.grid(cx).of.clone(), self.name.clone());
        let instructions = self.instructions.get_or_insert_with(|| {
            let about = AppliesTo::Topic(Topic::table(&name));
            cx.new(|cx| Instructions::of(vec![about], of, window, cx))
        });
        let instructions = instructions.clone();
        let about = "How your assistant uses this table. It adds what it learns, and you can change it.";
        self.from_top_to_bottom(about, instructions, cx)
    }

    fn tools(&self, card: &TableCard, cx: &mut Context<Self>) -> Toolbar {
        let grid = self.grid(cx);
        let (can_change, can_add_columns) = (grid.can_change, grid.can_add_columns);
        let toolbar = Toolbar::new(card.title.clone())
            .inside("Tables", cx.listener(|_, _, _, cx| cx.emit(Leads::Tables)))
            .inner()
            .search(Field::new(&self.search, "Search").in_toolbar().icon(Icon::Search), px(200.));
        if !can_change && !can_add_columns {
            return toolbar;
        }
        let what = match &grid.of[..] {
            [of] => format!("The table “{}” of the database that is visible to {}", card.name, seen_by(*of, cx)),
            _ => format!("The table “{}”", card.name),
        };
        let ask = Button::icon_only("change-table", Icon::Assistant, "Change with assistant").on_click(
            move |_, window, cx| {
                let hint = "For example: add a column for who pays, or sort out duplicates";
                ask_to_change("Change with assistant", what.clone(), hint, window, cx);
            },
        );
        let new = Button::new("new-row", "New row")
            .primary()
            .icon(Icon::Add)
            .folds()
            .on_click(cx.listener(|this, _, window, cx| this.edit_row(None, window, cx)));
        let toolbar = toolbar.right(ask);
        if can_change { toolbar.right(new) } else { toolbar }
    }
}

/// All that a cell says, to different people.
fn values(cell: &TableCell) -> impl Iterator<Item = &TableCell> {
    std::iter::once(cell).chain(&cell.others)
}

/// What can be done with the value that somebody has clicked with the right button.
pub fn deeds(
    page: &WeakEntity<TablePage>,
    row: usize,
    column: usize,
    cx: &mut App,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + use<>) {
    let Some(this) = page.upgrade() else { return (Vec::new(), Deed::run(page.clone(), Vec::new(), (row, column))) };
    this.update(cx, |this, cx| {
        this.grid.update(cx, |grid, cx| grid.set_selected_cell(row, column, cx));
    });
    let mut deeds = vec![(Deed::Copy, Picked::from("Copy").icon(Icon::Copy))];
    let grid = this.read(cx).grid(cx);
    let at = grid.at(column).filter(|at| grid.can_edit(*at));
    if let Some(cell) = at.and_then(|at| grid.rows.get(row)?.cells.get(at)) {
        let edit = |(which, value): (usize, &TableCell)| {
            let words = match value.of {
                Some(of) => format!("Edit value ({})", seen_by(of, cx)),
                None => "Edit value".into(),
            };
            (Deed::Edit(which), Picked::from(words).icon(Icon::Edit))
        };
        deeds.splice(0..0, values(cell).enumerate().map(edit).collect::<Vec<_>>());
    }
    if grid.can_change {
        deeds.insert(deeds.len() - 1, (Deed::EditRow, Picked::from("Edit row").icon(Icon::Table)));
    }
    if grid.can_change {
        deeds.push((Deed::Remove, Picked::from("Delete row").icon(Icon::Delete).divided()));
    }
    let (deeds, options) = deeds.into_iter().unzip();
    (options, Deed::run(page.clone(), deeds, (row, column)))
}

#[derive(Clone, Copy)]
enum Deed {
    /// The value for which people, if there are several.
    Edit(usize),
    EditRow,
    Copy,
    Remove,
}

impl Deed {
    fn run(
        page: WeakEntity<TablePage>,
        deeds: Vec<Self>,
        (row, column): (usize, usize),
    ) -> impl Fn(usize, &mut Window, &mut App) + use<> {
        move |index, window, cx| {
            let Some(deed) = deeds.get(index) else { return };
            let _ = page.update(cx, |this, cx| match *deed {
                Self::Edit(which) => this.edit(row, column, which, window, cx),
                Self::EditRow => {
                    if let Some(row) = this.grid(cx).rows.get(row).cloned() {
                        this.edit_row(Some(row), window, cx);
                    }
                }
                Self::Copy => this.copy(row, column, cx),
                Self::Remove => this.remove(row, cx),
            });
        }
    }
}

impl Render for TablePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Loaded::Ready(card) = &self.card else {
            let toolbar = Toolbar::new("").inside("Tables", cx.listener(|_, _, _, cx| cx.emit(Leads::Tables))).inner();
            let body = self.card.show(cx, |_| div().into_any_element());
            return screen(toolbar, div().size_full().px(PAGE_EDGE).child(body), cx);
        };
        let card = card.clone();
        let this = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.shown = [Shown::Rows, Shown::Columns, Shown::Instructions][index];
                this.explaining = None;
                cx.notify();
            });
        };
        let parts = Segmented::new("table-parts", &["Rows", "Columns", "Instructions"], self.shown as usize, pick);
        let trouble = self
            .trouble
            .clone()
            .map(|words| div().pt(px(12.)).child(Notice::new(Tone::Caution, "Couldn't save").text(words)));
        let head = div()
            .flex_none()
            .px(PAGE_EDGE)
            .pt(px(14.))
            .pb(px(14.))
            .child(self.head(&card, cx))
            .child(div().flex().pt(px(14.)).child(parts))
            .child(smooth("trouble").children(trouble));
        let body = match self.shown {
            Shown::Rows => self.rows(cx),
            Shown::Columns => self.columns(&card, cx),
            Shown::Instructions => self.instructions(window, cx),
        };
        let toolbar = self.tools(&card, cx);
        screen(toolbar, div().size_full().flex().flex_col().child(head).child(body), cx)
    }
}
