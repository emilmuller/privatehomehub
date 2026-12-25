use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::component::input::{Escape, MoveDown};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Div, ElementId, FocusHandle, KeyDownEvent, Pixels, Role, ScrollHandle, SharedString, Stateful, Window, canvas,
    point, px,
};

use crate::{
    ActiveStyle, Icon,
    frame::{item, marked},
    in_view::way_to,
    wide,
};

/// What somebody wants from a list with the keyboard. Rows are counted from 0. A page leaves out what it has nothing for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKey {
    /// Selects this row, and shows beside the list what it is about.
    Select(usize),
    /// Enter on the selected row. It opens in a window of its own, or else the keyboard goes to what is beside the list.
    Open(usize),
    /// F2.
    Rename(usize),
    /// Delete.
    Delete(usize),
    /// Escape. The first one closes what the row shows, and the next one selects nothing.
    Close,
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
/// the first letters of its name. Enter opens it, and Escape closes it again. The list itself stays as it is all the
/// while. Which row is selected is for the page to know, and [`to_go_to`](crate::to_go_to) marks it.
///
/// Put [`Self::around`] around the page or only the list, [`Self::field`] around a field that searches it, and
/// [`Self::row`] or [`Self::item`] make the rows. The whole list is one stop for the Tab key.
///
/// A right click is not a selection: its menu is about the row under the pointer, and what is beside the list stays.
#[derive(Clone)]
pub struct ListKeys {
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The selected row is another one, and may be out of view.
    is_new: Rc<Cell<bool>>,
    /// How high the selected row is.
    height: Rc<Cell<Pixels>>,
    typed: Rc<RefCell<Typed>>,
}

impl ListKeys {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true).tab_index(0),
            scroll: ScrollHandle::new(),
            is_new: Rc::default(),
            height: Rc::new(Cell::new(px(30.))),
            typed: Rc::default(),
        }
    }

    /// For `track_scroll` of what the rows are in.
    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// From now on the keys go to the list, such as after a click in it.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// Scrolls to the selected row when it is drawn next.
    pub fn reveal(&self) {
        self.is_new.set(true);
    }

    pub fn around<E: InteractiveElement>(
        &self,
        list: E,
        rows: Rows,
        on_key: impl Fn(ListKey, &mut Window, &mut App) + 'static,
    ) -> E {
        let keys = self.clone();
        list.track_focus(&self.focus).on_key_down(move |event: &KeyDownEvent, window, cx| {
            let with = event.keystroke.modifiers;
            // A field or a button in the list has the keys for itself.
            if !keys.focus.is_focused(window) || with.control || with.alt || with.platform {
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

    /// How many rows are in view at once, if all are like the selected one.
    fn page(&self) -> usize {
        ((self.scroll.bounds().size.height / self.height.get().max(px(1.))) as usize).max(1)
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

    /// The arrow down leads from the field into the list, and Escape empties the field.
    pub fn field<E: InteractiveElement>(
        &self,
        field: E,
        rows: Rows,
        on_key: impl Fn(ListKey, &mut Window, &mut App) + 'static,
        clear: impl Fn(&mut Window, &mut App) + 'static,
    ) -> E {
        let (down, escape) = (self.clone(), self.clone());
        field
            .capture_action(move |_: &MoveDown, window, cx| {
                cx.stop_propagation();
                if rows.count > 0 {
                    down.focus(window, cx);
                    down.reveal();
                    on_key(ListKey::Select(0), window, cx);
                }
            })
            .capture_action(move |_: &Escape, window, cx| {
                cx.stop_propagation();
                clear(window, cx);
                escape.focus(window, cx);
            })
    }

    /// Makes this one of the rows. The selected one looks like where somebody is in every other list.
    pub fn row(&self, row: Stateful<Div>, is_selected: bool, cx: &App) -> Stateful<Div> {
        let row = marked(row, is_selected, cx).role(Role::ListItem).aria_selected(is_selected);
        if is_selected { row.child(self.mark()) } else { row }
    }

    /// The same as a [`side_item`](crate::side_item) for something that can be selected.
    pub fn item(
        &self,
        id: impl Into<ElementId>,
        icon: Icon,
        name: impl Into<SharedString>,
        is_selected: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let c = &cx.style().colors;
        let color = if is_selected { c.accent_text } else { c.text_secondary };
        let icon = icon.size(wide(16.)).flex_none().text_color(color);
        self.row(item(id, icon, name, None, is_selected, cx), is_selected, cx)
    }

    /// Keeps the selected row in view.
    fn mark(&self) -> impl IntoElement + use<> {
        let (is_new, scroll, height) = (self.is_new.clone(), self.scroll.clone(), self.height.clone());
        canvas(
            move |bounds, window, _| {
                height.set(bounds.size.height);
                if !is_new.take() {
                    return;
                }
                let by = way_to(bounds, scroll.bounds());
                if by != px(0.) {
                    let offset = scroll.offset();
                    scroll.set_offset(point(offset.x, offset.y - by));
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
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
