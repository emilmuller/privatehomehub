use gpui_kit::prelude::*;
use gpui_kit::{App, Context, ElementId, FocusHandle, Pixels, Window, div, px};

use crate::{Platform, Style};

/// Where the keyboard is. Lets a control show it with a ring, which takes a layer of its own: anything drawn behind a
/// control shines through, because most controls are translucent.
pub(crate) struct KeyboardFocus {
    pub handle: FocusHandle,
    visible: bool,
}

impl KeyboardFocus {
    /// For the control with this id. Pass the handle on with `track_focus`.
    pub fn of(id: &ElementId, window: &mut Window, cx: &mut App) -> Self {
        let id = ElementId::from((id.clone(), "focus"));
        let handle = window.use_keyed_state(id, cx, |_, cx: &mut Context<FocusHandle>| cx.focus_handle());
        let handle = handle.read(cx).clone().tab_stop(true).tab_index(0);
        let visible = handle.is_focused(window) && window.last_input_was_keyboard();
        Self { handle, visible }
    }

    /// The last child of the control, which must be `relative` and must not cut off its children.
    pub fn ring(&self, radius: Pixels, style: &Style) -> Option<impl IntoElement + use<>> {
        self.visible.then(|| ring(radius, style))
    }
}

/// Goes around a control with corners of `radius`.
pub(crate) fn ring(radius: Pixels, style: &Style) -> impl IntoElement + use<> {
    // One pixel for the border of the control and two for the ring, and on Windows one between them.
    let fluent = style.platform == Platform::Windows;
    let reach = if fluent { px(4.) } else { px(3.) };
    div()
        .absolute()
        .inset(-reach)
        .rounded(radius + reach - px(1.))
        .border_2()
        .border_color(style.colors.focus_outer)
        .when(fluent, |this| {
            this.child(
                div().size_full().rounded(radius + reach - px(3.)).border_1().border_color(style.colors.focus_inner),
            )
        })
}
