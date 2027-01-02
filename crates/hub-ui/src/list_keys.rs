use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gpui_kit::component::input::{Enter, Escape, MoveDown};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Div, ElementId, FocusHandle, KeyDownEvent, Pixels, Point, Role, ScrollHandle, SharedString, Stateful,
    UniformListScrollHandle, Window, canvas, fill, point, px, size,
};
use web_time::Instant;

use crate::{
    ActiveStyle, Icon,
    choose::{is_for_menu, right_click},
    focus::rings,
    frame::{item, marked, side_icon},
    in_view::way_to,
};

/// What somebody wants from a list with the keyboard. Rows are counted from 0, or are what the page takes them for. A page
/// leaves out what it has nothing for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKey<Row = usize> {
    /// Selects this row, and shows beside the list what it is about.
    Select(Row),
    /// Enter on the selected row. It opens in a window of its own, or else the keyboard goes to what is beside the list.
    Open(Row),
    /// F2.
    Rename(Row),
    /// Delete.
    Delete(Row),
    /// The arrow to the left, for a list with rows below others: hides what is below this one, or goes to the one above.
    Fold(Row),
    /// The arrow to the right: shows what is below this one, or goes there.
    Unfold(Row),
    /// Escape. The first one closes what the row shows, and the next one selects nothing.
    Close,
}

impl ListKey {
    fn of<Row>(self, row: impl FnOnce(usize) -> Option<Row>) -> Option<ListKey<Row>> {
        Some(match self {
            Self::Select(at) => ListKey::Select(row(at)?),
            Self::Open(at) => ListKey::Open(row(at)?),
            Self::Rename(at) => ListKey::Rename(row(at)?),
            Self::Delete(at) => ListKey::Delete(row(at)?),
            Self::Fold(at) => ListKey::Fold(row(at)?),
            Self::Unfold(at) => ListKey::Unfold(row(at)?),
            Self::Close => ListKey::Close,
        })
    }
}

/// The rows of a list at the moment. Headings between them are none.
#[derive(Clone, Default)]
pub struct Rows {
    count: usize,
    at: Option<usize>,
    name: Option<Name>,
}

type Name = Rc<dyn Fn(usize, &App) -> SharedString>;

impl Rows {
    /// `at` is the selected one.
    pub fn new(count: usize, at: Option<usize>) -> Self {
        Self { count, at: at.filter(|at| *at < count), name: None }
    }

    /// What each row is called. With it, typing a few letters leads to the next row that begins with them.
    pub fn named(mut self, name: impl Fn(usize, &App) -> SharedString + 'static) -> Self {
        self.name = Some(Rc::new(name));
        self
    }
}

/// What was typed a moment ago, and when.
type Typed = Option<(String, Instant)>;

/// After this long, letters begin a new word.
const PAUSE: Duration = Duration::from_millis(900);

/// Makes a list work as in every program for a computer: arrow keys, Home, End and the page keys select a row, and so do
/// the first letters of its name. Enter opens it, the menu key opens its menu, and Escape closes it again. The list itself
/// stays as it is all the while. Which row is selected is for the page to know, and [`to_go_to`](crate::to_go_to) marks it.
///
/// Put [`Self::around`] around the page or only the list, [`Self::field`] around a field that searches it, and
/// [`Self::row`] or [`Self::item`] make the rows. The whole list is one stop for the Tab key.
///
/// A right click is not a selection: its menu is about the row under the pointer, and what is beside the list stays.
#[derive(Clone)]
pub struct ListKeys {
    name: SharedString,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The selected row is another one, and may be out of view.
    is_new: Rc<Cell<bool>>,
    /// Where the selected row is.
    spot: Rc<Cell<Bounds<Pixels>>>,
    typed: Rc<RefCell<Typed>>,
}

impl ListKeys {
    /// `name` says what is in the list to those who can't see it, such as "Chats".
    pub fn new(name: impl Into<SharedString>, cx: &mut App) -> Self {
        Self {
            name: name.into(),
            focus: cx.focus_handle().tab_stop(true).tab_index(0),
            scroll: ScrollHandle::new(),
            is_new: Rc::default(),
            spot: Rc::new(Cell::new(Bounds::new(Point::default(), size(px(0.), px(30.))))),
            typed: Rc::default(),
        }
    }

    /// For a long list, whose rows are only drawn while they are in view. The page scrolls it to the selected row itself.
    pub fn long(name: impl Into<SharedString>, list: &UniformListScrollHandle, cx: &mut App) -> Self {
        Self { scroll: list.0.borrow().base_handle.clone(), ..Self::new(name, cx) }
    }

    /// For `track_scroll` of what the rows are in.
    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// From now on the keys go to the list, such as after a click in it.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Scrolls to the selected row when it is drawn next.
    pub fn reveal(&self) {
        self.is_new.set(true);
    }

    /// For a screen reader it is a list, unless it already is something else, and it reads the selected row while the keys
    /// go to the list.
    pub fn around<E: InteractiveElement>(
        &self,
        mut list: E,
        rows: Rows,
        on_key: impl Fn(ListKey, &mut Window, &mut App) + 'static,
    ) -> E {
        let element = list.interactivity();
        element.element_id.get_or_insert_with(|| (&self.focus).into());
        if element.a11y_role().is_none() {
            element.set_a11y_role(Role::List);
            element.set_a11y_label(self.name.clone());
        }
        let keys = self.clone();
        list.track_focus(&self.focus).on_key_down(move |event: &KeyDownEvent, window, cx| {
            let with = event.keystroke.modifiers;
            // A field or a button in the list has the keys for itself.
            if !keys.focus.is_focused(window) || with.control || with.alt || with.platform {
                return;
            }
            if is_for_menu(&event.keystroke) && rows.at.is_some() {
                cx.stop_propagation();
                right_click(keys.spot.get(), window, cx);
                return;
            }
            let meant = meant(&event.keystroke.key, rows.count, rows.at, keys.page());
            let meant = meant.or_else(|| keys.jump(event.keystroke.key_char.as_deref()?, &rows, cx));
            if let Some(key) = meant {
                cx.stop_propagation();
                keys.reveal();
                on_key(key, window, cx);
            }
        })
    }

    /// The same as [`Self::around`] for a list that is drawn from `rows`: what each one stands for, and its name. `here` is
    /// the selected one. While nothing is, the ring of the keyboard goes around the whole list.
    pub fn over<E: InteractiveElement, Row: Clone + PartialEq + 'static>(
        &self,
        list: E,
        rows: Vec<(Row, SharedString)>,
        here: Option<&Row>,
        on_key: impl Fn(ListKey<Row>, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> E {
        let at = here.and_then(|here| rows.iter().position(|(row, _)| row == here));
        let list = match at {
            None if !rows.is_empty() => {
                let rings = rings(&cx.style());
                list.focus_visible(move |this| this.shadow(rings))
            }
            _ => list,
        };
        let (count, rows): (_, Rc<[_]>) = (rows.len(), rows.into());
        let names = rows.clone();
        let known = Rows::new(count, at).named(move |row, _| names[row].1.clone());
        self.around(list, known, move |key, window, cx| {
            if let Some(key) = key.of(|at| rows.get(at).map(|(row, _)| row.clone())) {
                on_key(key, window, cx);
            }
        })
    }

    /// Goes around the whole page of a list whose rows are something to write in, such as chats. There, the keys are mostly
    /// in the text, and Alt with the arrow up or down goes to another row from everywhere.
    pub fn from_anywhere<E: InteractiveElement, Row: Clone + PartialEq + 'static>(
        &self,
        page: E,
        rows: Vec<Row>,
        here: Option<&Row>,
        select: impl Fn(Row, &mut Window, &mut App) + 'static,
    ) -> E {
        let at = here.and_then(|here| rows.iter().position(|row| row == here));
        let keys = self.clone();
        page.capture_key_down(move |event: &KeyDownEvent, window, cx| {
            let with = event.keystroke.modifiers;
            let is_step = matches!(event.keystroke.key.as_str(), "up" | "down");
            if !is_step || !with.alt || with.control || with.shift || with.platform {
                return;
            }
            let Some(ListKey::Select(to)) = meant(&event.keystroke.key, rows.len(), at, 1) else { return };
            cx.stop_propagation();
            if at != Some(to) {
                keys.reveal();
                select(rows[to].clone(), window, cx);
            }
        })
    }

    /// How many rows are in view at once, if all are like the selected one.
    fn page(&self) -> usize {
        ((self.scroll.bounds().size.height / self.spot.get().size.height.max(px(1.))) as usize).max(1)
    }

    fn jump(&self, letter: &str, rows: &Rows, cx: &App) -> Option<ListKey> {
        let name = rows.name.as_ref()?;
        if letter.chars().any(char::is_control) {
            return None;
        }
        let mut typed = self.typed.borrow_mut();
        let before = typed.take().filter(|(_, when)| when.elapsed() < PAUSE).map(|(word, _)| word).unwrap_or_default();
        let word = before + &letter.to_lowercase();
        let names = (0..rows.count).map(|row| name(row, cx).to_lowercase()).collect::<Vec<_>>();
        let found = begins(&names, &word, rows.at);
        *typed = Some((word, Instant::now()));
        found.map(ListKey::Select)
    }

    /// The arrow down leads from the field into the list, and so does Enter, because whoever searches wants the first one.
    /// A field that does something else then keeps the Enter to itself. Escape empties the field.
    pub fn field<E: InteractiveElement>(
        &self,
        field: E,
        rows: Rows,
        on_key: impl Fn(ListKey, &mut Window, &mut App) + 'static,
        clear: impl Fn(&mut Window, &mut App) + 'static,
    ) -> E {
        let (list, escape) = (self.clone(), self.clone());
        let into = Rc::new(move |window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            if rows.count > 0 {
                list.focus(window, cx);
                list.reveal();
                on_key(ListKey::Select(0), window, cx);
            }
        });
        let enter = into.clone();
        field
            .capture_action(move |_: &MoveDown, window, cx| into(window, cx))
            .on_action(move |_: &Enter, window, cx| enter(window, cx))
            .capture_action(move |_: &Escape, window, cx| {
                cx.stop_propagation();
                clear(window, cx);
                escape.focus(window, cx);
            })
    }

    /// The same as [`Self::field`] for a list that is drawn from `rows`, see [`Self::over`].
    pub fn field_over<E: InteractiveElement, Row: Clone + 'static>(
        &self,
        field: E,
        rows: Vec<(Row, SharedString)>,
        on_key: impl Fn(ListKey<Row>, &mut Window, &mut App) + 'static,
        clear: impl Fn(&mut Window, &mut App) + 'static,
    ) -> E {
        let known = Rows::new(rows.len(), None);
        let on_key = move |key: ListKey, window: &mut Window, cx: &mut App| {
            if let Some(key) = key.of(|at| rows.get(at).map(|(row, _)| row.clone())) {
                on_key(key, window, cx);
            }
        };
        self.field(field, known, on_key, clear)
    }

    /// Makes this one of the rows. The selected one looks like where somebody is in every other list. In the list that a
    /// window is about it is of the accent color, see [`main_row`](crate::main_row).
    pub fn row(&self, row: Stateful<Div>, is_selected: bool, cx: &App) -> Stateful<Div> {
        let row = marked(row, is_selected, cx).role(Role::ListItem).aria_selected(is_selected);
        if !is_selected {
            return row;
        }
        row.aria_active_descendant_of(&self.focus).child(self.mark(cx))
    }

    /// The same as a [`side_item_with`](crate::side_item_with) for something that can be selected.
    pub fn item_with(
        &self,
        id: impl Into<ElementId>,
        front: impl IntoElement,
        name: impl Into<SharedString>,
        count: Option<SharedString>,
        is_selected: bool,
        cx: &App,
    ) -> Stateful<Div> {
        self.row(item(id, front, name, count, is_selected, cx), is_selected, cx)
    }

    /// With an icon in front, and nothing to count.
    pub fn item(
        &self,
        id: impl Into<ElementId>,
        icon: Icon,
        name: impl Into<SharedString>,
        is_selected: bool,
        cx: &App,
    ) -> Stateful<Div> {
        self.item_with(id, side_icon(icon, cx), name, None, is_selected, cx)
    }

    /// Keeps the selected row in view. It takes on some of the accent color while the keys go to its list, so that of
    /// several lists people see which one they are in.
    fn mark(&self, cx: &App) -> impl IntoElement + use<> {
        let (is_new, scroll, spot) = (self.is_new.clone(), self.scroll.clone(), self.spot.clone());
        let (focus, style) = (self.focus.clone(), cx.style());
        canvas(
            move |bounds, window, _| {
                spot.set(bounds);
                if !is_new.take() {
                    return;
                }
                let by = way_to(bounds, scroll.bounds());
                if by != px(0.) {
                    let offset = scroll.offset();
                    let y = offset.y - by;
                    // Above the first rows there may be a heading, which nobody could get to with the keys.
                    let is_near_top = by < px(0.) && -y < bounds.size.height * 4.;
                    scroll.set_offset(point(offset.x, if is_near_top { px(0.) } else { y }));
                    window.request_animation_frame();
                }
            },
            move |bounds, (), window, _| {
                if focus.is_focused(window) && window.last_input_was_keyboard() {
                    let tint = style.colors.accent.opacity(0.18);
                    window.paint_quad(fill(bounds, tint).corner_radii(style.metrics.control_radius));
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

fn meant(key: &str, count: usize, at: Option<usize>, page: usize) -> Option<ListKey> {
    if key == "escape" {
        return Some(ListKey::Close);
    }
    let last = count.checked_sub(1)?;
    Some(match key {
        "down" => ListKey::Select(at.map_or(0, |at| (at + 1).min(last))),
        "up" => ListKey::Select(at.map_or(last, |at| at.saturating_sub(1))),
        "pagedown" => ListKey::Select((at.unwrap_or(0) + page).min(last)),
        "pageup" => ListKey::Select(at.unwrap_or(0).saturating_sub(page)),
        "home" => ListKey::Select(0),
        "end" => ListKey::Select(last),
        "enter" => ListKey::Open(at?),
        "f2" => ListKey::Rename(at?),
        "delete" => ListKey::Delete(at?),
        // What a Mac has on its keyboard.
        "backspace" if cfg!(target_os = "macos") => ListKey::Delete(at?),
        "left" => ListKey::Fold(at?),
        "right" => ListKey::Unfold(at?),
        _ => return None,
    })
}

/// The next row whose name begins with what somebody typed. The same letter again and again goes through all of them.
fn begins(names: &[String], typed: &str, at: Option<usize>) -> Option<usize> {
    let first = typed.chars().next()?;
    let is_same = typed.chars().all(|letter| letter == first);
    let wanted = if is_same { first.to_string() } else { typed.to_owned() };
    // While a word grows, the selected row may still be the one.
    let start = at.map_or(0, |at| at + usize::from(is_same));
    (0..names.len()).map(|step| (start + step) % names.len()).find(|row| names[*row].starts_with(&wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_stay_in_the_list() {
        let meant = |key, count, at| meant(key, count, at, 2);
        assert_eq!(meant("down", 3, None), Some(ListKey::Select(0)));
        assert_eq!(meant("down", 3, Some(2)), Some(ListKey::Select(2)));
        assert_eq!(meant("up", 3, None), Some(ListKey::Select(2)));
        assert_eq!(meant("up", 3, Some(0)), Some(ListKey::Select(0)));
        assert_eq!(meant("end", 3, Some(0)), Some(ListKey::Select(2)));
        assert_eq!(meant("pagedown", 9, Some(3)), Some(ListKey::Select(5)));
        assert_eq!(meant("pageup", 9, Some(1)), Some(ListKey::Select(0)));
        assert_eq!(meant("enter", 3, Some(1)), Some(ListKey::Open(1)));
        assert_eq!(meant("enter", 3, None), None);
        assert_eq!(meant("down", 0, None), None);
        assert_eq!(meant("escape", 0, None), Some(ListKey::Close));
        assert_eq!(meant("a", 3, Some(1)), None);
    }

    #[test]
    fn letters_lead_to_a_name() {
        let names = ["rose", "concert hall", "riverside pool", "rose's place"].map(String::from);
        assert_eq!(begins(&names, "r", None), Some(0));
        assert_eq!(begins(&names, "r", Some(0)), Some(2));
        assert_eq!(begins(&names, "rr", Some(3)), Some(0));
        assert_eq!(begins(&names, "ro", Some(2)), Some(3));
        assert_eq!(begins(&names, "ros", Some(3)), Some(3));
        assert_eq!(begins(&names, "x", Some(3)), None);
    }
}
