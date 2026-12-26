//! The groups at home that whoever is signed in belongs to: who is in each of them, a way to make another one, and those
//! that somebody has deleted.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, ElementId, SharedString, Window, div, px};
use hub_app::{
    Account, Circles, HomePeople, add_group, did_not_work, group_deeds, group_face, online, seen_by_members, words::ago,
};
use hub_client::protocol::{Audience, Circle, DeletedCircle, KEEP_DELETED_CIRCLES};
use hub_ui::{ActiveStyle, Button, CARD_EDGE, Card, Icon, RightClickMenu, StyledText, Tile, heading, smooth};
use jiff::Timestamp;

use super::first_name;

/// `open` shows one of them.
pub fn draw(
    columns: u16,
    deleted: &[DeletedCircle],
    open: impl Fn(&Circle, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let quiet = |words: SharedString| div().text_caption(&style).text_color(style.colors.text_secondary).child(words);
    let words =
        "Each group has its own chat, files, photos and calendars. The others at home can't see that it exists.";
    let add = Button::new("add-group", "New group").icon(Icon::Add).on_click(|_, window, cx| add_group(window, cx));
    let head = div().flex().items_end().gap(px(16.)).child(heading("Groups", words, cx).flex_1().min_w_0()).child(add);
    let cards: Vec<_> = Circles::groups(cx).map(|group| card(group, open.clone(), cx)).collect();
    let cards = (!cards.is_empty()).then(|| div().grid().grid_cols(columns).gap(px(12.)).children(cards));
    let deleted: Vec<_> = deleted.iter().map(|group| gone(group, cx)).collect();
    let deleted = (!deleted.is_empty()).then(|| {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .pt(px(14.))
            .px(CARD_EDGE)
            .child(quiet("Deleted groups".into()))
            .children(deleted)
    });
    div()
        .flex()
        .flex_col()
        .child(head)
        .child(smooth("groups").in_gap(px(0.)).children(cards.map(|cards| div().pt(px(10.)).child(cards))))
        .child(smooth("deleted-groups").in_gap(px(0.)).children(deleted))
        .into_any_element()
}

fn card(group: &Circle, open: impl Fn(&Circle, &mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let style = cx.style();
    let name = SharedString::from(group.name.clone().unwrap_or_default());
    let members = seen_by_members(Audience::Circle(group.id), cx);
    let face = group_face(group, px(48.), cx);
    let (shown, asked) = (group.clone(), group.clone());
    let tile = Tile::new("open", format!("Open {name}"), move |_: &ClickEvent, window, cx| open(&shown, window, cx));
    let words = div()
        .flex_1()
        .min_w_0()
        .child(div().text_subtitle(&style).truncate().child(name))
        .child(div().text_caption(&style).text_color(style.colors.text_secondary).truncate().children(members));
    // As far from the side as from above.
    let line = div().px(px(3.)).flex().items_center().gap(px(14.)).child(face).child(words);
    let content = div()
        .id(ElementId::Uuid(group.id))
        .right_click_menu(move |_, _| group_deeds(&asked, false))
        .child(tile.whole().child(line));
    Card::new().flush().child(content).into_any_element()
}

/// One that somebody has deleted, with the way back.
fn gone(group: &DeletedCircle, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let DeletedCircle { circle, deleted, by } = group;
    let id = circle.id;
    let me = cx.global::<Account>().me.person.id;
    let who = match HomePeople::name(*by, cx) {
        _ if *by == me => "you".to_owned(),
        Some(name) => first_name(name).to_owned(),
        None => "someone".to_owned(),
    };
    let left = KEEP_DELETED_CIRCLES.as_hours() / 24 - (Timestamp::now().as_second() - deleted.as_second()) / 86_400;
    let left = match left {
        ..=1 => "Its content is deleted within a day.".to_owned(),
        days => format!("Its content is kept for {days} more days."),
    };
    let words = format!("Deleted by {who} {}. {left}", ago(*deleted));
    let restore = Button::new("restore", "Restore").icon(Icon::Undo).on_click(move |_, _, cx| {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.restore_circle(id).await });
        cx.spawn(async move |cx| {
            let answer = answer.await;
            cx.update(|cx| match answer {
                Ok(group) => Circles::learn(group, cx),
                Err(error) => did_not_work("Couldn't restore the group.", &error, cx),
            });
        })
        .detach();
    });
    div()
        .id(ElementId::Uuid(id))
        .flex()
        .items_center()
        .gap(px(14.))
        .child(Icon::Named("group").size(px(20.)).text_color(c.text_tertiary))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_body(&style).truncate().child(circle.name.clone().unwrap_or_default()))
                .child(div().text_caption(&style).text_color(c.text_secondary).child(words)),
        )
        .child(restore)
}
