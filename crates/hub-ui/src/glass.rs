//! Sheets that hold what belongs together. In front of a picture they are glass, and anywhere else they are paper.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, App, BorderStyle, Bounds, BoxShadow, Corners, Hsla, Pixels, Point, Window, black, canvas,
    div, fill, linear_color_stop, linear_gradient, point, px, quad, size, transparent_black, white,
};

use crate::{
    ActiveStyle, Style,
    colors::clear,
    has_scene,
    motion::{blend, settle},
    outside::{Foot, Frosted, Glazed, MELTS},
    window::mark,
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
    window: &mut Window,
    cx: &App,
) {
    let radii = Corners::all(radius);
    behind(bounds, radii, style, window, cx);
    window.paint_quad(quad(bounds, radii, tint, px(0.), transparent_black(), BorderStyle::Solid));
    // Light falls on the upper edge.
    window.paint_inset_shadows(bounds, radii, &[BoxShadow::new(px(0.), px(1.), edge).inset()]);
}

/// What a [`Backdrop`](crate::Backdrop) melts into: the picture gets softer and darker on the way down, until white words
/// read well. Put it in like [`glass`], behind all that stands on it. `from` holds how far down the window that begins,
/// and is read once everything has its place. The backdrop has to know it too, see
/// [`Backdrop::melt_from`](crate::Backdrop::melt_from).
pub fn melt(from: Rc<Cell<Pixels>>, window: &Window, cx: &App) -> impl IntoElement + use<> {
    let id = window.window_handle().window_id();
    let glazed = cx.try_global::<Frosted>().and_then(|frosted| frosted.0.get(&id));
    let foot = glazed.and_then(|glazed| glazed.foot.clone());
    let before = glazed.and_then(|glazed| glazed.before.clone());
    let turn = glazed.map_or(0, |glazed| glazed.turn);
    // The new one is there halfway, and only then the one before goes, so that nothing shines through in between.
    let comes = |t: f32| (t * 2.).min(1.);
    let goes = |t: f32| (2. - t * 2.).min(1.);
    let part = |foot: Option<Foot>, name, share: fn(f32) -> f32| {
        let from = from.clone();
        let layer = canvas(|_, _, _| {}, move |bounds, (), window, _| paint_melt(foot, bounds, from.get(), window));
        div().absolute().inset_0().child(layer.absolute().inset_0()).with_animation(
            (name, turn),
            Animation::new(MELTS_IN),
            move |this, t| this.opacity(share(t)),
        )
    };
    let is_there = foot.is_some();
    // Both begin when the new one is there, which can be long after the picture.
    let goes_as = if is_there { "melted" } else { "melts-soon" };
    let all = div()
        .absolute()
        .inset_0()
        // Until there is a picture, words need something dark all the same.
        .child(part(before, goes_as, if is_there { goes } else { |_| 1. }))
        .when(is_there, |this| this.child(part(foot, "melts", comes)));
    // A scene ends where it has melted, so that has to be there at once. Everything else comes softly.
    if has_scene(cx) {
        return all.into_any_element();
    }
    let comes = Animation::new(MELTS_IN).with_easing(settle);
    all.with_animation("melting", comes, |this, t| this.opacity(t)).into_any_element()
}

/// All of what is below `from`.
fn paint_melt(foot: Option<Foot>, bounds: Bounds<Pixels>, from: Pixels, window: &mut Window) {
    let origin = point(bounds.left(), from);
    let (height, ground) = match &foot {
        Some(foot) => (px(foot.height), foot.ground),
        None => (px(MELTS), clear(0x0d1118, 1.)),
    };
    let whole = Bounds { origin, size: size(bounds.size.width, height) };
    match foot {
        Some(foot) => {
            if let Err(error) = window.paint_image(whole, whole, Corners::default(), foot.picture, 0, false) {
                tracing::warn!(%error, "the picture could not melt");
            }
        }
        None => {
            let soft = linear_gradient(180., linear_color_stop(ground.opacity(0.), 0.), linear_color_stop(ground, 1.));
            window.paint_quad(fill(whole, soft));
        }
    }
    // A long page goes on in the colour that the picture ends in.
    if bounds.bottom() > whole.bottom() {
        let rest = Bounds::from_corners(point(whole.left(), whole.bottom() - px(1.)), bounds.bottom_right());
        window.paint_quad(fill(rest, ground));
    }
}

/// As long as a photo takes to come.
const MELTS_IN: Duration = Duration::from_millis(450);

/// A thin pane on what a picture has melted into, for what belongs together there. Put it in like [`glass`]. Where there
/// is no picture it is paper.
pub fn pane(radius: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let radii = Corners::all(radius);
            let style = cx.style();
            if !style.on_photo {
                let c = &style.colors;
                return window.paint_quad(quad(bounds, radii, c.card, px(1.), c.card_border, BorderStyle::Solid));
            }
            let light = linear_gradient(
                180.,
                linear_color_stop(white().opacity(0.105), 0.),
                linear_color_stop(white().opacity(0.06), 1.),
            );
            window.paint_quad(quad(bounds, radii, light, px(1.), white().opacity(0.085), BorderStyle::Solid));
            let edge = BoxShadow::new(px(0.), px(1.), white().opacity(0.13)).inset();
            window.paint_inset_shadows(bounds, radii, &[edge]);
        },
    )
    .absolute()
    .inset_0()
}

/// The one thing in front of a scene that everything is about: thicker than [`glass`], with an edge that catches the
/// light and a shadow that lifts it off. In a theme without a scene it is paper. Put it in like [`glass`].
pub fn sheet(radius: Pixels) -> impl IntoElement {
    thick(radius, has_scene)
}

/// What lifts off a page for as long as somebody needs it, such as the menu on Home. Nothing below it can be read
/// through it. Put it in like [`glass`].
pub fn raised(radius: Pixels) -> impl IntoElement {
    thick(radius, |cx| cx.style().on_photo)
}

/// Glass if there is a picture to see through it, and paper otherwise.
fn thick(radius: Pixels, is_glass: fn(&App) -> bool) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let radii = Corners::all(radius);
            if !is_glass(cx) {
                let c = &cx.style().colors;
                let shadow = BoxShadow::new(px(0.), px(8.), c.shadow.opacity(0.4)).blur_radius(px(16.));
                window.paint_drop_shadows(bounds, radii, &[shadow.spread_radius(px(-4.))]);
                return window.paint_quad(quad(bounds, radii, c.flyout, px(1.), c.card_border, BorderStyle::Solid));
            }
            let style = cx.style().by_night(cx);
            let shadows = [
                // One from far above, and one where it nearly touches.
                BoxShadow::new(px(0.), px(28.), black().opacity(0.55)).blur_radius(px(36.)).spread_radius(px(-4.)),
                BoxShadow::new(px(0.), px(2.), black().opacity(0.4)).blur_radius(px(6.)),
            ];
            window.paint_drop_shadows(bounds, radii, &shadows);
            behind(bounds, radii, &style, window, cx);
            // As dark as the frame of a window, with a little light in it.
            let tint = blend(style.colors.window, white(), 0.06).opacity(0.74);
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
pub fn floating_sheet(radius: Pixels, style: &Style) -> impl IntoElement + use<> {
    let sheet = canvas(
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
    );
    // It has no buttons of a window beside which this could be, so it is on the edge, where the shadow leaves room.
    let mark = mark(style).map(|mark| {
        let place = div().absolute().top(-FLOATING_SHADOW).left_0().right_0();
        place.flex().justify_center().child(mark)
    });
    div().absolute().inset_0().child(sheet.absolute().inset_0()).children(mark)
}

/// What is seen through the glass.
fn behind(bounds: Bounds<Pixels>, radii: Corners<Pixels>, style: &Style, window: &mut Window, cx: &App) {
    let id = window.window_handle().window_id();
    let Some(Glazed { picture, size, .. }) = cx.try_global::<Frosted>().and_then(|frosted| frosted.0.get(&id)) else {
        let color = style.colors.window;
        window.paint_quad(quad(bounds, radii, color, px(0.), transparent_black(), BorderStyle::Solid));
        return;
    };
    let whole = Bounds { origin: Point::default(), size: *size };
    if let Err(error) = window.paint_image(bounds, whole, radii, picture.clone(), 0, false) {
        tracing::warn!(%error, "glass could not be painted");
    }
}
