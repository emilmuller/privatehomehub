//! Picking people by their faces.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, SharedString, Window, div, px};
use hub_client::protocol::Person;
use hub_ui::{ActiveStyle, Avatar, StyledText};
use uuid::Uuid;

/// Everybody at home as a row of names. A click tells whom somebody picked or no longer wants.
pub fn who(
    label: impl Into<SharedString>,
    people: &[Person],
    picked: &[Uuid],
    on_pick: impl Fn(&Uuid, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let on_pick = Rc::new(on_pick);
    let chips = people.iter().map(|person| {
        let (id, picked, on_pick) = (person.id, picked.contains(&person.id), on_pick.clone());
        div()
            .id(SharedString::from(format!("person-{id}")))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .pl(px(4.))
            .pr(px(12.))
            .rounded_full()
            .border_1()
            .border_color(if picked { c.accent } else { c.control_border })
            .when(picked, |this| this.bg(c.selected))
            .hover(|this| this.bg(c.subtle_hover))
            .cursor_pointer()
            .text_body(&style)
            .on_click(move |_, window, cx| on_pick(&id, window, cx))
            .child(Avatar::new(person.name.clone()).of(id).size(px(24.)))
            .child(person.name.split_whitespace().next().unwrap_or_default().to_owned())
    });
    let chips: Vec<_> = chips.collect();
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().text_label(&style).child(label.into()))
        .child(div().flex().flex_wrap().gap(px(8.)).children(chips))
        .into_any_element()
}
