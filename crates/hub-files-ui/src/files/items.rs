//! The files themselves: as pictures in three sizes, or as a list with columns.

use std::{collections::HashSet, ops::Range};

use gpui_kit::component::input::Escape;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, Empty, ExternalPaths, MouseButton, MouseDownEvent,
    Pixels, Point, Role, SharedString, Stateful, StyledText, Window, div, px, size, uniform_list,
};
use hub_app::{
    DraggedFiles, Loaded, OtherHomes, could_not_load, faces, group_face, is_anything_done, named_group, open_group,
    things_for, undo, who_can_see, words,
};
use hub_client::protocol::{Destination, File, FileKind, homes::FILES};
use hub_ui::{
    ActiveStyle, Button, Edge, Field, FileIcon, Icon, Lasso, Lassoed, Picked, Reachable, StyledText as _, begin_lasso,
    behind_lines, choose_button, empty_page_with, high, home_sign, lasso, main_row, open_menu, progress_ring,
    pull_edge, pulled, with_bar,
};
use hub_views::files::{
    date_of,
    deeds::Deed,
    order::{self, Column},
    places::Where,
    things,
};
use uuid::Uuid;

use super::{
    Explorer, as_photo,
    deeds::{is_cut, picked},
    grid::Grid,
    habits::{Look, View},
    icon_of,
    keys::keys,
    picture_of,
    places::icon,
};
use crate::{
    cover::photo,
    pick::{self, Wanted},
};

const EDGE: &str = "edge-of-column";
/// What the name keeps, however wide the columns after it are.
const LEAST_FOR_NAME: f32 = 220.;

impl Lassoed for Explorer {
    type Id = Uuid;

    fn lasso(&mut self) -> &mut Option<Lasso<Uuid>> {
        &mut self.lasso
    }

    fn within(&self, area: Bounds<Pixels>, window: &Window, cx: &Context<Self>) -> Vec<Uuid> {
        let ids = self.ids();
        let corner = |at: Point<Pixels>| (at.x.as_f32(), at.y.as_f32());
        let touched = self.grid(window, cx).touched(corner(area.origin), corner(area.bottom_right()), ids.len());
        touched.into_iter().map(|index| ids[index]).collect()
    }

    fn choose(&mut self, ids: HashSet<Uuid>, _: &mut Context<Self>) {
        self.chosen.choose_all(ids);
    }

    fn finished(&mut self, cx: &mut Context<Self>) {
        self.look_aside(cx);
    }
}

/// The entries of a menu, and what they do.
pub type Offers = (Vec<Picked>, Box<dyn Fn(usize, &mut Window, &mut App)>);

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
                let notice = could_not_load("Couldn't load your files", words.clone());
                return div().p(px(16.)).child(notice).into_any_element();
            }
            Loaded::Loading => {
                let ring = progress_ring("loading", px(28.), cx);
                return div().flex().justify_center().pt(px(110.)).child(ring).into_any_element();
            }
        };
        if files.is_empty() {
            return self.nothing(cx);
        }
        let grid = self.grid(window, cx);
        self.columns = grid.columns;
        let view = self.look(cx).view;
        self.order.set(view as usize, grid.columns, files.iter().map(|file| file.id), window, cx);
        let details = view == View::Details;
        // One that comes or goes would move the edge away from the pointer.
        let is_pulled = matches!(pulled(cx), Some(ElementId::NamedInteger(name, _)) if name == EDGE);
        let columns = match self.with_columns.take().filter(|_| is_pulled && details) {
            Some(columns) => Some(columns),
            None => details.then(|| self.columns_for(window, cx)),
        };
        self.with_columns = columns.clone();
        let head = columns.as_ref().map(|columns| self.head(columns, window, cx));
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
            .child(with_bar(list, &self.scroll))
            .children(lasso(self.lasso.as_ref(), cx));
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
            let cell = div().flex_none().w(px(grid.width)).h(px(grid.height)).child(item);
            Some(self.order.cell(&file.id, size(px(grid.width + grid.gap), px(grid.row_height())), cell))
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

    fn is_renamed(&self, file: &File) -> bool {
        self.renaming.as_ref().is_some_and(|renaming| renaming.id == file.id)
    }

    /// What every file does, whatever it looks like.
    fn item(&self, index: usize, file: &File, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = cx.style().colors.clone();
        let (id, space) = (file.id, file.space);
        let trash = self.here == Where::Trash;
        let takes = file.kind == FileKind::Folder && !trash;
        let into = Destination { space, parent: Some(id) };
        let (for_press, for_click, for_menu) = (file.clone(), file.clone(), file.clone());
        let (line, glow) = (c.accent, c.selected);
        div()
            .id(id)
            .role(Role::ListItem)
            .aria_label(file.title().to_owned())
            .aria_selected(self.chosen.contains(&id))
            .when(self.chosen.last() == Some(id), |this| this.aria_active_descendant_of(&self.focus))
            .relative()
            .size_full()
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .rounded(px(6.))
            .when(is_cut(id, cx), |this| this.opacity(0.5))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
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
            .when(!trash, |this| {
                this.on_drag(self.dragged(file), |dragged, held, _, cx| cx.new(|_| dragged.held(held)))
            })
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
                .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                    cx.stop_propagation();
                    this.bring(paths.paths().to_vec(), into, window, cx);
                }))
            })
    }

    /// What goes along with the pointer.
    fn dragged(&self, file: &File) -> DraggedFiles {
        let ids: Vec<Uuid> = self.meant(file).iter().map(|file| file.id).collect();
        let name = if ids.len() > 1 { "Files".to_owned() } else { file.name.clone() };
        DraggedFiles::new(ids, icon_of(file), name)
    }

    /// The name on the accent color if the file is selected, and what else there is to say about it.
    fn title(&self, file: &File, about: String, centered: bool, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let is_named = self.chosen.contains(&file.id) && !self.is_renamed(file);
        let words = StyledText::new(file.title().to_owned());
        let ground = is_named.then(|| behind_lines(words.layout(), centered, c.accent));
        let name = main_row(is_named, cx, |cx| self.name(file, words, centered, cx));
        let name = div().relative().max_w_full().min_w_0().px(px(5.)).children(ground).child(name);
        let name = name.when(self.is_renamed(file), |this| this.w_full());
        let about =
            div().max_w_full().px(px(5.)).truncate().text_caption(&style).text_color(c.accent_text).child(about);
        let title = div().flex().flex_col().min_w_0();
        title.map(|this| if centered { this.items_center() } else { this.items_start() }).child(name).child(about)
    }

    /// The name, or the field for another one.
    fn name(&self, file: &File, words: StyledText, centered: bool, cx: &mut Context<Self>) -> AnyElement {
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
                let name = div().text_body(&cx.style()).child(words);
                match centered {
                    // There is room for a second line under a large picture.
                    true => name.text_center().line_clamp(2).text_ellipsis().into_any_element(),
                    false => name.truncate().into_any_element(),
                }
            }
        }
    }

    /// Small and quiet under a name.
    fn about(&self, file: &File) -> String {
        if let Some(within) = &file.within {
            return within.written();
        }
        match file.kind {
            FileKind::Folder => things(file.inside.unwrap_or_default() as usize),
            _ => {
                let date = file.trashed_at.unwrap_or_else(|| date_of(file));
                format!("{}, {}", words::size(file.size as i64), words::ago(date))
            }
        }
    }

    /// The picture of a file, or a drawing if it has none, in a box of this size. With a sign in the corner if another
    /// home shares it or can see it, or if anyone can open it with a link.
    pub fn drawing(&self, file: &File, size: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let drawing = self.picture(file, size, window, cx);
        let theirs = file.home.as_ref().filter(|_| file.parent.is_none());
        let is_seen = || !OtherHomes::who_see(FILES, file.id, cx).is_empty();
        let seen_by = match file.home {
            Some(_) => None,
            None if OtherHomes::has_link(FILES, file.id, cx) => Some(Icon::Link),
            None => is_seen().then_some(Icon::Named("homes")),
        };
        if theirs.is_none() && seen_by.is_none() {
            return drawing;
        }
        let c = cx.style().colors.clone();
        let mark = px((size * 0.3).clamp(12., 26.));
        let mark_of = match theirs {
            Some(home) => Some(home_sign(&home.name, mark).into_any_element()),
            None => seen_by.map(|icon| {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(mark)
                    .rounded(mark * 0.3)
                    .bg(c.accent_ground)
                    .child(icon.size(mark * 0.66).text_color(c.on_accent))
                    .into_any_element()
            }),
        };
        let corner =
            div().absolute().right(px(-3.)).bottom(px(-3.)).rounded(mark * 0.36).border_1().border_color(c.card);
        div().relative().child(drawing).child(corner.children(mark_of)).into_any_element()
    }

    fn picture(&self, file: &File, size: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(it) = picture_of(file) {
            let is_page = as_photo(file).is_none();
            let radius = px(match size > 60. {
                true if !is_page => 5.,
                true => 3.,
                false => 2.,
            });
            // The words on a page need all the pixels there are.
            let picture = photo(&it, size > if is_page { 150. } else { 300. }, radius, &self.pictures, window, cx);
            // In its own shape, so that it can be told whether a photo is upright.
            let (width, height) = (file.width.unwrap_or(1).max(1) as f32, file.height.unwrap_or(1).max(1) as f32);
            let fits = size / width.max(height);
            let least = size * 0.4;
            let (width, height) = ((width * fits).max(least), (height * fits).max(least));
            let picture = div().relative().w(px(width)).h(px(height)).child(picture);
            // Paper is white, and so is what it lies on.
            let line = cx.style().colors.edge;
            let edge = div().absolute().inset_0().rounded(radius).border_1().border_color(line);
            let on_paper = |this: Div| this.rounded(radius).shadow_sm().child(edge);
            return picture.when(is_page, on_paper).into_any_element();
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
        let is_chosen = self.chosen.contains(&id);
        let size = (picture - 18.).min(grid.width - 20.);
        let drawing = self.drawing(file, size, window, cx);
        let choose = choose_button(
            ElementId::from(id),
            is_chosen,
            is_hovered,
            (c.text_tertiary, c.flyout),
            cx.listener(move |this, event: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.choose(index, event.modifiers().shift, cx);
            }),
            cx,
        );
        let shown = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(picture))
            .rounded(px(8.))
            .when(is_chosen, |this| this.bg(c.here))
            .child(drawing)
            .child(choose);
        // Under a small picture there is no room for when it was changed as well.
        let about = match file.kind {
            FileKind::Folder => self.about(file),
            _ if file.within.is_some() || picture > 150. => self.about(file),
            _ => words::size(file.size as i64),
        };
        let is_opening = self.opening == Some(id);
        self.item(index, file, cx)
            .flex()
            .flex_col()
            .items_center()
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                })
            })
            .child(shown)
            .child(self.title(file, about, true, cx).w_full().flex_1().pt(px(4.)))
            .when(is_opening, |this| {
                this.child(div().absolute().top(px(8.)).right(px(8.)).child(progress_ring("opening", px(16.), cx)))
            })
            .into_any_element()
    }

    fn tile(&self, index: usize, file: &File, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.style().colors.clone();
        let picture = match self.opening {
            Some(id) if id == file.id => progress_ring("opening", px(18.), cx).into_any_element(),
            _ => self.drawing(file, 36., window, cx),
        };
        self.item(index, file, cx)
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(4.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(44.))
                    .rounded(px(6.))
                    .when(self.chosen.contains(&file.id), |this| this.bg(c.here))
                    .child(picture),
            )
            .child(self.title(file, self.about(file), false, cx).flex_1())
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
        let c = cx.style().colors.clone();
        let is_renamed = self.is_renamed(file);
        let ground = match self.chosen.contains(&file.id) {
            true if is_renamed => Some(c.here),
            true => Some(c.accent),
            // Every other row is a little darker, so that a wide one can be followed to its end.
            false => (index % 2 == 1).then_some(c.card),
        };
        let is_here = self.chosen.contains(&file.id) && !is_renamed;
        let row = main_row(is_here, cx, |cx| self.cells(file, columns, window, cx));
        self.item(index, file, cx).when_some(ground, |this, ground| this.bg(ground)).child(row).into_any_element()
    }

    /// What is in the columns.
    fn cells(&self, file: &File, columns: &[Column], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let picture = match self.opening {
            Some(id) if id == file.id => progress_ring("opening", px(14.), cx).into_any_element(),
            _ => self.drawing(file, 20., window, cx),
        };
        let habits = self.habits.read(cx);
        let cells = columns.iter().map(|column| {
            let words: SharedString = match column {
                Column::Name => "".into(),
                Column::Folder => match &file.within {
                    Some(within) => within.written().into(),
                    None => self.folders.read(cx).name(&Where::around(file)).into(),
                },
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
        div()
            .flex()
            .items_center()
            .size_full()
            .px(px(7.))
            .child(div().flex().flex_none().items_center().justify_center().w(px(22.)).child(picture))
            .child(div().flex_1().min_w_0().pl(px(8.)).child(self.name(
                file,
                StyledText::new(file.title().to_owned()),
                false,
                cx,
            )))
            .children(cells)
    }

    /// The columns there is room for, after the name.
    fn columns_for(&self, window: &Window, cx: &App) -> Vec<Column> {
        let habits = self.habits.read(cx);
        let wanted = match self.here.is_mixed() {
            true => vec![Column::Added, Column::Folder, Column::Size, Column::Kind],
            false => vec![Column::Added, Column::Size, Column::Kind],
        };
        let mut room = self.room(window, cx) - LEAST_FOR_NAME;
        let fits = wanted.into_iter().filter(|column| {
            let width = habits.width(*column);
            // One that was pulled as wide as it can be takes exactly what is left.
            let fits = width <= room + 0.5;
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
    fn head(&self, columns: &[Column], window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let look = self.look(cx);
        let taken: f32 = columns.iter().map(|column| self.habits.read(cx).width(*column)).sum();
        // Wider than this, one column would push another one out of the list, and jump away from under the pointer.
        let spare = (self.room(window, cx) - LEAST_FOR_NAME - taken).max(0.);
        let cells = std::iter::once(&Column::Name).chain(columns).map(|&column| {
            let name = match column {
                Column::Name => "Name",
                Column::Folder => "Folder",
                Column::Added if self.here == Where::Trash => "Deleted",
                Column::Added => "Added",
                Column::Kind => "Type",
                Column::Size => "Size",
            };
            let arrow = (look.by == Some(column)).then(|| {
                let icon = if look.down { Icon::ChevronDown } else { Icon::ChevronUp };
                icon.size(px(12.)).text_color(c.accent_text)
            });
            let width = self.habits.read(cx).width(column);
            let handle = (column != Column::Name).then(|| {
                let habits = self.habits.clone();
                // The column has its edge on the left, so the name gets what it gives away.
                pull_edge(
                    (EDGE, column as usize),
                    Edge::Right,
                    width,
                    move |wanted, _, cx| {
                        let wanted = wanted.map(|wanted| wanted.min(width + spare));
                        habits.update(cx, |habits, cx| habits.set_width(column, wanted, cx));
                    },
                    cx,
                )
                .child(div().absolute().left(px(3.5)).top(px(6.)).bottom(px(6.)).w(px(1.)).bg(c.divider))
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
                .reachable(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
                .child(name)
                .children(arrow)
                .children(handle)
        });
        let cells: Vec<_> = cells.collect();
        div()
            .flex()
            .flex_none()
            .h(high(28.))
            .px(px(16.))
            .border_b_1()
            .border_color(c.divider)
            .text_caption(&style)
            .children(cells)
            .into_any_element()
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (title, text): (SharedString, SharedString) = match &self.here {
            Where::Found(_) => ("No results".into(), "Try a different name.".into()),
            Where::Trash => ("The trash is empty".into(), "Deleted items stay here for 30 days.".into()),
            Where::Recent => ("No recent files".into(), "Your latest files show up here.".into()),
            Where::Top(space) => (things_for(*space, "Files", cx), who_can_see(*space, "files here", cx)),
            Where::Folder(_) => ("This folder is empty".into(), "Drag files or folders here, or paste them.".into()),
        };
        let group = match &self.here {
            Where::Top(space) => named_group(*space, cx).map(|group| (group.id, group_face(group, px(56.), cx))),
            _ => None,
        };
        let faces = match &self.here {
            Where::Top(space) if group.is_none() => {
                faces(*space, px(40.), c.pane, cx).map(IntoElement::into_any_element)
            }
            _ => None,
        };
        let (group, picture) = group.unzip();
        let sign = picture.or(faces).unwrap_or_else(|| {
            icon(&self.here).size(px(40.)).text_color(c.text_tertiary.opacity(0.7)).into_any_element()
        });
        let upload = self.folders.read(cx).target(&self.here).map(|target| {
            let uploads = self.uploads.clone();
            Button::new("upload-first", "Upload files").icon(Icon::Upload).on_click(move |_, window, cx| {
                pick::ask_for(uploads.clone(), target, Wanted::Files, window, cx);
            })
        });
        let open = group.map(|group| {
            let open = Button::new("open-group", "Open group").icon(Icon::Named("group"));
            open.on_click(move |_, window, cx| open_group(group, window, cx))
        });
        empty_page_with(sign, title, text, cx)
            .h_full()
            .child(div().flex().gap(px(8.)).pt(px(8.)).children(upload).children(open))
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
        self.finish_renaming(true, cx);
        window.focus(&self.focus, cx);
        let more = event.modifiers.secondary(cx) || event.modifiers.shift;
        if !more {
            self.chosen.clear();
            self.look_aside(cx);
        }
        if !self.files().is_empty() {
            let list = self.scroll.0.borrow().base_handle.clone();
            let chosen: Vec<Uuid> = self.chosen.iter().copied().collect();
            begin_lasso(self, &list, chosen, event, cx);
        }
        cx.notify();
    }

    fn open_menu(&mut self, file: &File, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if !self.chosen.contains(&file.id) {
            self.chosen.only(file.id);
            self.look_aside(cx);
        }
        let (options, pick) = self.offers_of_chosen(cx);
        open_menu(at, options, pick, window, cx);
        cx.notify();
    }

    /// What can be done with what is chosen.
    pub fn offers_of_chosen(&self, cx: &mut Context<Self>) -> Offers {
        let files = self.all_chosen();
        let mut deeds = self.deeds(&files, cx);
        if files.len() == 1 {
            // With the other ways to see what is in it.
            let opens = [Deed::Open, Deed::Tab, Deed::Apart, Deed::Elsewhere, Deed::Document];
            let after = deeds.iter().take_while(|deed| opens.contains(deed)).count();
            deeds.insert(after, Deed::Preview);
        }
        let options: Vec<Picked> = deeds.iter().map(|deed| picked(*deed)).collect();
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.act(deeds[index], &files, window, cx));
        };
        (options, Box::new(pick))
    }

    pub fn menu_of_nothing(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.chosen.clear();
        let (options, pick) = self.offers_of_nothing(cx);
        open_menu(at, options, pick, window, cx);
        cx.notify();
    }

    /// What can be done where nothing is.
    pub fn offers_of_nothing(&self, cx: &mut Context<Self>) -> Offers {
        type Act = Box<dyn Fn(&mut Explorer, &mut Window, &mut Context<Explorer>)>;
        let mut all: Vec<(Picked, Act)> = Vec::new();
        if let Some(target) = self.folders.read(cx).target(&self.here) {
            all.push((
                Picked::from("New folder").icon(Icon::Named("folder-add")).keys(keys("Ctrl+Shift+N")),
                Box::new(|this, _, cx| this.make_folder(cx)),
            ));
            all.push((
                Picked::from("New text file").icon(Icon::Notes),
                Box::new(|this, _, cx| this.make_text_file(cx)),
            ));
            if self.can_paste(cx) {
                all.push((
                    Picked::from("Paste").icon(Icon::Named("paste")).keys(keys("Ctrl+V")),
                    Box::new(move |this, window, cx| this.paste(target, window, cx)),
                ));
            }
            all.push((
                Picked::from("Upload files").icon(Icon::File).divided(),
                Box::new(move |this, window, cx| {
                    pick::ask_for(this.uploads.clone(), target, Wanted::Files, window, cx)
                }),
            ));
            all.push((
                Picked::from("Upload folder").icon(Icon::Upload),
                Box::new(move |this, window, cx| {
                    pick::ask_for(this.uploads.clone(), target, Wanted::Folder, window, cx)
                }),
            ));
        }
        if is_anything_done(cx) {
            all.push((
                Picked::from("Undo").icon(Icon::Undo).keys(keys("Ctrl+Z")).divided(),
                Box::new(|_, _, cx| undo(cx)),
            ));
        }
        all.push((
            Picked::from("Select all").icon(Icon::Check).keys(keys("Ctrl+A")).divided(),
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
        (options, Box::new(pick))
    }
}
