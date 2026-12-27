use gpui_kit::prelude::*;
use gpui_kit::{AnimationExt, AnyElement, App, ElementId, Pixels, SharedString, SpringAnimation, div, px};

use crate::{
    ActiveStyle, Button, StyledText,
    glass::{OnGlass, glass},
    in_front::foremost,
    motion::{Appears, USUAL_SPRING},
};

/// Something that just happened, with one thing to do about it, so far above the bottom of a `relative()` box. Whoever
/// shows it leaves it out after some seconds, or when somebody did what it offers, and it fades by itself. `id` is new for
/// everything that happens.
pub fn passing(
    id: impl Into<ElementId>,
    words: SharedString,
    action: Option<Button>,
    above: Pixels,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let id = id.into();
    let place = ElementId::from((id.clone(), "above"));
    let line = div()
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
        .rounded(px(22.))
        .on_glass(glass(px(22.)).thick(0.6))
        .text_body(&style)
        .child(div().min_w_0().line_clamp(3).child(words))
        .children(action.map(|action| div().flex_none().child(action)));
    let line = div().absolute().left_0().right_0().px(px(12.)).flex().justify_center().child(line.alerts(id));
    // It makes room for what opens below it.
    let glide = SpringAnimation::new(USUAL_SPRING).to(above);
    let line = line.with_spring(place, glide, |this, above| this.bottom(above));
    // A photo that fills the window lies above all else, too.
    foremost(line, 2).into_any_element()
}
