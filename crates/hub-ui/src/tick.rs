use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, App, BoxShadow, ElementId, Role, SharedString, SpringAnimation, Toggled, Window, div, px,
    transparent_black,
};

use crate::{
    ActiveStyle, Icon,
    focus::KeyboardFocus,
    motion::{GLIDE, blend},
};

type OnTick = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// A round box to tick, which fills with light. For things that get done, where a [`switch`](crate::switch) is for
/// what is on or off.
#[derive(IntoElement)]
pub struct Tick {
    id: ElementId,
    label: SharedString,
    on: bool,
    on_change: Option<OnTick>,
}

impl Tick {
    /// `label` is what a screen reader says.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Self {
        Self { id: id.into(), label: label.into(), on, on_change: None }
    }

    pub fn on_change(mut self, on_change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(on_change));
        self
    }
}

impl RenderOnce for Tick {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const SIZE: f32 = 23.;
        let style = cx.style();
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let (on, colors) = (self.on, style.colors.clone());
        let fill = SpringAnimation::new(GLIDE).to(if on { 1.0_f32 } else { 0.0 });
        let round = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .size(px(SIZE))
            .rounded_full()
            .border_color(colors.text_disabled)
            .with_spring("fill", fill, move |this, t: f32| {
                let light = t.clamp(0., 1.);
                this.border(px(1.6))
                    .border_color(blend(colors.text_disabled, colors.accent, light))
                    .bg(blend(transparent_black(), colors.accent, light))
                    .shadow(vec![
                        BoxShadow::new(px(0.), px(3.), colors.accent.opacity(0.4 * light))
                            .blur_radius(px(8.))
                            .spread_radius(px(-1.)),
                    ])
                    // The check grows a little further than it has to and comes back.
                    .child(Icon::Check.size(px((15. * t).max(0.))).text_color(colors.on_accent))
            });
        div()
            .id(self.id)
            .role(Role::CheckBox)
            .aria_label(self.label)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .relative()
            .flex_none()
            // Larger than it looks, so that nobody has to aim.
            .p(px(7.))
            .m(px(-7.))
            .rounded_full()
            .track_focus(&focus.handle)
            .when_some(self.on_change, |this, on_change| {
                this.cursor_pointer().on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_change(!on, window, cx);
                })
            })
            .child(round)
            .children(focus.ring(px(SIZE / 2. + 7.), &style))
    }
}
