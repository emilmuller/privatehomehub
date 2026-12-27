use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, ElementId, FocusHandle, Pixels, SharedString, Window, div, px};

/// Small buttons on a row that stay out of sight until somebody comes near, with the mouse or with the keyboard. Lists
/// stay calm this way, and everything in them can still be reached.
#[derive(IntoElement)]
pub struct Nearby {
    id: ElementId,
    group: SharedString,
    always: bool,
    at_rest: Option<AnyElement>,
    children: Vec<AnyElement>,
}

/// How far the buttons reach into the edge of the row, so that the sign in the last one ends where the words end that
/// stood there before.
const REACH: Pixels = px(5.);

impl Nearby {
    /// `group` is the group of the row, see [`InteractiveElement::group`].
    pub fn new(id: impl Into<ElementId>, group: impl Into<SharedString>) -> Self {
        Self { id: id.into(), group: group.into(), always: false, at_rest: None, children: Vec::new() }
    }

    /// They stay in sight, for example while their menu is open.
    pub fn always(mut self, always: bool) -> Self {
        self.always = always;
        self
    }

    /// What the row shows in their place until somebody comes near, such as a time. The place is as wide as the wider of
    /// the two, so a long name ends before the buttons, and nothing moves when they come.
    pub fn instead_of(mut self, at_rest: Option<impl IntoElement>) -> Self {
        self.at_rest = at_rest.map(IntoElement::into_any_element);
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
        let group = self.group.clone();
        let buttons = div()
            .id(self.id)
            .track_focus(&inside)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .when(!is_near, |this| this.opacity(0.).group_hover(group, |this| this.opacity(1.)))
            .children(self.children);
        let Some(words) = self.at_rest else { return buttons.into_any_element() };
        let at_rest = match is_near {
            true => div().opacity(0.),
            false => div().group_hover(self.group, |this| this.opacity(0.)),
        };
        let place = || div().col_start(1).row_start(1).flex().items_center().justify_end();
        div()
            .grid()
            .flex_none()
            .child(place().child(at_rest.child(words)))
            .child(place().mr(-REACH).child(buttons))
            .into_any_element()
    }
}
