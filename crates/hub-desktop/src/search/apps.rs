//! The apps as the search shows them before somebody types: large icons in the order that somebody gave them.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, Pixels, Role, SharedString, Stateful, Window, div, px};
use hub_pages_ui::dock::{self, Entry, choices};
use hub_ui::{ActiveStyle, AppIcon, Backdrop, Icon, RightClickMenu, StyledText, high, icon_badge, shade_behind};

use super::{APPS, BESIDE, Finder, WIDTH};
use crate::desk::{self, HOME};

const PLATE: Pixels = px(44.);
/// Above the icon and below the name.
const AROUND: Pixels = px(12.);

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

/// How wide each of them is.
pub(super) fn column() -> Pixels {
    ((WIDTH - px(BESIDE * 2.)) / APPS as f32).floor()
}

/// How many of the columns something so wide takes, so that whatever stands below the apps lines up with them.
pub(super) fn columns(width: Pixels) -> usize {
    (width / column()).ceil() as usize
}

/// Whether all of these are in one line then.
pub(super) fn fit(widths: &[Pixels]) -> bool {
    widths.iter().map(|width| columns(*width)).sum::<usize>() <= APPS
}

/// `leave` makes room for what somebody chooses from the menu of the app. The `backdrop` is the picture that it lies on, if
/// there is one.
pub(super) fn tile(
    entry: &Entry,
    is_chosen: bool,
    backdrop: Option<&Entity<Backdrop>>,
    leave: fn(&mut Window, &mut App),
    cx: &mut Context<Finder>,
) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let label = match entry.waiting {
        0 => entry.name.clone(),
        count => format!("{}, {count} new", entry.name).into(),
    };
    let (key, about) = (entry.key.clone(), entry.about.clone());
    let badge = (entry.waiting > 0)
        .then(|| div().absolute().top(px(-6.)).left(PLATE - px(13.)).child(icon_badge(entry.waiting, &style)));
    div()
        .id(SharedString::from(format!("app-{key}")))
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .flex_col()
        .items_center()
        .gap(px(7.))
        .w(column())
        .h(PLATE + AROUND * 2. + px(7.) + high(16.))
        .pt(AROUND)
        .px(px(4.))
        .rounded(style.metrics.control_radius)
        .when(is_chosen, |this| this.bg(c.selected))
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
        .child(div().relative().child(AppIcon::new(entry.icon, PLATE)).children(badge))
        .child(
            div()
                .relative()
                .max_w_full()
                .px(px(4.))
                .children(backdrop.map(shade_behind))
                .child(div().relative().truncate().text_caption(&style).text_color(c.text).child(entry.name.clone())),
        )
}
