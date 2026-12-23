//! The files themselves: as pictures in three sizes, or as a list with columns.

use std::{collections::HashSet, ops::Range, time::Duration};

use gpui_kit::component::input::Escape;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, CursorStyle, DragMoveEvent, ElementId, Empty, ExternalPaths, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, SharedString, Stateful, Window, canvas, div,
    point, px, uniform_list,
};
use hub_app::{DraggedFiles, Loaded, is_anything_done, undo, words};
use hub_client::protocol::{File, FileKind, Space};
use hub_ui::{
    ActiveStyle, Button, Field, FileIcon, Icon, Kind, Notice, Picked, StyledText, Tone, open_menu, progress_ring,
};
use uuid::Uuid;

use super::{
    Explorer, as_photo,
    deeds::{Deed, is_cut},
    grid::Grid,
    habits::{Look, View},
    icon_of,
    keys::keys,
    order::{self, Column},
    places::Where,
    things,
};
use crate::{
    chosen::{bar, choose_button},
    cover::photo,
    pick::{self, Wanted},
    uploads::Target,
};

const HEAD: f32 = 28.;

/// A frame that somebody draws around files with the mouse. Its corners move along when the files are scrolled.
pub struct Frame {
    from: (f32, f32),
    to: (f32, f32),
    /// Where the pointer is on the window.
    pointer: Point<Pixels>,
    /// What was chosen before and stays so.
    kept: HashSet<Uuid>,
    scrolls: bool,
}

/// The edge of a column while somebody pulls it.
struct ColumnDrag(Column);

impl Render for ColumnDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl Explorer {
    pub fn look(&self, cx: &App) -> Look {
        self.habits.read(cx).look(&self.here)
    }

    pub fn look_as(&mut self, view: View, cx: &mut Context<Self>) {
        let look = Look { view, ..self.look(cx) };
        self.habits.update(cx, |habits, cx| habits.set_look(&self.here, look, cx));
        if let Some(at) = self.chosen.last().and_then(|last| self.files().iter().position(|file| file.id == last)) {
            // How many are next to each other is only known when they are drawn.
            self.expected = vec![self.files()[at].id];
            self.load(cx);
        }
        cx.notify();
    }

    pub fn sort_by(&mut self, by: Column, cx: &mut Context<Self>) {
        let look = self.look(cx);
        let down = match look.by {
            Some(now) if now == by => !look.down,
            // The newest and the largest are what people look for.
            _ => matches!(by, Column::Added | Column::Size),
        };
        self.habits.update(cx, |habits, cx| habits.set_look(&self.here, Look { by: Some(by), down, ..look }, cx));
        self.sort_again(cx);
    }

    pub fn grid(&self, window: &Window, cx: &App) -> Grid {
        // The line around everything, for when something is dragged over it.
        Grid::new(self.look(cx).view, self.room(window, cx) - 4.)
    }

    pub fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let files = match &self.shown {
            Loaded::Ready(files) => files.clone(),
            Loaded::Failed(words) => {
                let notice = Notice::new(Tone::Critical, "Your files could not be loaded").text(words.clone());
                return div().p(px(16.)).child(notice).into_any_element();
            }
            Loaded::Loading => {
                let ring = progress_ring("loading", px(28.), cx);
                // Most of the time it is there before this can be seen.
                let shown = self.waiting.at(window, cx).powi(6);
                return div().flex().justify_center().pt(px(110.)).opacity(shown).child(ring).into_any_element();
            }
        };
        if files.is_empty() {
            return self.nothing(cx);
        }
        let grid = self.grid(window, cx);
        self.columns = grid.columns;
        let details = self.look(cx).view == View::Details;
        let columns = details.then(|| self.columns_for(window, cx));
        let head = columns.as_ref().map(|columns| self.head(columns, cx));
        let rows = cx.processor(move |this: &mut Self, rows: Range<usize>, window, cx| {
            rows.map(|row| this.row(row, &grid, columns.as_deref(), window, cx)).collect()
        });
        let list =
            uniform_list("files-list", files.len().div_ceil(grid.columns), rows).track_scroll(&self.scroll).size_full();
        let area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .mt(px(if details { 4. } else { 12. }))
            .overflow_hidden()
            .child(list)
            .children(self.frame(cx));
        div().size_full().flex().flex_col().children(head).child(area).into_any_element()
    }

    fn row(
        &mut self,
        row: usize,
        grid: &Grid,
        columns: Option<&[Column]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(files) = self.shown.ready().cloned() else { return Empty.into_any_element() };
        let view = self.look(cx).view;
        let cells = (row * grid.columns..(row + 1) * grid.columns).filter_map(|index| {
            let file = files.get(index)?;
            let item = match (view, columns) {
                (View::Details, columns) => self.line(index, file, columns.unwrap_or_default(), window, cx),
                (View::Small, _) => self.tile(index, file, window, cx),
                (View::Large, _) => self.card(index, file, 100., grid, window, cx),
                (View::Huge, _) => self.card(index, file, 206., grid, window, cx),
            };
            Some(div().flex_none().w(px(grid.width)).h(px(grid.height)).child(item))
        });
        let cells: Vec<_> = cells.collect();
        div()
            .flex()
            .w_full()
            .h(px(grid.row_height()))
            .gap(px(grid.gap))
            .px(px(grid.edge))
            .children(cells)
            .into_any_element()
    }

    /// What every file does, whatever it looks like.
    fn item(&self, index: usize, file: &File, cx: &mut Context<Self>) -> Stateful<gpui_kit::Div> {
        let c = cx.style().colors.clone();
        let (id, space) = (file.id, file.space);
        let trash = self.here == Where::Trash;
        let takes = file.kind == FileKind::Folder && !trash;
        let into = Target { space, folder: Some(id) };
        let (for_press, for_click, for_menu) = (file.clone(), file.clone(), file.clone());
        let (line, glow) = (c.accent, c.selected);
        div()
            .id(id)
            .role(Role::ListItem)
            .aria_label(file.name.clone())
            .aria_selected(self.chosen.contains(&id))
            .relative()
            .size_full()
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .rounded(px(6.))
            .map(|this| match self.chosen.contains(&id) {
                true => this.bg(c.accent.opacity(0.15)).border_color(c.accent.opacity(0.4)),
                false => this.hover(|this| this.bg(c.subtle_hover)),
            })
            .when(is_cut(id, cx), |this| this.opacity(0.5))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.on_item = true;
                    // What is dragged should be what is chosen, so this does not wait for the click.
                    if !event.modifiers.modified() && !this.chosen.contains(&for_press.id) {
                        this.chosen.only(for_press.id);
                        this.look_aside(cx);
                        cx.notify();
                    }
                }),
            )
            .when(takes, |this| {
                this.on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.open_apart(Where::Folder(id), true, window, cx)),
                )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.press(index, &for_click, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu(&for_menu, event.position, window, cx);
                }),
            )
            .when(!trash, |this| this.on_drag(self.dragged(file), |dragged, _, _, cx| cx.new(|_| dragged.clone())))
            .when(takes, |this| {
                this.can_drop(move |dragged, _, _| {
                    dragged.is::<ExternalPaths>()
                        || dragged.downcast_ref::<DraggedFiles>().is_some_and(|it| !it.ids.contains(&id))
                })
                .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(glow).border_color(line))
                .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow).border_color(line))
                .on_drop(cx.listener(move |this, dragged: &DraggedFiles, window, cx| {
                    cx.stop_propagation();
                    this.drop_on(dragged, into, window, cx);
                }))
                .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                    cx.stop_propagation();
                    this.bring(paths.paths().to_vec(), into, cx);
                }))
            })
    }

    /// What goes along with the pointer.
    fn dragged(&self, file: &File) -> DraggedFiles {
        let ids: Vec<Uuid> = self.meant(file).iter().map(|file| file.id).collect();
        let name = if ids.len() > 1 { "Files".to_owned() } else { file.name.clone() };
        DraggedFiles::new(ids, icon_of(file), name)
    }

    /// The name, or the field for another one.
    fn name(&self, file: &File, centered: bool, cx: &mut Context<Self>) -> AnyElement {
        match &self.renaming {
            Some(renaming) if renaming.id == file.id => div()
                .id("renaming")
                .occlude()
                .w_full()
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.finish_renaming(false, cx);
                    window.focus(&this.focus, cx);
                }))
                .child(Field::new(&renaming.input, "Name").bare())
                .into_any_element(),
            _ => {
                let name = div().text_body(&cx.style()).truncate().child(file.name.clone());
                if centered { name.text_center().into_any_element() } else { name.into_any_element() }
            }
        }
    }

    /// Small and quiet under a name.
    fn about(&self, file: &File) -> String {
        match file.kind {
            FileKind::Folder => things(file.inside.unwrap_or_default() as usize),
            _ => format!("{}, {}", words::size(file.size as i64), words::ago(file.trashed_at.unwrap_or(file.added_at))),
        }
    }

    /// The picture of a file, or a drawing if it has none, in a box of this size.
    pub fn drawing(&self, file: &File, size: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(it) = as_photo(file).filter(|_| file.has_preview) {
            let radius = px(if size > 60. { 5. } else { 3. });
            let picture = photo(&it, size > 300., radius, 1., &self.pictures, window, cx);
            // In its own shape, so that it can be told whether a photo is upright.
            let (width, height) = (file.width.unwrap_or(1).max(1) as f32, file.height.unwrap_or(1).max(1) as f32);
            let fits = size / width.max(height);
            let least = size * 0.4;
            let (width, height) = ((width * fits).max(least), (height * fits).max(least));
            return div().relative().w(px(width)).h(px(height)).child(picture).into_any_element();
        }
        // Systems draw their largest ones for this size, and nobody needs larger ones.
        let size = px(size.min(if size > 60. { 128. } else { 32. }));
        let icon = if file.kind == FileKind::Folder { FileIcon::folder() } else { FileIcon::of(&file.name) };
        icon.size(size).into_any_element()
    }

    fn card(
        &self,
        index: usize,
        file: &File,
        picture: f32,
        grid: &Grid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let id = file.id;
        let hovered = window.use_keyed_state((ElementId::from(id), "hovered"), cx, |_, _| false);
        let is_hovered = *hovered.read(cx);
        let (chosen, choosing) = (self.chosen.contains(&id), self.chosen.len() > 1);
        let size = (picture - 14.).min(grid.width - 16.);
        let shown = div()
            .flex()
            .items_center()
            .justify_center()
            .h(px(picture))
            .pt(px(4.))
            .child(self.drawing(file, size, window, cx));
        let is_opening = self.opening == Some(id);
        self.item(index, file, cx)
            .flex()
            .flex_col()
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                })
            })
            .child(shown)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .flex_1()
                    .px(px(5.))
                    .child(self.name(file, true, cx))
                    .child(div().text_center().text_caption(&style).truncate().child(self.about(file))),
            )
            .when(is_opening, |this| {
                this.child(div().absolute().top(px(8.)).right(px(8.)).child(progress_ring("opening", px(16.), cx)))
            })
            .child(choose_button(
                ElementId::from(id),
                chosen,
                choosing || is_hovered,
                (c.text_tertiary, c.flyout),
                cx.listener(move |this, event: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.choose(index, event.modifiers().shift, cx);
                }),
                cx,
            ))
            .into_any_element()
    }

    fn tile(&self, index: usize, file: &File, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let picture = match self.opening {
            Some(id) if id == file.id => progress_ring("opening", px(18.), cx).into_any_element(),
            _ => self.drawing(file, 36., window, cx),
        };
        self.item(index, file, cx)
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(6.))
            .child(div().flex().flex_none().items_center().justify_center().size(px(40.)).child(picture))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.name(file, false, cx))
                    .child(div().text_caption(&style).truncate().child(self.about(file))),
            )
            .into_any_element()
    }

    fn line(
        &self,
        index: usize,
        file: &File,
        columns: &[Column],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let picture = match self.opening {
            Some(id) if id == file.id => progress_ring("opening", px(14.), cx).into_any_element(),
            _ => self.drawing(file, 20., window, cx),
        };
        let habits = self.habits.read(cx);
        let cells = columns.iter().map(|column| {
            let words: SharedString = match column {
                Column::Name => "".into(),
                Column::Folder => self.folders.read(cx).name(&Where::around(file)),
                Column::Added => words::ago(file.trashed_at.unwrap_or(file.added_at)).into(),
                Column::Kind => order::kind(file).into(),
                Column::Size if file.kind == FileKind::Folder => {
                    things(file.inside.unwrap_or_default() as usize).into()
                }
                Column::Size => words::size(file.size as i64).into(),
            };
            let cell = div().flex_none().w(px(habits.width(*column))).pl(px(8.)).truncate().text_caption(&style);
            cell.when(*column == Column::Size, |this| this.text_right()).child(words)
        });
        let cells: Vec<_> = cells.collect();
        self.item(index, file, cx)
            .flex()
            .items_center()
            .px(px(7.))
            .child(div().flex().flex_none().items_center().justify_center().w(px(22.)).child(picture))
            .child(div().flex_1().min_w_0().pl(px(8.)).child(self.name(file, false, cx)))
            .children(cells)
            .into_any_element()
    }

    /// The columns there is room for, after the name.
    fn columns_for(&self, window: &Window, cx: &App) -> Vec<Column> {
        const NAME: f32 = 220.;
        let habits = self.habits.read(cx);
        let wanted = match self.here.is_mixed() {
            true => vec![Column::Added, Column::Folder, Column::Size, Column::Kind],
            false => vec![Column::Added, Column::Size, Column::Kind],
        };
        let mut room = self.room(window, cx) - NAME;
        let fits = wanted.into_iter().filter(|column| {
            let width = habits.width(*column);
            let fits = width <= room;
            if fits {
                room -= width;
            }
            fits
        });
        let fits: Vec<Column> = fits.collect();
        let order = [Column::Folder, Column::Added, Column::Kind, Column::Size];
        order.into_iter().filter(|column| fits.contains(column)).collect()
    }

    /// What the columns are. A click sorts by one, and its edge can be pulled.
    fn head(&self, columns: &[Column], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let look = self.look(cx);
        let cells = std::iter::once(&Column::Name).chain(columns).map(|&column| {
            let name = match column {
                Column::Name => "Name",
                Column::Folder => "Folder",
                Column::Added if self.here == Where::Trash => "Deleted",
                Column::Added => "Added",
                Column::Kind => "Kind",
                Column::Size => "Size",
            };
            let arrow = (look.by == Some(column)).then(|| {
                let icon = if look.down { Icon::ChevronDown } else { Icon::ChevronUp };
                icon.size(px(12.)).text_color(c.accent_text)
            });
            let width = self.habits.read(cx).width(column);
            let handle = (column != Column::Name).then(|| {
                let edge = c.divider;
                div()
                    .id(("column-edge", column as usize))
                    .absolute()
                    .left(px(-3.))
                    .top(px(6.))
                    .bottom(px(6.))
                    .w(px(7.))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .occlude()
                    .child(div().h_full().w(px(1.)).mx(px(3.)).bg(edge))
                    .on_drag(ColumnDrag(column), |drag, _, _, cx| {
                        let column = drag.0;
                        cx.new(|_| ColumnDrag(column))
                    })
                    .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<ColumnDrag>, _, cx| {
                        if event.drag(cx).0 == column {
                            let away = (event.bounds.center().x - event.event.position.x).as_f32();
                            this.habits.update(cx, |habits, cx| {
                                let width = habits.width(column) + away;
                                habits.set_width(column, Some(width), cx);
                            });
                        }
                    }))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if event.click_count() == 2 {
                            this.habits.update(cx, |habits, cx| habits.set_width(column, None, cx));
                        }
                    }))
            });
            div()
                .id(("column", column as usize))
                .role(Role::ColumnHeader)
                .aria_label(name)
                .relative()
                .flex()
                .items_center()
                .gap(px(4.))
                .h_full()
                .map(|this| match column {
                    Column::Name => this.flex_1().min_w_0().pl(px(30.)),
                    _ => this.flex_none().w(px(width)).pl(px(8.)),
                })
                .when(column == Column::Size, |this| this.justify_end())
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
                .child(name)
                .children(arrow)
                .children(handle)
        });
        let cells: Vec<_> = cells.collect();
        div()
            .flex()
            .flex_none()
            .h(px(HEAD))
            .px(px(16.))
            .border_b_1()
            .border_color(c.divider)
            .text_caption(&style)
            .children(cells)
            .into_any_element()
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (icon, title, text) = match &self.here {
            Where::Found(_) => (Icon::Search, "Nothing found", "Try another word, or a part of the name."),
            Where::Trash => (Icon::Delete, "The trash is empty", "What you delete waits here for 30 days."),
            Where::Recent => (Icon::Clock, "Nothing here yet", "The files that came last will be here."),
            Where::Top(Space::Private) => {
                (Icon::Lock, "Only yours", "Nobody else at home can see what you put here, not even who runs the hub.")
            }
            _ => (Icon::Folder, "This folder is empty", "Drop files or whole folders here, or paste them."),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .pt(px(110.))
            .child(icon.size(px(40.)).text_color(style.colors.text_tertiary))
            .child(div().pt(px(8.)).text_subtitle(&style).child(title))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(text))
            .into_any_element()
    }

    /// One click chooses, two open, as people are used to from the files on their computer.
    fn press(&mut self, index: usize, file: &File, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = event.modifiers();
        window.focus(&self.focus, cx);
        if event.click_count() == 2 {
            self.click(file, window, cx);
        } else if keys.secondary(cx) || keys.shift {
            self.choose(index, keys.shift, cx);
        } else {
            self.chosen.only(file.id);
            self.look_aside(cx);
            cx.notify();
        }
    }

    fn choose(&mut self, index: usize, range: bool, cx: &mut Context<Self>) {
        self.chosen.choose(index, range, self.ids());
        self.look_aside(cx);
        cx.notify();
    }

    /// Between the files. A frame begins here.
    pub fn press_on_nothing(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.on_item) {
            return;
        }
        self.finish_renaming(true, cx);
        window.focus(&self.focus, cx);
        let list = self.scroll.0.borrow().base_handle.clone();
        let more = event.modifiers.secondary(cx) || event.modifiers.shift;
        if !more {
            self.chosen.clear();
            self.look_aside(cx);
        }
        if list.bounds().contains(&event.position) && !self.files().is_empty() {
            let from = self.on_list(event.position);
            let kept = if more { self.chosen.iter().copied().collect() } else { HashSet::new() };
            self.frame = Some(Frame { from, to: from, pointer: event.position, kept, scrolls: false });
        }
        cx.notify();
    }

    /// A place on the window as one on the list, which may be scrolled.
    fn on_list(&self, at: Point<Pixels>) -> (f32, f32) {
        let list = self.scroll.0.borrow().base_handle.clone();
        let at = at - list.bounds().origin - list.offset();
        (at.x.as_f32(), at.y.as_f32())
    }

    fn stretch(&mut self, pointer: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.on_list(pointer);
        let grid = self.grid(window, cx);
        let ids = self.ids();
        let list = self.scroll.0.borrow().base_handle.bounds();
        let Some(frame) = &mut self.frame else { return };
        (frame.pointer, frame.to) = (pointer, to);
        let touched = grid.touched(frame.from, frame.to, ids.len());
        self.chosen.choose_all(frame.kept.iter().copied().chain(touched.into_iter().map(|index| ids[index])));
        let outside = pointer.y < list.top() || pointer.y > list.bottom();
        if outside && !frame.scrolls {
            frame.scrolls = true;
            self.scroll_along(window, cx);
        }
        cx.notify();
    }

    /// Goes on while a frame reaches over the top or the bottom, faster the further it does.
    fn scroll_along(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(16)).await;
                let goes_on = this.update_in(cx, |this, window, cx| {
                    let list = this.scroll.0.borrow().base_handle.clone();
                    let (bounds, offset) = (list.bounds(), list.offset());
                    let Some(frame) = &mut this.frame else { return false };
                    let pointer = frame.pointer;
                    let over = (pointer.y - bounds.bottom()).max(px(0.)) + (pointer.y - bounds.top()).min(px(0.));
                    if over == px(0.) {
                        frame.scrolls = false;
                        return false;
                    }
                    let by = (over * 0.3).clamp(px(-28.), px(28.));
                    let y = (offset.y - by).clamp(-list.max_offset().y.abs(), px(0.));
                    if y != offset.y {
                        list.set_offset(point(offset.x, y));
                        this.stretch(pointer, window, cx);
                    }
                    true
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn frame(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let frame = self.frame.as_ref()?;
        let c = cx.style().colors.clone();
        let offset = self.scroll.0.borrow().base_handle.offset();
        let (from, to) = (frame.from, frame.to);
        let (left, top) = (from.0.min(to.0) + offset.x.as_f32(), from.1.min(to.1) + offset.y.as_f32());
        let (width, height) = ((from.0 - to.0).abs(), (from.1 - to.1).abs());
        let page = cx.entity();
        let follow = canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                let moving = page.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    moving.update(cx, |page, cx| match event.pressed_button {
                        Some(MouseButton::Left) => page.stretch(event.position, window, cx),
                        // It was let go outside of the window.
                        _ => page.let_go(cx),
                    });
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() {
                        page.update(cx, |page, cx| page.let_go(cx));
                    }
                });
            },
        );
        let drawn = (width > 2. || height > 2.).then(|| {
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(height))
                .rounded(px(3.))
                .border_1()
                .border_color(c.accent.opacity(0.8))
                .bg(c.accent.opacity(0.12))
        });
        Some(div().absolute().inset_0().child(follow.absolute().size_full()).children(drawn).into_any_element())
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        self.frame = None;
        self.look_aside(cx);
        cx.notify();
    }

    fn open_menu(&mut self, file: &File, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if !self.chosen.contains(&file.id) {
            self.chosen.only(file.id);
            self.look_aside(cx);
        }
        let files = self.all_chosen();
        let deeds = self.deeds(&files, cx);
        let options: Vec<Picked> = deeds.iter().map(|deed| deed.picked()).collect();
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.act(deeds[index], &files, window, cx));
        };
        open_menu(at, options, pick, window, cx);
        cx.notify();
    }

    /// What can be done where nothing is.
    pub fn menu_of_nothing(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        type Act = Box<dyn Fn(&mut Explorer, &mut Window, &mut Context<Explorer>)>;
        window.focus(&self.focus, cx);
        self.chosen.clear();
        let mut all: Vec<(Picked, Act)> = Vec::new();
        if let Some(target) = self.folders.read(cx).target(&self.here) {
            all.push((
                Picked::from("New folder").icon(Icon::Named("folder-add")).keys(keys("Ctrl+Shift+N")),
                Box::new(|this, _, cx| this.make_folder(cx)),
            ));
            if self.can_paste(cx) {
                all.push((
                    Picked::from("Paste").icon(Icon::Named("paste")).keys(keys("Ctrl+V")),
                    Box::new(move |this, _, cx| this.paste(target, cx)),
                ));
            }
            all.push((
                Picked::from("Add files").icon(Icon::File).divided(),
                Box::new(move |this, _, cx| pick::ask_for(this.uploads.clone(), target, Wanted::Files, cx)),
            ));
            all.push((
                Picked::from("Add a folder").icon(Icon::Upload),
                Box::new(move |this, _, cx| pick::ask_for(this.uploads.clone(), target, Wanted::Folder, cx)),
            ));
        }
        if is_anything_done(cx) {
            all.push((
                Picked::from("Undo").icon(Icon::Undo).keys(keys("Ctrl+Z")).divided(),
                Box::new(|_, _, cx| undo(cx)),
            ));
        }
        all.push((
            Picked::from("Choose all").icon(Icon::Check).keys(keys("Ctrl+A")).divided(),
            Box::new(|this, _, cx| {
                this.chosen.choose_all(this.ids());
                cx.notify();
            }),
        ));
        all.push((Picked::from("Refresh").icon(Icon::Refresh).keys("F5"), Box::new(|this, _, cx| this.load(cx))));
        let (options, acts): (Vec<Picked>, Vec<Act>) = all.into_iter().unzip();
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| acts[index](page, window, cx));
        };
        open_menu(at, options, pick, window, cx);
        cx.notify();
    }

    /// What can be done with everything that is chosen.
    pub fn actions(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // While a frame is drawn, it would be in the way.
        let room = self.room(window, cx);
        let files = if self.frame.is_some() { Vec::new() } else { self.all_chosen() };
        // One can do more, but not with a button for each.
        let deeds: Vec<Deed> = self.deeds(&files, cx).into_iter().filter(|deed| deed.for_many()).collect();
        let buttons: Vec<AnyElement> = deeds
            .into_iter()
            .map(|deed| {
                let (icon, text, _) = deed.looks();
                let files = files.clone();
                let button =
                    if room < 640. { Button::icon_only(text, icon, text) } else { Button::new(text, text).icon(icon) };
                button
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(move |this, _, window, cx| this.act(deed, &files, window, cx)))
                    .into_any_element()
            })
            .collect();
        let none = cx.listener(|this, _: &ClickEvent, _, cx| {
            this.chosen.clear();
            cx.notify();
        });
        // One that was only clicked is no reason to put something in the way.
        bar(if files.len() > 1 { files.len() } else { 0 }, |_, _| buttons, none, window, cx)
    }
}
