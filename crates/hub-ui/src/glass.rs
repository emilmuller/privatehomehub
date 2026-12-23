use gpui_kit::prelude::*;
use gpui_kit::{App, BorderStyle, Bounds, BoxShadow, Corners, Hsla, Pixels, Point, canvas, px, quad};

use crate::{ActiveStyle, Style, house::Frosted};

/// A sheet of glass, as large as what it is put in. That has to be `relative`, with the glass as its first child.
///
/// ```ignore
/// div().relative().rounded(style.metrics.card_radius).child(glass(style.metrics.card_radius)).child("Dinner at six")
/// ```
pub fn glass(radius: Pixels) -> impl IntoElement {
    glow_through(radius, 0.)
}

/// How far the shadow of [`floating_glass`] reaches.
pub const FLOATING_SHADOW: Pixels = px(14.);

/// Glass in a small window of its own. The shadow stays close to it, because the window has to be that much larger, and
/// takes the clicks there.
pub fn floating_glass(radius: Pixels) -> impl IntoElement {
    let deep = |color| BoxShadow::new(px(0.), px(5.), color).blur_radius(px(12.)).spread_radius(px(-3.));
    sheet(radius, 0., deep)
}

/// Glass with lamplight behind it: none at 0, and as much as something selected has at 1.
pub(crate) fn glow_through(radius: Pixels, light: f32) -> impl IntoElement {
    let lift = px(18. + 6. * light);
    let deep = move |color| BoxShadow::new(px(0.), lift, color).blur_radius(px(20.)).spread_radius(px(-14.));
    sheet(radius, light, deep)
}

fn sheet(radius: Pixels, light: f32, deep: impl Fn(Hsla) -> BoxShadow + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let style = cx.style();
            let c = &style.colors;
            let radii = Corners::all(radius);
            window.paint_drop_shadows(
                bounds,
                radii,
                &[deep(c.card_shadow), BoxShadow::new(px(0.), px(2.), c.card_shadow.opacity(0.35)).blur_radius(px(5.))],
            );
            behind(bounds, radii, &style, window, cx);
            let border = crate::motion::blend(c.card_border, c.glow_border, light);
            window.paint_quad(quad(bounds, radii, c.card, px(1.), border, BorderStyle::Solid));
            if light > 0. {
                window.paint_quad(quad(
                    bounds,
                    radii,
                    c.glow.opacity(light * 0.4),
                    px(0.),
                    gpui_kit::transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            let edge = BoxShadow::new(px(0.), px(1.), c.control_edge).inset();
            window.paint_inset_shadows(bounds, radii, &[edge]);
        },
    )
    .absolute()
    .inset_0()
}

/// What is seen through the glass. It hides the shadow of the glass itself, too.
fn behind(bounds: Bounds<Pixels>, radii: Corners<Pixels>, style: &Style, window: &mut gpui_kit::Window, cx: &App) {
    let Some(Frosted { picture, size }) = cx.try_global::<Frosted>() else {
        window.paint_quad(quad(
            bounds,
            radii,
            style.colors.window,
            px(0.),
            gpui_kit::transparent_black(),
            BorderStyle::Solid,
        ));
        return;
    };
    let whole = Bounds { origin: Point::default(), size: *size };
    if let Err(error) = window.paint_image(bounds, whole, radii, picture.clone(), 0, false) {
        tracing::warn!(%error, "glass could not be painted");
    }
}
