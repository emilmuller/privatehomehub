use std::{panic::Location, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyImageCache, App, Bounds, Context, ElementId, Global, GlobalElementId, ImageCache, ImageCacheError,
    ImgResourceLoader, InspectorElementId, LayoutId, Pixels, RenderImage, Resource, TextStyleRefinement, Window, black,
};

use crate::{
    ActiveStyle, Style,
    style::{self, lend, own},
};

/// Draws something that lies right on a photo. Everything in it gets the colours that read well there, whether the app
/// is light or dark.
pub fn on_photo(content: impl IntoElement) -> OnPhoto {
    OnPhoto(content.into_any_element(), As::Now(its_style))
}

/// The same for a view that draws all of it by itself, and asks for the style on the way.
pub fn over_photo<V, E: IntoElement>(cx: &mut Context<V>, draw: impl FnOnce(&mut Context<V>) -> E) -> OnPhoto {
    let style = its_style(cx);
    let content = lend(&style, cx, |cx| draw(cx).into_any_element());
    OnPhoto(content, As::Now(its_style))
}

fn its_style(cx: &App) -> Arc<Style> {
    let own = own(cx);
    // Its words are white, so nothing below them may be.
    let mut style = if own.dark { Style::clone(&own) } else { own.by_night(cx) };
    style.colors = style.colors.on_photo();
    style.on_photo = true;
    Arc::new(style)
}

/// Draws something the way the app looks when it is dark, whatever it looks like otherwise. Text fields only follow with
/// [`set_night`](crate::set_night).
pub fn by_night<V, E: IntoElement>(cx: &mut Context<V>, draw: impl FnOnce(&mut Context<V>) -> E) -> OnPhoto {
    let night = Arc::new(cx.style().by_night(cx));
    let content = lend(&night, cx, |cx| draw(cx).into_any_element());
    OnPhoto(content, As::Now(|cx| Arc::new(cx.style().by_night(cx))))
}

/// Draws something the way people chose, also while the rest of the app is dark because of [`set_night`](crate::set_night).
pub(crate) fn beside_night<V, E: IntoElement>(
    cx: &mut Context<V>,
    draw: impl FnOnce(&mut Context<V>) -> E,
) -> AnyElement {
    let Some(style) = style::beside_night(cx) else { return draw(cx).into_any_element() };
    let content = lend(&style, cx, |cx| draw(cx).into_any_element());
    OnPhoto(content, As::Now(|cx| style::beside_night(cx).unwrap_or_else(|| own(cx)))).into_any_element()
}

/// Draws a row of the list that a window is about, such as the chats, the emails or the settings. The one where somebody
/// is has the accent color, and everything in it gets the colors that read well there.
pub fn main_row<V, E: IntoElement>(
    is_here: bool,
    cx: &mut Context<V>,
    draw: impl FnOnce(&mut Context<V>) -> E,
) -> AnyElement {
    if !is_here {
        return draw(cx).into_any_element();
    }
    let content = lend(&on_accent(cx), cx, |cx| draw(cx).into_any_element());
    OnPhoto(content, As::Now(on_accent)).into_any_element()
}

fn on_accent(cx: &App) -> Arc<Style> {
    let mut style = Style::clone(&cx.style());
    style.colors = style.colors.on_selected();
    Arc::new(style)
}

/// Draws something that opens over a photo and has a ground of its own, such as a menu. It gets the colours of the app
/// back.
pub(crate) fn off_photo<E: IntoElement>(cx: &mut App, draw: impl FnOnce(&mut App) -> E) -> OnPhoto {
    let content = lend(&own(cx), cx, |cx| draw(cx).into_any_element());
    OnPhoto(content, As::Now(own))
}

/// The same for what opens on glass. A field there has a ground of its own instead of glass on glass.
pub(crate) fn on_glass<E: IntoElement>(cx: &mut App, draw: impl FnOnce(&mut App) -> E) -> OnPhoto {
    let content = lend(&glassy(cx), cx, |cx| draw(cx).into_any_element());
    OnPhoto(content, As::Now(glassy))
}

fn glassy(cx: &App) -> Arc<Style> {
    let mut style = Style::clone(&own(cx));
    style.on_glass = true;
    if style.dark {
        // Glass is lighter than a page, so a field has to be darker to be seen. As in a popover of macOS 27.
        (style.colors.field, style.colors.field_focused) = (black().opacity(0.45), black().opacity(0.55));
    }
    Arc::new(style)
}

/// Keeps the style that something was made with. For what lies above all else, such as a menu: that is drawn last, when
/// nobody lends it a style any more.
pub(crate) fn as_made(content: impl IntoElement, cx: &App) -> AnyElement {
    let style = cx.style();
    if Arc::ptr_eq(&style, &own(cx)) {
        return content.into_any_element();
    }
    OnPhoto(content.into_any_element(), As::Made(style)).into_any_element()
}

/// When only one view has changed, GPUI draws it again without the ones around it. Nobody would lend it the style then.
/// It never does that below an image cache, so everything that gets another style is below this one, which loads images as
/// if there were none.
struct Together;

impl ImageCache for Together {
    fn load(
        &mut self,
        image: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        window.use_asset::<ImgResourceLoader>(image, cx)
    }
}

struct TogetherGlobal(AnyImageCache);

impl Global for TogetherGlobal {}

pub(crate) fn init(cx: &mut App) {
    let together = cx.new(|_| Together);
    cx.set_global(TogetherGlobal(together.into()));
}

/// Draws a part of a window in this style, for as long as it is there. Words and icons that nobody gave a colour take the
/// one of the style, and not the one of the window.
fn draw_in<T>(
    style: &Arc<Style>,
    window: &mut Window,
    cx: &mut App,
    draw: impl FnOnce(&mut Window, &mut App) -> T,
) -> T {
    let color = TextStyleRefinement { color: Some(style.colors.text), ..Default::default() };
    let together = cx.global::<TogetherGlobal>().0.clone();
    lend(style, cx, |cx| {
        window.with_text_style(Some(color), |window| window.with_image_cache(Some(together), |window| draw(window, cx)))
    })
}

/// What to draw, and in which style.
pub struct OnPhoto(AnyElement, As);

enum As {
    /// The one that this gives at the time.
    Now(fn(&App) -> Arc<Style>),
    Made(Arc<Style>),
}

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
        let style = match &self.1 {
            As::Now(style) => style(cx),
            As::Made(style) => style.clone(),
        };
        (draw_in(&style, window, cx, |window, cx| self.0.request_layout(window, cx)), style)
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
        draw_in(style, window, cx, |window, cx| self.0.prepaint(window, cx));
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
        draw_in(style, window, cx, |window, cx| self.0.paint(window, cx));
    }
}
