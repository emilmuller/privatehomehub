//! The apps as the search shows them before somebody types: large icons in the order that somebody gave them.

use std::ops::Range;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Pixels, Role, SharedString, Stateful, Window, div, px};
use hub_pages_ui::dock::{self, Entry, choices};
use hub_ui::{ActiveStyle, AppIcon, Icon, RightClickMenu, StyledText, high, icon_badge, wide};

use super::Finder;
use crate::desk::{self, HOME};

/// Above the icon and below the name.
const AROUND: Pixels = px(10.);
/// Between the icon and the name.
const ABOVE_NAME: Pixels = px(8.);

/// Home, where there is one, and then everything that is on its bar.
pub(super) fn all(cx: &mut App) -> Vec<Entry> {
    let home = desk::has_home(cx).then(|| Entry {
        key: HOME.into(),
        name: "Home".into(),
        about: "Your day at a glance".into(),
        icon: Icon::Home,
        waiting: 0,
        create: None,
        is_whole: false,
        is_open: false,
    });
    home.into_iter().chain(dock::all(cx)).collect()
}

/// How they stand: in as few rows as there is room for, and all of the rows as full as they can be. So there is no row with
/// only one or two in it, however many there are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Grid {
    pub columns: usize,
    rows: usize,
    column: Pixels,
    icon: Pixels,
}

impl Grid {
    /// For so many of them next to each other in this `room`, with icons that are this large.
    pub fn of(count: usize, room: Pixels, icon: Pixels) -> Self {
        /// More of them in a row are hard to look through, and farther apart they don't belong together.
        const MOST: usize = 7;
        const WIDEST: f32 = 124.;
        let most = ((room / wide(84.)) as usize).clamp(1, MOST);
        let rows = count.div_ceil(most).max(1);
        let columns = count.div_ceil(rows).max(1);
        Self { columns, rows, column: (room / columns as f32).min(wide(WIDEST)).floor(), icon }
    }

    /// How high one of them is.
    fn row(self) -> Pixels {
        AROUND * 2. + self.icon + ABOVE_NAME + high(16.)
    }

    pub fn width(self) -> Pixels {
        self.column * self.columns as f32
    }

    pub fn height(self) -> Pixels {
        self.row() * self.rows as f32
    }

    /// Where the names are, from the top of the first row.
    pub fn names(self) -> impl Iterator<Item = Range<Pixels>> {
        let top = AROUND + self.icon + ABOVE_NAME;
        (0..self.rows).map(move |row| self.row() * row as f32 + top).map(|top| top..top + high(16.))
    }
}

/// `leave` makes room for what somebody chooses from the menu of the app.
pub(super) fn tile(
    entry: &Entry,
    grid: Grid,
    is_chosen: bool,
    leave: fn(&mut Window, &mut App),
    cx: &mut Context<Finder>,
) -> Stateful<gpui_kit::Div> {
    let style = cx.style();
    let c = &style.colors;
    let label = match entry.waiting {
        0 => entry.name.clone(),
        count => format!("{}, {count} new", entry.name).into(),
    };
    let (key, about) = (entry.key.clone(), entry.about.clone());
    let badge = (entry.waiting > 0)
        .then(|| div().absolute().top(px(-6.)).left(grid.icon - px(13.)).child(icon_badge(entry.waiting, &style)));
    // As round as the icon is, with the room around that.
    let light = is_chosen.then(|| div().absolute().inset_0().mx(px(4.)).rounded(px(20.)).bg(c.selected));
    div()
        .id(SharedString::from(format!("app-{key}")))
        .role(Role::Button)
        .aria_label(label)
        .relative()
        .flex()
        .flex_none()
        .flex_col()
        .items_center()
        .gap(ABOVE_NAME)
        .w(grid.column)
        .h(grid.row())
        .pt(AROUND)
        .px(px(8.))
        .when(!about.is_empty(), |this| this.tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx)))
        .when(entry.key != HOME, |this| {
            this.right_click_menu(move |_, cx| {
                let (options, choices) = choices(&key, cx);
                (options, move |index: usize, window: &mut Window, cx: &mut App| {
                    if choices[index].leads_away() {
                        leave(window, cx);
                    }
                    choices[index].take(cx);
                })
            })
        })
        .children(light)
        .child(div().relative().child(AppIcon::new(entry.icon, grid.icon)).children(badge))
        .child(
            div().relative().max_w_full().truncate().text_caption(&style).text_color(c.text).child(entry.name.clone()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_row_of_apps_is_left_with_a_few() {
        let grid = |count| Grid::of(count, px(720.), px(52.));
        let shapes = [0, 3, 7, 8, 13, 14, 15, 20, 22].map(|count| (grid(count).rows, grid(count).columns));
        assert_eq!(shapes, [(1, 1), (1, 3), (1, 7), (2, 4), (2, 7), (2, 7), (3, 5), (3, 7), (4, 6)]);
    }
}
