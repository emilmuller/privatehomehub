use std::{panic::Location, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    TextStyleRefinement, Window,
};

use crate::{
    ActiveStyle, Style,
    style::{lend, own},
};

/// Draws something that lies right on a photo. Everything in it gets the colours that read well there, whether the app
/// is light or dark.
pub fn on_photo(content: impl IntoElement) -> OnPhoto {
    OnPhoto(content.into_any_element(), |cx| {
        let mut style = Style::clone(&cx.style());
        style.colors = style.colors.on_photo();
        // Its words are white, so nothing below them may be.
        style.dark = true;
        Arc::new(style)
    })
}

/// The same for a view that draws all of it by itself, and asks for the style on the way.
pub fn over_photo<V, E: IntoElement>(cx: &mut Context<V>, draw: impl FnOnce(&mut Context<V>) -> E) -> OnPhoto {
    let mut photo = on_photo(gpui_kit::Empty);
    let style = photo.1(cx);
    photo.0 = lend(&style, cx, |cx| draw(cx).into_any_element());
    photo
}

/// Draws something the way the app looks when it is dark, whatever it looks like otherwise. For what lies on a
/// [`sheet`](crate::sheet) in front of the night sky. Text fields only follow with [`set_night`](crate::set_night).
pub fn by_night<V, E: IntoElement>(cx: &mut Context<V>, draw: impl FnOnce(&mut Context<V>) -> E) -> OnPhoto {
    let night = Arc::new(cx.style().by_night(cx));
    let content = lend(&night, cx, |cx| draw(cx).into_any_element());
    OnPhoto(content, |cx| Arc::new(cx.style().by_night(cx)))
}

/// Draws something that opens over a photo and has a ground of its own, such as a menu. It gets the colours of the app
/// back.
pub(crate) fn off_photo<E: IntoElement>(cx: &mut App, draw: impl FnOnce(&mut App) -> E) -> OnPhoto {
    let content = lend(&own(cx), cx, |cx| draw(cx).into_any_element());
    OnPhoto(content, own)
}

/// Words and icons that nobody gave a colour take the one of the style, and not the one of the window.
fn in_its_color<T>(style: &Style, window: &mut Window, draw: impl FnOnce(&mut Window) -> T) -> T {
    let color = TextStyleRefinement { color: Some(style.colors.text), ..Default::default() };
    window.with_text_style(Some(color), draw)
}

/// What to draw, and in which style.
pub struct OnPhoto(AnyElement, fn(&App) -> Arc<Style>);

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
        let style = self.1(cx);
        (lend(&style, cx, |cx| in_its_color(&style, window, |window| self.0.request_layout(window, cx))), style)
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
        lend(style, cx, |cx| in_its_color(style, window, |window| self.0.prepaint(window, cx)));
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
        lend(style, cx, |cx| in_its_color(style, window, |window| self.0.paint(window, cx)));
    }
}
