use std::{panic::Location, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels, Window};

use crate::{ActiveStyle, Style, style::lend};

/// Draws something that lies right on a photo. Everything in it gets the colours that read well there, whether the app
/// is light or dark.
pub fn on_photo(content: impl IntoElement) -> OnPhoto {
    OnPhoto(content.into_any_element())
}

pub struct OnPhoto(AnyElement);

impl Element for OnPhoto {
    type RequestLayoutState = Arc<Style>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Arc<Style>) {
        let mut style = Style::clone(&cx.style());
        style.colors = style.colors.on_photo();
        let style = Arc::new(style);
        (lend(&style, cx, |cx| self.0.request_layout(window, cx)), style)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        style: &mut Arc<Style>,
        window: &mut Window,
        cx: &mut App,
    ) {
        lend(style, cx, |cx| self.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        style: &mut Arc<Style>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        lend(style, cx, |cx| self.0.paint(window, cx));
    }
}
