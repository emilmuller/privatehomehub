use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, ElementId, FocusHandle, SharedString, Window, div, px};

/// Small buttons on a row that stay out of sight until somebody comes near, with the mouse or with the keyboard. Lists
/// stay calm this way, and everything in them can still be reached.
#[derive(IntoElement)]
pub struct Nearby {
    id: ElementId,
    group: SharedString,
    always: bool,
    children: Vec<AnyElement>,
}

impl Nearby {
    /// `group` is the group of the row, see [`InteractiveElement::group`].
    pub fn new(id: impl Into<ElementId>, group: impl Into<SharedString>) -> Self {
        Self { id: id.into(), group: group.into(), always: false, children: Vec::new() }
    }

    /// They stay in sight, for example while their menu is open.
    pub fn always(mut self, always: bool) -> Self {
        self.always = always;
        self
    }
}

impl ParentElement for Nearby {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Nearby {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = ElementId::from((self.id.clone(), "inside"));
        let inside = window.use_keyed_state(key, cx, |_, cx: &mut Context<FocusHandle>| cx.focus_handle());
        let inside = inside.read(cx).clone();
        let is_near = self.always || window.last_input_was_keyboard() && inside.contains_focused(window, cx);
        div()
            .id(self.id)
            .track_focus(&inside)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .when(!is_near, |this| this.opacity(0.).group_hover(self.group, |this| this.opacity(1.)))
            .children(self.children)
    }
}
