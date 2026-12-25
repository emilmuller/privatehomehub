//! Picking people by their faces.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, SharedString, Window, div, px};
use hub_client::protocol::Person;
use hub_ui::{ActiveStyle, Avatar, StyledText, high};
use uuid::Uuid;

/// Everybody at home as a row of names. A click tells whom somebody picked or no longer wants.
pub fn who(
    label: impl Into<SharedString>,
    people: &[Person],
    picked: &[Uuid],
    on_pick: impl Fn(&Uuid, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let ids: Vec<Uuid> = people.iter().map(|person| person.id).collect();
    let people = people.iter().map(|person| (Some(person.id), person.name.as_str(), picked.contains(&person.id)));
    names(label, people, move |index, window, cx| on_pick(&ids[index], window, cx), cx)
}

/// The same for whoever there is to choose from: who it is, the name, and whether they are picked. A click tells which
/// one it was.
pub fn names<'a>(
    label: impl Into<SharedString>,
    people: impl Iterator<Item = (Option<Uuid>, &'a str, bool)>,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let on_pick = Rc::new(on_pick);
    let chips = people.enumerate().map(|(index, (person, name, picked))| {
        let on_pick = on_pick.clone();
        div()
            .id(("person", index))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(high(32.))
            .pl(px(4.))
            .pr(px(12.))
            .rounded_full()
            .border_1()
            .border_color(if picked { c.accent } else { c.control_border })
            .when(picked, |this| this.bg(c.selected))
            .hover(|this| this.bg(c.subtle_hover))
            .text_body(&style)
            .on_click(move |_, window, cx| on_pick(index, window, cx))
            .child(Avatar::new(name.to_owned()).of(person).size(px(24.)))
            .child(name.split_whitespace().next().unwrap_or_default().to_owned())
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
