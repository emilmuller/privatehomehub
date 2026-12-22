use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, SharedString, Window, div, px};
use hub_client::protocol::calendar::SpecialDay;
use hub_ui::{ActiveStyle, Icon, StyledText};

type OnPick = Rc<dyn Fn(&SpecialDay, &mut Window, &mut App)>;

/// The catalogue of feasts, moon phases and other days that move around, as a list to pick from.
pub fn list(
    days: &[SpecialDay],
    search: &str,
    picked: impl Fn(&SpecialDay) -> bool,
    on_pick: impl Fn(&SpecialDay, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let on_pick: OnPick = Rc::new(on_pick);
    let wanted = search.trim().to_lowercase();
    let fits = |day: &&SpecialDay| {
        wanted.is_empty()
            || [&day.name, &day.tradition, &day.about].iter().any(|text| text.to_lowercase().contains(&wanted))
    };
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut tradition = None;
    // Days that are called that, and after them the ones that have to do with it.
    let mut found: Vec<_> = days.iter().filter(fits).collect();
    found.sort_by_key(|day| !wanted.is_empty() && !day.name.to_lowercase().contains(&wanted));
    for day in found {
        if tradition != Some(&day.tradition) {
            tradition = Some(&day.tradition);
            rows.push(
                div()
                    .px(px(10.))
                    .pt(px(if rows.is_empty() { 2. } else { 14. }))
                    .pb(px(4.))
                    .text_caption(&style)
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(day.tradition.clone())
                    .into_any_element(),
            );
        }
        let (on_pick, clicked, picked) = (on_pick.clone(), day.clone(), picked(day));
        let next = day.next.first().map(|next| next.strftime("%-d %b %Y").to_string()).unwrap_or_default();
        let about = if day.approximate { format!("{} Can be a day off.", day.about) } else { day.about.clone() };
        rows.push(
            div()
                .id(SharedString::from(day.id.clone()))
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(10.))
                .py(px(7.))
                .rounded(style.metrics.control_radius)
                .when(picked, |this| this.bg(c.accent.opacity(0.14)))
                .hover(|this| this.bg(c.subtle_hover))
                .cursor_pointer()
                .on_click(move |_, window, cx| on_pick(&clicked, window, cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_body(&style).child(day.name.clone()))
                        .child(div().text_caption(&style).truncate().child(about)),
                )
                .child(div().flex_none().text_caption(&style).child(next))
                .when(picked, |this| this.child(Icon::Check.size(px(14.)).text_color(c.accent_text)))
                .into_any_element(),
        );
    }
    if rows.is_empty() {
        rows.push(
            div()
                .p(px(24.))
                .text_center()
                .text_body(&style)
                .text_color(c.text_secondary)
                .child("No such day in the catalogue. Try another name for it.")
                .into_any_element(),
        );
    }
    div()
        .id("special-days")
        .h(px(320.))
        .overflow_y_scroll()
        .p(px(4.))
        .rounded(style.metrics.control_radius)
        .border_1()
        .border_color(c.control_border)
        .children(rows)
        .into_any_element()
}
