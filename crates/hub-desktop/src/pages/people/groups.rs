//! The groups at home that whoever is signed in belongs to: who is in each of them, and a way to make another one.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ElementId, SharedString, div, px};
use hub_app::{Account, Circles, HomePeople, add_group, edit_group, seen_by_icon};
use hub_client::protocol::{Audience, Circle};
use hub_ui::{ActiveStyle, Avatar, Button, Card, Icon, StyledText, Tile, smooth};

/// This many faces, and a number for the others.
const FACES: usize = 4;

/// `None` as long as there is nobody to leave out.
pub fn draw(columns: u16, cx: &App) -> Option<AnyElement> {
    let style = cx.style();
    if HomePeople::with_account(cx).len() < 3 {
        return None;
    }
    let groups: Vec<_> = Circles::all(cx).iter().filter(|circle| circle.name.is_some()).collect();
    let words = match groups.is_empty() {
        true => "Share calendars, files, photos and notes with only some of the people at home.",
        false => "Only the people in a group can see it and what is shared with it.",
    };
    let add = Button::new("add-group", "New group").icon(Icon::Add).on_click(|_, window, cx| add_group(window, cx));
    let heading = div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).child("Groups"))
                .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(words)),
        )
        .child(add);
    let cards: Vec<_> = groups.into_iter().map(|group| card(group, cx)).collect();
    let cards = (!cards.is_empty()).then(|| div().grid().grid_cols(columns).gap(px(12.)).children(cards));
    Some(
        div()
            .flex()
            .flex_col()
            .child(heading)
            .child(smooth("groups").in_gap(px(0.)).children(cards.map(|cards| div().pt(px(10.)).child(cards))))
            .into_any_element(),
    )
}

fn card(group: &Circle, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let home = HomePeople::with_account(cx);
    let me = cx.global::<Account>().me.person.id;
    let name = SharedString::from(group.name.clone().unwrap_or_default());
    let people = Circle { name: None, ..group.clone() }.label(me, home);
    let faces = home.iter().filter(|(id, _)| group.people.contains(id)).take(FACES);
    let faces = faces.enumerate().map(|(index, (id, name))| {
        // Each lies a little over the one before.
        let face = Avatar::new(name.clone()).of(*id).size(px(30.));
        div()
            .flex_none()
            .when(index > 0, |this| this.ml(px(-10.)))
            .p(px(2.))
            .rounded_full()
            .bg(style.colors.card)
            .child(face)
    });
    let edited = group.clone();
    let tile = Tile::new("edit", format!("Edit group {name}"), move |_, window, cx| {
        edit_group(edited.clone(), window, cx);
    });
    let of = seen_by_icon(Audience::Circle(group.id)).size(px(16.)).text_color(style.colors.text_tertiary);
    let words = div()
        .flex_1()
        .min_w_0()
        .child(div().text_strong(&style).truncate().child(name))
        .child(div().text_caption(&style).text_color(style.colors.text_secondary).truncate().child(people));
    let line = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(div().flex().flex_none().children(faces.collect::<Vec<_>>()))
        .child(words)
        .child(of);
    Card::new().flush().child(div().id(ElementId::Uuid(group.id)).p(px(6.)).child(tile.child(line)))
}
