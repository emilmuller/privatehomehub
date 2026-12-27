//! One thing in a list of what was found.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, ElementId, FontWeight, HighlightStyle, Role, Stateful, div, px};
use hub_app::{Hit, Reference, seen_by, seen_by_icon};
use hub_client::protocol::search::Found;
use hub_files_ui::Shelf;
use hub_ui::{ActiveStyle, AppIcon, StyledText, high, region};
use hub_views::search::Line;
use jiff::ZonedDateTime;

/// Between photos.
pub const PICTURE_GAP: f32 = 7.;

const LINE: f32 = 38.;
/// With the words around what was found.
const HIGH_LINE: f32 = 54.;

/// Draws one of them. Whoever shows the list says what a click does.
pub fn line(id: impl Into<ElementId>, hit: &Hit, is_chosen: bool, shelf: &Shelf, cx: &mut App) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let light = HighlightStyle { color: Some(c.text), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let text = (!hit.text.is_empty()).then(|| {
        let marks = hit.marks.iter().map(|range| (range.clone(), light));
        let text = gpui_kit::StyledText::new(hit.text.clone()).with_highlights(marks);
        div().truncate().text_caption(&style).text_color(c.text_secondary).child(text)
    });
    let picture = match hit.picture {
        Some(picture) => shelf.square(picture, px(28.), hit.icon, cx),
        None if hit.is_place => AppIcon::new(hit.icon, px(24.)).into_any_element(),
        None => {
            let color = if hit.is_accent { c.accent_text } else { c.text_secondary };
            hit.icon.size(px(16.)).text_color(color).into_any_element()
        }
    };
    div()
        .id(id)
        .role(Role::ListItem)
        .aria_label(hit.title.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .h(high(if hit.text.is_empty() { LINE } else { HIGH_LINE }))
        .px(px(12.))
        .rounded(style.metrics.control_radius)
        .when(is_chosen, |this| this.bg(c.selected))
        .child(div().flex_none().flex().justify_center().w(px(28.)).child(picture))
        .child(
            div().flex_1().min_w_0().child(div().truncate().text_body(&style).child(hit.title.clone())).children(text),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .text_caption(&style)
                .text_color(c.text_tertiary)
                .children(hit.seen_by.map(|audience| {
                    let sign = seen_by_icon(audience).size(px(13.)).flex_none();
                    let words = format!("Visible to: {}", seen_by(audience, cx));
                    div().id("seen-by").role(Role::Image).aria_label(words).child(sign)
                }))
                .child(div().max_w(px(240.)).truncate().child(hit.note.clone())),
        )
}

/// Photos next to each other, for whoever remembers what one looks like and not what it's called. Under them stands what
/// is known about the one that is chosen.
pub fn picture_line(pictures: Vec<Stateful<Div>>) -> Div {
    div().flex().flex_none().gap(px(PICTURE_GAP)).px(px(6.)).pb(px(PICTURE_GAP)).children(pictures)
}

/// One of them, `side` wide and high.
pub fn picture(
    id: impl Into<ElementId>,
    hit: &Hit,
    side: f32,
    is_chosen: bool,
    shelf: &Shelf,
    cx: &mut App,
) -> Option<Stateful<Div>> {
    let c = cx.style().colors.clone();
    let square = shelf.tile(hit.picture?, px(side), px(10.), hit.icon, cx);
    // The ring is around the photo and covers nothing of it.
    let ring = div().absolute().inset(px(-3.)).rounded(px(13.)).border_2().border_color(c.accent);
    Some(
        div()
            .id(id)
            .role(Role::ListItem)
            .aria_label(format!("{}, {}", hit.title, hit.note))
            .relative()
            .flex_none()
            .rounded(px(10.))
            .bg(c.subtle_hover)
            .cursor_pointer()
            .child(square)
            .when(is_chosen, |this| this.child(ring)),
    )
}

/// What stands under photos about one of them.
pub fn about_picture(hit: &Hit, cx: &App) -> Div {
    let style = cx.style();
    let words = [&hit.text, &hit.note].into_iter().filter(|words| !words.is_empty());
    let words = words.map(|words| words.to_string()).collect::<Vec<_>>().join(" · ");
    div().flex_none().px(px(12.)).pb(px(4.)).truncate().text_caption(&style).child(words)
}

/// Something that the hub found, with where it is and the words around it.
pub fn hit(found: &Found, cx: &App) -> Hit {
    let thing = Reference::from(found);
    if let Some(shown) = thing.shown(cx) {
        return Hit { seen_by: Some(thing.audience), ..shown };
    }
    let found = Line::of(found, &ZonedDateTime::now(), region());
    let way = thing.way(cx);
    let mut hit = Hit::new(thing.icon(), found.title, found.note, move |window, cx| {
        if let Some(way) = &way {
            way(window, cx);
        }
    });
    (hit.seen_by, hit.picture) = (Some(thing.audience), found.picture);
    (hit.text, hit.marks) = (found.text.into(), found.marks);
    hit
}
