//! Quick, small movements that show where something came from. Never long enough to wait for.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, AnyElement, Div, ElementId, Styled, div, ease_out_quint, px};

const QUICK: Duration = Duration::from_millis(180);

/// Slides in from one side while it appears: from the right if `from` is positive, from the left if negative. A new
/// `id` starts the movement again.
pub fn slide_in(id: impl Into<ElementId>, from: f32, content: impl IntoElement) -> AnyElement {
    let holder: Div = div().relative().size_full().child(content);
    let quick = Animation::new(QUICK).with_easing(ease_out_quint());
    holder.with_animation(id, quick, move |this, t| this.opacity(t).left(px(from * 28. * (1. - t)))).into_any_element()
}

/// Drops into place while it appears.
pub fn drop_in(id: impl Into<ElementId>, content: impl IntoElement) -> AnyElement {
    let holder: Div = div().relative().child(content);
    let quick = Animation::new(QUICK).with_easing(ease_out_quint());
    holder.with_animation(id, quick, |this, t| this.opacity(t).top(px(-6. * (1. - t)))).into_any_element()
}
