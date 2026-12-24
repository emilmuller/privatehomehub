//! Sheets that hold what belongs together. In front of a picture they are glass, and anywhere else they are paper.

use gpui_kit::prelude::*;
use gpui_kit::{
    App, BorderStyle, Bounds, BoxShadow, Corners, Hsla, Pixels, Point, black, canvas, linear_color_stop,
    linear_gradient, px, quad, transparent_black, white,
};

use crate::{
    ActiveStyle, Style,
    colors::clear,
    motion::blend,
    outside::{Frosted, Glazed},
};

/// A sheet of glass in front of a [`Backdrop`](crate::Backdrop), as large as what it is put in. That has to be
/// `relative`, with the glass as its first child.
///
/// ```ignore
/// div().relative().rounded(style.metrics.card_radius).child(glass(style.metrics.card_radius)).child("Dinner at six")
/// ```
pub fn glass(radius: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let style = cx.style();
            let c = &style.colors;
            pane_of_glass(bounds, radius, c.glass, c.glass_edge, &style, window, cx);
        },
    )
    .absolute()
    .inset_0()
}

fn pane_of_glass(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    tint: Hsla,
    edge: Hsla,
    style: &Style,
    window: &mut gpui_kit::Window,
    cx: &App,
) {
    let radii = Corners::all(radius);
    behind(bounds, radii, style, window, cx);
    window.paint_quad(quad(bounds, radii, tint, px(0.), transparent_black(), BorderStyle::Solid));
    // Light falls on the upper edge.
    window.paint_inset_shadows(bounds, radii, &[BoxShadow::new(px(0.), px(1.), edge).inset()]);
}

/// The one thing in front of a picture that everything is about: thicker than [`glass`], with an edge that catches the
/// light and a shadow that lifts it off. Put it in like [`glass`].
pub fn sheet(radius: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let style = cx.style().by_night(cx);
            let radii = Corners::all(radius);
            let shadows = [
                // One from far above, and one where it nearly touches.
                BoxShadow::new(px(0.), px(28.), black().opacity(0.55)).blur_radius(px(36.)).spread_radius(px(-4.)),
                BoxShadow::new(px(0.), px(2.), black().opacity(0.4)).blur_radius(px(6.)),
            ];
            window.paint_drop_shadows(bounds, radii, &shadows);
            behind(bounds, radii, &style, window, cx);
            let tint = clear(0x1b2230, 0.66);
            window.paint_quad(quad(bounds, radii, tint, px(1.), white().opacity(0.13), BorderStyle::Solid));
            // The light comes from above, and the higher the more of it.
            let light = linear_gradient(
                180.,
                linear_color_stop(white().opacity(0.07), 0.),
                linear_color_stop(white().opacity(0.), 0.7),
            );
            window.paint_quad(quad(bounds, radii, light, px(0.), transparent_black(), BorderStyle::Solid));
            let edge = BoxShadow::new(px(0.), px(1.), white().opacity(0.22)).inset();
            window.paint_inset_shadows(bounds, radii, &[edge]);
        },
    )
    .absolute()
    .inset_0()
}

/// What holds things together on a page, where there is nothing to see through glass. Put it in like [`glass`].
pub fn paper(radius: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let c = &cx.style().colors;
            window.paint_quad(quad(bounds, Corners::all(radius), c.card, px(1.), c.card_border, BorderStyle::Solid));
        },
    )
    .absolute()
    .inset_0()
}

/// Where people write something longer than a [`Field`](crate::Field) holds. Put it in like [`glass`]. `lit` is 1 while
/// somebody writes there.
pub fn well(radius: Pixels, lit: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let c = &cx.style().colors;
            let (fill, edge) = (blend(c.field, c.field_focused, lit), blend(c.field_edge, c.accent, lit));
            window.paint_quad(quad(bounds, Corners::all(radius), fill, px(1.), edge, BorderStyle::Solid));
        },
    )
    .absolute()
    .inset_0()
}

/// How far the shadow of [`floating_sheet`] reaches.
pub const FLOATING_SHADOW: Pixels = px(14.);

/// A sheet in a small window of its own. The shadow stays close to it, because the window has to be that much larger, and
/// takes the clicks there.
pub fn floating_sheet(radius: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let style = cx.style();
            let c = &style.colors;
            let radii = Corners::all(radius);
            // A blur reaches three times as far as its radius.
            let shadows = [
                BoxShadow::new(px(0.), px(3.), c.shadow).blur_radius(px(4.5)).spread_radius(px(-2.5)),
                BoxShadow::new(px(0.), px(1.), c.shadow.opacity(0.35)).blur_radius(px(3.)),
            ];
            window.paint_drop_shadows(bounds, radii, &shadows);
            window.paint_quad(quad(bounds, radii, c.flyout, px(1.), c.flyout_border, BorderStyle::Solid));
        },
    )
    .absolute()
    .inset_0()
}

/// What is seen through the glass.
fn behind(bounds: Bounds<Pixels>, radii: Corners<Pixels>, style: &Style, window: &mut gpui_kit::Window, cx: &App) {
    let id = window.window_handle().window_id();
    let Some(Glazed { picture, size }) = cx.try_global::<Frosted>().and_then(|frosted| frosted.0.get(&id)) else {
        let color = style.colors.window;
        window.paint_quad(quad(bounds, radii, color, px(0.), transparent_black(), BorderStyle::Solid));
        return;
    };
    let whole = Bounds { origin: Point::default(), size: *size };
    if let Err(error) = window.paint_image(bounds, whole, radii, picture.clone(), 0, false) {
        tracing::warn!(%error, "glass could not be painted");
    }
}
