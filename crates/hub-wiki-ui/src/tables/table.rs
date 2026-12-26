//! One table: what it is for, its rows to read and to change, what its columns mean, and how the assistant should use it.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::component::Sizable;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, Context, Entity, EventEmitter, Focusable, KeyDownEvent, Pixels,
    SharedString, Subscription, Task, WeakEntity, Window, canvas, div, px,
};
use hub_app::{
    AccessChip, Account, Fact, Loaded, can_undo, failure, gone, on_change_of, online, seen_by, seen_by_whom,
    words::many,
};
use hub_client::protocol::{
    Audience,
    tables::{
        ChangedCell, ColumnKind, MOST_TABLE_ROWS, NewCell, TABLE_ROWS, TableCard, TableCell, TableChange, TableColumn,
        TableRow, TableRows, TableView,
    },
    wiki::{AppliesTo, Topic},
};
use hub_elements_ui::ask_to_change;
use hub_ui::{
    ActiveStyle, Button, Card, Field, Icon, Kind, Notice, PAGE_EDGE, Picked, Scrolls, Segmented, StyledText, Tone,
    Toolbar, open_menu, page_column, paper, screen, smooth,
};

use super::{
    grid::{Editing, Grid, ROW},
    row::edit_row,
};
use crate::{instructions::Instructions, reading::Leads};

/// Between the last letter and the question to the hub.
const PAUSE: Duration = Duration::from_millis(200);
/// Whatever has more letters is not read in a cell.
const LONG: usize = 90;
/// There may be more things than the list to choose from has.
const MOST_CHOICES: usize = 200;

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
    of: Audience,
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

/// Somebody writes what a column means, or what the table is for.
struct Explaining {
    column: Option<String>,
    was: String,
    text: Entity<InputState>,
    is_busy: bool,
    _typing: Subscription,
}

impl EventEmitter<Leads> for TablePage {}

impl TablePage {
    pub fn new(of: Audience, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        on_change_of(cx, vec!["wiki".into(), "entities".into(), name.into()], |this, cx| this.fetch(Ask::Again, cx));
        let mut this = Self {
            of,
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
        let (session, of, name) = (Account::session(cx), self.of, self.name.clone());
        let answer = online(cx, async move { session.wiki_table(of, &name, &view).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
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
            });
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
                cx.on_next_frame(window, move |this, window, cx| this.edit(row, column, window, cx));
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
            "enter" | "f2" => self.edit(row, column, window, cx),
            "delete" | "backspace" => self.empty(row, column, cx),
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
        let cell = self.grid(cx).rows.get(row).and_then(|row| row.cells.get(column)).cloned();
        if let Some(cell) = cell {
            cx.write_to_clipboard(ClipboardItem::new_string(cell.reads().to_owned()));
        }
    }

    /// Why nobody can change this value by hand, if that is so.
    fn why_not(&self, row: &TableRow, column: &TableColumn, cell: &TableCell) -> Option<&'static str> {
        match () {
            () if column.is_fixed => Some("This value is filled in automatically."),
            () if row.key.is_empty() => {
                Some("Nothing tells the rows of this table apart. Ask your assistant to change them.")
            }
            () if cell.is_cut => Some("This text is too long to edit here. Ask your assistant to change it."),
            () => None,
        }
    }

    fn edit(&mut self, row: usize, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.grid(cx);
        let Some((line, column)) = grid.rows.get(row).zip(grid.columns.get(at)) else { return };
        let cell = &line.cells[at];
        if !grid.can_change {
            return;
        }
        if let Some(why) = self.why_not(line, column, cell) {
            self.trouble = Some(why.into());
            return cx.notify();
        }
        let (key, was) = (line.key.clone(), cell.is.clone());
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
            Editing { key, column: at, was, before, text, has_failed: false, is_saving: false, _typing: typing };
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
        let key = editing.key.clone();
        self.grid.update(cx, |grid, cx| {
            if let Some(editing) = &mut grid.delegate_mut().editing {
                editing.is_saving = true;
            }
            if by_key {
                window.focus(&grid.focus_handle(cx), cx);
            }
        });
        let answer = self.change(TableChange::Set { key, cells }, cx);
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
    fn set(&mut self, key: Vec<String>, at: usize, cells: Vec<ChangedCell>, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| {
            let grid = grid.delegate_mut();
            if let (Some(row), Some(cell)) = (grid.row_of(&key), cells.first()) {
                let choice = choices(&grid.columns[at]).into_iter().find(|choice| choice.is == cell.now.is);
                grid.rows[row].cells[at] = choice.unwrap_or_default();
            }
            cx.notify();
        });
        self.change_and_say(TableChange::Set { key, cells }, cx);
    }

    fn empty(&mut self, row: usize, at: usize, cx: &mut Context<Self>) {
        let grid = self.grid(cx);
        let Some((line, column)) = grid.rows.get(row).zip(grid.columns.get(at)) else { return };
        let cell = &line.cells[at];
        if !grid.can_change || cell.is.is_none() {
            return;
        }
        let why = self.why_not(line, column, cell);
        let why = why.or(column.is_required.then_some("This value is required."));
        if let Some(why) = why {
            self.trouble = Some(why.into());
            return cx.notify();
        }
        let now = NewCell { column: column.name.clone(), is: None };
        let (key, cells) = (line.key.clone(), vec![ChangedCell { was: cell.is.clone(), now }]);
        self.set(key, at, cells, cx);
    }

    fn remove(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(line) = self.grid(cx).rows.get(row) else { return };
        let key = line.key.clone();
        if key.is_empty() {
            self.trouble =
                Some("Nothing tells the rows of this table apart. Ask your assistant to change them.".into());
            return cx.notify();
        }
        self.change_and_say(TableChange::Remove { key }, cx);
    }

    fn change_and_say(&mut self, change: TableChange, cx: &mut Context<Self>) {
        let answer = self.change(change, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| this.said(answer, cx));
        })
        .detach();
    }

    /// Changes something, so that it can be undone.
    pub fn change(&self, change: TableChange, cx: &mut Context<Self>) -> Task<Result<(), SharedString>> {
        let (session, of, name) = (Account::session(cx), self.of, self.name.clone());
        let is_removed = matches!(change, TableChange::Remove { .. });
        let answer = online(cx, async move { session.change_wiki_table(of, &name, &change).await });
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            cx.update(|cx| {
                let changed = answer.map_err(|error| failure(&error, cx))?;
                if let Some(deed) = changed.deed {
                    let back =
                        move |session: hub_client::Session| async move { session.undo_change(deed).await.map(drop) };
                    if is_removed { gone("Row deleted", back, cx) } else { can_undo(back, cx) }
                }
                Ok(())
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
        edit_row(cx.entity(), self.grid(cx).columns.clone(), row, window, cx);
    }

    fn explain(&mut self, column: Option<&TableColumn>, window: &mut Window, cx: &mut Context<Self>) {
        let was = match column {
            Some(column) => column.about.clone(),
            None => self.card.ready().map(|card| card.about.clone()).unwrap_or_default(),
        };
        let text = cx.new(|cx| {
            let hint = if column.is_some() { "What this column means" } else { "What this table is for" };
            InputState::new(window, cx).placeholder(hint).default_value(was.clone())
        });
        text.update(cx, |text, cx| text.focus(window, cx));
        let typing = cx.subscribe(&text, |this, _, event, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.explained(cx);
            }
        });
        let column = column.map(|column| column.name.clone());
        self.explaining = Some(Explaining { column, was, text, is_busy: false, _typing: typing });
        cx.notify();
    }

    fn explained(&mut self, cx: &mut Context<Self>) {
        let Some(explaining) = self.explaining.as_mut().filter(|explaining| !explaining.is_busy) else { return };
        let about = explaining.text.read(cx).value().trim().to_owned();
        let (column, was) = (explaining.column.clone(), explaining.was.clone());
        if about == was {
            self.explaining = None;
            return cx.notify();
        }
        explaining.is_busy = true;
        let (of, name) = (self.of, self.name.clone());
        let answer = self.change(TableChange::Explain { column: column.clone(), about }, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match &answer {
                    Ok(()) => {
                        this.explaining = None;
                        let back = TableChange::Explain { column, about: was };
                        can_undo(
                            async move |session: hub_client::Session| {
                                session.change_wiki_table(of, &name, &back).await.map(drop)
                            },
                            cx,
                        );
                    }
                    Err(_) => {
                        if let Some(explaining) = &mut this.explaining {
                            explaining.is_busy = false;
                        }
                    }
                }
                this.said(answer, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The field in place of the words that it changes.
    fn explaining(&self, column: Option<&str>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let explaining = self.explaining.as_ref().filter(|one| one.column.as_deref() == column)?;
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
        let about = self.explaining(None, cx).unwrap_or_else(|| {
            let edit = |button: Button, cx: &mut Context<Self>| {
                button.on_click(cx.listener(|this, _, window, cx| this.explain(None, window, cx)))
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
        let chip = AccessChip::of("table-access", self.of, seen_by_whom(self.of, cx), [Fact::in_the_database()]);
        let facts = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(16.))
            .gap_y(px(4.))
            .text_caption(&style)
            .child(chip.plain())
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
        let columns = self.grid(cx).columns.clone();
        let lines = columns.iter().enumerate().map(|(at, column)| {
            let facts = [
                Some(kind_of(column)),
                column.is_required.then_some("Required"),
                (column.is_fixed || column.has_default).then_some("Filled in automatically"),
            ];
            let facts = facts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let explaining = self.explaining(Some(&column.name), cx);
            let edit = (!card.is_from_hub && explaining.is_none()).then(|| {
                let explained = column.clone();
                Button::icon_only(("explain-column", at), Icon::Edit, "Edit description")
                    .on_click(cx.listener(move |this, _, window, cx| this.explain(Some(&explained), window, cx)))
            });
            let about = explaining.or_else(|| {
                let about = Some(column.about.clone()).filter(|about| !about.is_empty())?;
                Some(div().text_body(&style).child(about).into_any_element())
            });
            div()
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
                        .child(div().text_caption(&style).child(facts)),
                )
                .children(edit)
        });
        let lines = lines.collect::<Vec<_>>();
        let about = "Your assistant reads these descriptions before it uses the table.";
        self.in_the_middle(about, Card::new().flush().children(lines), cx)
    }

    /// What is read from the top to the bottom, unlike the rows.
    fn in_the_middle(&self, about: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
        let style = cx.style();
        let column = page_column().gap(px(14.)).child(div().text_note(&style).child(about)).child(content);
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
        let (of, name) = (self.of, self.name.clone());
        let instructions = self.instructions.get_or_insert_with(|| {
            let about = AppliesTo::Topic(Topic::table(&name));
            cx.new(|cx| Instructions::of(vec![about], vec![of], window, cx))
        });
        let instructions = instructions.clone();
        let about = "How your assistant uses this table. It adds what it learns, and you can change it.";
        self.in_the_middle(about, instructions, cx)
    }

    fn tools(&self, card: &TableCard, cx: &mut Context<Self>) -> Toolbar {
        let grid = self.grid(cx);
        let can_change = grid.can_change;
        let toolbar = Toolbar::new(card.title.clone())
            .inside("Tables", cx.listener(|_, _, _, cx| cx.emit(Leads::Tables)))
            .inner()
            .search(Field::new(&self.search, "Search").in_toolbar().icon(Icon::Search), px(200.));
        if !can_change {
            return toolbar;
        }
        let what = format!("The table “{}” of the database that is visible to {}", card.name, seen_by(self.of, cx));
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
        toolbar.right(ask).right(new)
    }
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
    if this.read(cx).grid(cx).can_change {
        deeds.insert(0, (Deed::Edit, Picked::from("Edit value").icon(Icon::Edit)));
        deeds.insert(1, (Deed::EditRow, Picked::from("Edit row").icon(Icon::Table)));
        deeds.push((Deed::Remove, Picked::from("Delete row").icon(Icon::Delete).divided()));
    }
    let (deeds, options) = deeds.into_iter().unzip();
    (options, Deed::run(page.clone(), deeds, (row, column)))
}

#[derive(Clone, Copy)]
enum Deed {
    Edit,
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
            let _ = page.update(cx, |this, cx| match deed {
                Self::Edit => this.edit(row, column, window, cx),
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

/// Everything that can stand in this column, if somebody chooses it from a list. Nothing is among it where that is fine.
pub fn choices(column: &TableColumn) -> Vec<TableCell> {
    let words = |is: &str, reads: &str| TableCell { is: Some(is.into()), reads: Some(reads.into()), is_cut: false };
    let mut all = match column.kind {
        ColumnKind::YesOrNo => vec![words("true", "Yes"), words("false", "No")],
        _ if column.choices.len() >= MOST_CHOICES => Vec::new(),
        _ => column.choices.clone(),
    };
    if !all.is_empty() && !column.is_required {
        all.push(TableCell::default());
    }
    all
}

/// The words that somebody changes. A number has no spaces between its digits there.
pub fn to_write(column: &TableColumn, cell: &TableCell) -> SharedString {
    match column.kind {
        ColumnKind::Date | ColumnKind::Time | ColumnKind::Moment | ColumnKind::Thing => cell.reads().to_owned().into(),
        _ => cell.is.clone().unwrap_or_default().into(),
    }
}

/// What can stand in a column, for people.
fn kind_of(column: &TableColumn) -> &'static str {
    match column.kind {
        ColumnKind::Text if !column.choices.is_empty() => "Choice",
        ColumnKind::Text => "Text",
        ColumnKind::Number => "Number",
        ColumnKind::YesOrNo => "Yes or no",
        ColumnKind::Date => "Date",
        ColumnKind::Time => "Time",
        ColumnKind::Moment => "Date and time",
        ColumnKind::Thing => "Person or thing",
        ColumnKind::Other => "Data",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn column(kind: ColumnKind, is_required: bool) -> TableColumn {
        TableColumn {
            name: "paid".into(),
            title: "Paid".into(),
            about: String::new(),
            kind,
            is_required,
            is_fixed: false,
            has_default: false,
            choices: Vec::new(),
        }
    }

    #[test]
    fn a_value_is_chosen_where_there_are_only_a_few() {
        let words = |column: &TableColumn| -> Vec<String> {
            choices(column).iter().map(|choice| choice.reads().to_owned()).collect()
        };
        assert_eq!(words(&column(ColumnKind::YesOrNo, true)), ["Yes", "No"]);
        assert_eq!(words(&column(ColumnKind::YesOrNo, false)), ["Yes", "No", ""]);
        assert!(words(&column(ColumnKind::Text, false)).is_empty());
    }

    #[test]
    fn dates_are_changed_the_way_they_are_read_and_numbers_without_spaces() {
        let cell = |is: &str, reads: &str| TableCell { is: Some(is.into()), reads: Some(reads.into()), is_cut: false };
        let date = to_write(&column(ColumnKind::Date, false), &cell("2026-10-14", "14 Oct 2026"));
        let number = to_write(&column(ColumnKind::Number, false), &cell("12290.00", "12\u{a0}290.00"));
        assert_eq!((date.as_ref(), number.as_ref()), ("14 Oct 2026", "12290.00"));
    }
}
