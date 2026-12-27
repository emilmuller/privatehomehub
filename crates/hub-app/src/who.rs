//! Picking people by their faces.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Role, SharedString, Toggled, Window, div, px};
use hub_client::protocol::Person;
use hub_ui::{ActiveStyle, Avatar, LEAST_FACE, Labeled, Reachable, StyledText, high};
use uuid::Uuid;

/// Everybody at home as a row of names. A click tells whom somebody picked or no longer wants.
pub fn who(
    label: impl Into<SharedString>,
    people: &[Person],
    picked: &[Uuid],
    on_pick: impl Fn(&Uuid, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Labeled {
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
) -> Labeled {
    let style = cx.style();
    let c = &style.colors;
    let on_pick = Rc::new(on_pick);
    let chips = people.enumerate().map(|(index, (person, name, picked))| {
        let on_pick = on_pick.clone();
        div()
            .id(("person", index))
            .flex()
            .items_center()
            .role(Role::CheckBox)
            .aria_label(name.to_owned())
            .aria_toggled(if picked { Toggled::True } else { Toggled::False })
            .gap(px(7.))
            .h(high(36.))
            .pl(px(4.))
            .pr(px(12.))
            .rounded_full()
            .text_body(&style)
            .map(|this| match picked {
                true => this.bg(c.accent_ground).text_color(c.on_accent).active(|this| this.opacity(0.85)),
                false => {
                    this.bg(c.control).hover(|this| this.bg(c.control_hover)).active(|this| this.bg(c.control_pressed))
                }
            })
            .reachable(cx)
            .on_click(move |_, window, cx| on_pick(index, window, cx))
            .child(Avatar::new(name.to_owned()).of(person).size(LEAST_FACE))
            .child(name.split_whitespace().next().unwrap_or_default().to_owned())
    });
    let chips = div().flex().flex_wrap().gap(px(8.)).children(chips.collect::<Vec<_>>());
    Labeled::new(label, chips).wide()
}
