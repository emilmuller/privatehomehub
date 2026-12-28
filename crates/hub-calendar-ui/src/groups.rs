//! The calendars in the groups that people see them in: by who sees them, then the combined ones and those of other homes.

use std::collections::BTreeMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, SharedString, div, px};
use hub_app::{OtherHomes, audiences, named_group, seen_by_picture, seen_by_whom};
use hub_client::protocol::{
    Circle,
    calendar::{Calendar, CalendarContent},
};
use hub_ui::{Icon, Style, StyledText};
use uuid::Uuid;

pub struct Group<'a> {
    pub name: SharedString,
    sign: AnyElement,
    /// The one that sees them, for its menu.
    pub circle: Option<Circle>,
    pub calendars: Vec<&'a Calendar>,
}

impl Group<'_> {
    pub fn heading(self, style: &Style) -> impl IntoElement + use<> {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_caption(style)
            .child(self.sign)
            .child(div().flex_1().min_w_0().truncate().child(self.name))
    }
}

/// Only those with a calendar.
pub fn in_groups<'a>(calendars: &'a [Calendar], cx: &App) -> Vec<Group<'a>> {
    let sign = |icon: Icon| icon.size(px(14.)).flex_none().into_any_element();
    let (mut combined, mut own) = (Vec::new(), Vec::new());
    let mut theirs: BTreeMap<(SharedString, Uuid), Vec<&Calendar>> = BTreeMap::new();
    for calendar in calendars {
        match calendar.details.content {
            CalendarContent::Combined { .. } => combined.push(calendar),
            CalendarContent::Shared { home, .. } => {
                theirs.entry((OtherHomes::name(home, cx), home)).or_default().push(calendar);
            }
            _ => own.push(calendar),
        }
    }
    let own = audiences(cx).into_iter().map(|audience| Group {
        name: seen_by_whom(audience, cx),
        sign: seen_by_picture(audience, px(14.), cx),
        circle: named_group(audience, cx).cloned(),
        calendars: own.iter().filter(|calendar| calendar.audience == audience).copied().collect(),
    });
    let mut groups: Vec<Group> = own.collect();
    groups.push(Group { name: "Combined".into(), sign: sign(Icon::Eye), circle: None, calendars: combined });
    groups.extend(theirs.into_iter().map(|((name, _), calendars)| Group {
        name,
        sign: sign(Icon::Named("homes")),
        circle: None,
        calendars,
    }));
    groups.retain(|group| !group.calendars.is_empty());
    groups
}
