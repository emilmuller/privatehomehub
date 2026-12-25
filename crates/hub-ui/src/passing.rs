use gpui_kit::prelude::*;
use gpui_kit::{AnimationExt, AnyElement, App, ElementId, Pixels, SharedString, SpringAnimation, deferred, div, px};

use crate::{
    ActiveStyle, Button, StyledText,
    motion::{GLIDE, Rise},
};

/// Something that just happened, with one thing to do about it, so far above the bottom of a `relative()` box. Whoever
/// shows it takes it away after some seconds. `id` is new for everything that happens.
pub fn passing(
    id: impl Into<ElementId>,
    words: SharedString,
    action: Option<Button>,
    above: Pixels,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let id = id.into();
    let place = ElementId::from((id.clone(), "above"));
    let line = div().absolute().left_0().right_0().px(px(12.)).flex().justify_center().child(
        div()
            .occlude()
            .flex()
            .items_center()
            .gap(px(14.))
            .min_h(px(44.))
            .max_w(px(480.))
            .min_w_0()
            .pl(px(18.))
            .pr(px(if action.is_some() { 7. } else { 18. }))
            .py(px(7.))
            .rounded(style.metrics.card_radius)
            .bg(c.flyout)
            .border_1()
            .border_color(c.flyout_border)
            .shadow_lg()
            .text_body(&style)
            .child(div().min_w_0().truncate().child(words))
            .children(action.map(|action| div().flex_none().child(action)))
            .rise(id, 0),
    );
    // It makes room for what opens below it.
    let glide = SpringAnimation::new(GLIDE).to(above);
    let line = line.with_spring(place, glide, |this, above| this.bottom(above));
    // A photo that fills the window is deferred, too.
    deferred(line).with_priority(2).into_any_element()
}
