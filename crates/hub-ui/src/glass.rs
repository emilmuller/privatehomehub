//! What things lie on. What floats is glass: it blurs and bends what is behind it, whatever that is, and is always calm
//! enough for the words on it. What belongs to a page is paper.
//!
//! `hub_glass` paints the glass. Where it can't, or where somebody has turned transparency off in their system, there is
//! paper in its place, so nothing may depend on seeing through.

use std::{cell::Cell, rc::Rc, sync::OnceLock, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, App, BorderStyle, Bounds, BoxShadow, Corners, DevicePixels, DynamicTexture, ElementId,
    Hsla, Pixels, Point, Window, black, canvas, div, fill, linear_color_stop, linear_gradient, point, px, quad, size,
    white,
};
use hub_glass::{Behind, Edge, Light, Range, Shadow};

use crate::{
    ActiveStyle, Style,
    colors::clear,
    ground, has_scene,
    motion::{blend, settle},
    outside::{Foot, Frosted, MELTS},
    system::lets_through,
    window::mark,
};

/// A pane of glass, as large as what it is put in. That has to be `relative`, with the glass as its first child, or
/// [`OnGlass::on_glass`] does both.
///
/// It goes along with everything: it may move, change its size and its corners, come and go with an opacity, and lie on
/// other glass. Words on it have the colors of the style, light or dark, and read well over any photo.
///
/// ```ignore
/// div().p(px(14.)).on_glass(glass(px(22.))).child("Dinner at six")
/// div().p(px(14.)).on_glass(glass(px(22.)).thick(1.).tinted(c.critical)).child("The door is open")
/// ```
#[derive(Clone, Copy, Debug, PartialEq, IntoElement)]
pub struct Glass {
    corners: Corners<Pixels>,
    thickness: f32,
    height: f32,
    tint: Option<Hsla>,
    is_clear: bool,
    touch: Option<Touch>,
}

/// Where somebody touches the glass, from its upper left corner, and how much, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub at: Point<Pixels>,
    pub much: f32,
}

/// A pane with corners this round.
pub fn glass(radius: impl Into<Pixels>) -> Glass {
    Glass {
        corners: Corners::all(radius.into()),
        thickness: 0.5,
        height: 1.,
        tint: None,
        is_clear: false,
        touch: None,
    }
}

impl Glass {
    /// With corners that are not all the same.
    pub fn corners(mut self, corners: Corners<Pixels>) -> Self {
        self.corners = corners;
        self
    }

    /// From 0 to 1, and 0.5 without this. The thicker, the less can be made out behind it. A small thing over a photo is
    /// thin, and what somebody reads for a while is thick.
    pub fn thick(mut self, thickness: f32) -> Self {
        self.thickness = thickness.clamp(0., 1.);
        self
    }

    /// How far it is above the page: 0 lies on it and has no shadow, 1 floats, and 2 is in front of everything, such as a
    /// dialog. It is 1 without this.
    pub fn high(mut self, height: f32) -> Self {
        self.height = height.max(0.);
        self
    }

    /// Glass of a color, such as for a warning, or for the one thing to do. As strong as the color is opaque.
    pub fn tinted(mut self, tint: impl Into<Hsla>) -> Self {
        self.tint = Some(tint.into());
        self
    }

    /// A lens without any blur, for something small that lies over what it is about, such as the light on the picked one
    /// of a few. Words behind it stay as they are, so it has none on it.
    pub fn clear(mut self) -> Self {
        self.is_clear = true;
        self
    }

    /// Light that spreads from where somebody touches it.
    pub fn touched(mut self, touch: impl Into<Option<Touch>>) -> Self {
        self.touch = touch.into().filter(|touch| touch.much > 0.);
        self
    }

    /// What the renderer needs to know, on a screen with this many pixels for each of ours.
    fn material(&self, unit: f32, style: &Style) -> hub_glass::Glass {
        let c = &style.colors;
        let between = |thin: f32, thick: f32| thin + (thick - thin) * self.thickness;
        // White and black ones have to do with what is behind them, so they are a little like the page.
        let ground = Hsla { a: 1., ..c.flyout };
        let share = if self.is_clear { 0.06 } else { between(0.3, 0.7) };
        let tint = match self.tint {
            // As much color as was asked for, whatever is behind.
            Some(tint) => blend(ground, Hsla { a: 1., ..tint }, tint.a).opacity(share + (1. - share) * tint.a * 0.7),
            None if self.is_clear => white().opacity(share),
            None => ground.opacity(share),
        };
        let range = match (self.is_clear, self.tint.is_some(), style.dark) {
            (true, ..) => Range::Whole,
            // Its words have a color of their own, that goes with the tint.
            (_, true, true) => Range::AtMost(between(0.12, 0.1)),
            (_, true, false) => Range::Whole,
            (_, false, true) => Range::AtMost(between(0.07, 0.045)),
            (_, false, false) => Range::AtLeast(between(0.7, 0.82)),
        };
        let corners = self.corners.map(|corner| corner.as_f32() * unit);
        let roundest = self.corners.max().as_f32();
        let bevel = if self.is_clear { roundest * 0.8 } else { (4. + roundest * 0.7).min(16.) };
        // A lens bends more than a pane that has words on it.
        let height = if self.is_clear { bevel * 1.6 } else { bevel };
        let edge = Edge {
            width: bevel,
            height,
            base: bevel * 0.6,
            apart: 0.05,
            shine: if style.dark { 0.75 } else { 0.95 },
            sky: 0.6,
        };
        let light = match self.touch {
            Some(Touch { at, much }) => Light {
                at: [at.x.as_f32() * unit, at.y.as_f32() * unit],
                reach: 90. * unit,
                bright: much.min(1.),
                color: [1.; 3],
            },
            None => Light::default(),
        };
        hub_glass::Glass {
            behind: Behind::Drawn,
            unit,
            corners: [corners.top_left, corners.top_right, corners.bottom_right, corners.bottom_left],
            blur: if self.is_clear { 0. } else { between(5., 24.) * unit },
            tint: parts(tint),
            ground: parts(ground),
            range,
            vivid: if self.is_clear { 1.05 } else { between(1.6, 1.3) },
            edge: edge.times(unit),
            outline: if style.dark { 0.3 } else { 0.1 },
            shadow: self.shadow(unit, style.dark),
            light,
        }
    }

    fn shadow(&self, unit: f32, is_dark: bool) -> Shadow {
        let height = self.height;
        let dark = height.min(1.) * if is_dark { 0.36 } else { 0.15 } * (1. + 0.25 * (height - 1.).max(0.));
        Shadow { down: (2. + 6. * height) * unit, blur: (4. + 10. * height) * unit, dark }
    }

    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        self.paint_in(bounds, &cx.style(), window, cx);
    }

    fn paint_in(self, bounds: Bounds<Pixels>, style: &Style, window: &mut Window, cx: &mut App) {
        if !is_glass(window, cx) {
            return self.paint_paper(bounds, style, window);
        }
        // Something that has left its window lies on nothing that can be seen here. It gets the ground of the window, which
        // is what glass this thick would show anyway.
        let is_beyond = window.beyond_window_area().is_some();
        if is_beyond && !self.is_clear {
            ground::paint(bounds, self.corners, window, cx);
        }
        let mut material = self.material(window.scale_factor(), style);
        if is_beyond {
            material.behind = Behind::Nothing;
        }
        paint_material(material, bounds, window);
    }

    /// The same without anything to see through it.
    fn paint_paper(self, bounds: Bounds<Pixels>, style: &Style, window: &mut Window) {
        let c = &style.colors;
        if self.is_clear {
            let edge = white().opacity(0.3);
            return window.paint_quad(quad(bounds, self.corners, c.selected, px(1.), edge, BorderStyle::Solid));
        }
        let Shadow { down, blur, dark } = self.shadow(1., style.dark);
        let shadow = BoxShadow::new(px(0.), px(down), black().opacity(dark)).blur_radius(px(blur));
        window.paint_drop_shadows(bounds, self.corners, &[shadow]);
        let ground = Hsla { a: 1., ..c.flyout };
        let color = match self.tint {
            Some(tint) => blend(ground, Hsla { a: 1., ..tint }, tint.a),
            None => ground,
        };
        window.paint_quad(quad(bounds, self.corners, color, px(1.), c.flyout_border, BorderStyle::Solid));
        if let Some(Touch { much, .. }) = self.touch {
            window.paint_quad(fill(bounds, white().opacity(0.12 * much)).corner_radii(self.corners));
        }
    }
}

impl RenderOnce for Glass {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let is_there = move |_, window: &mut Window, _: &mut App| {
            // A list that scrolls is drawn once and then only moved. Glass has to look at what is behind it every time.
            window.note_native_view_placement();
        };
        canvas(is_there, move |bounds, (), window, cx| self.paint(bounds, window, cx)).absolute().inset_0()
    }
}

/// Puts something on a pane of glass.
pub trait OnGlass: Styled + ParentElement + Sized {
    fn on_glass(self, glass: Glass) -> Self {
        self.relative().child(glass)
    }
}

impl<T: Styled + ParentElement> OnGlass for T {}

/// Paints a pane that is made of this.
pub(crate) fn paint_material(material: hub_glass::Glass, bounds: Bounds<Pixels>, window: &mut Window) {
    // Panes that are made of the same are the same to the renderer, wherever they are and however large.
    let name = ElementId::NamedInteger("glass".into(), material.fingerprint());
    window.with_global_id(name, |id, window| {
        window.with_element_state(id, |blank: Option<Option<Blank>>, window| {
            let blank = blank.unwrap_or_else(|| Blank::of(material));
            let painted = blank.as_ref().map(|blank| window.paint_dynamic_texture(bounds, blank.0));
            if let Some(Err(error)) = painted {
                tracing::warn!(%error, "glass could not be painted");
            }
            ((), blank)
        });
    });
}

/// Tells the renderer what a pane is made of for as long as it is there, see [`hub_glass`].
struct Blank(DynamicTexture);

impl Blank {
    fn of(material: hub_glass::Glass) -> Option<Self> {
        let texture = DynamicTexture::new_gpu(size(DevicePixels(1), DevicePixels(1)));
        let texture = texture.inspect_err(|error| tracing::warn!(%error, "there is no more glass")).ok()?;
        hub_glass::put(texture.id().atlas_texture_id().index, material);
        Some(Self(texture))
    }
}

impl Drop for Blank {
    fn drop(&mut self) {
        hub_glass::take(self.0.id().atlas_texture_id().index);
        self.0.remove();
    }
}

fn parts(color: Hsla) -> [f32; 4] {
    let color = color.to_rgb();
    [color.r, color.g, color.b, color.a]
}

/// Whether glass is glass here. A computer without a graphics card has better things to do than to blur, and people can
/// turn off transparency in their system. `HUB_GLASS` is for trying out either: `1` for glass, and `0` for paper.
pub fn is_glass(window: &Window, cx: &App) -> bool {
    static WANTED: OnceLock<Option<bool>> = OnceLock::new();
    static HAS_CARD: OnceLock<bool> = OnceLock::new();
    let wanted = WANTED.get_or_init(|| std::env::var("HUB_GLASS").ok().map(|wanted| wanted == "1"));
    let has_card = || *HAS_CARD.get_or_init(|| window.gpu_specs().is_some_and(|card| !card.is_software_emulated));
    hub_glass::IS_THERE && wanted.unwrap_or_else(|| lets_through(cx) && has_card())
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
    let thin = glass(radius).thick(0.).high(0.);
    either(radius, thin, |cx| cx.style().on_photo)
}

/// The one thing in front of a scene that everything is about: thicker than most [`glass`], with a shadow that lifts it
/// off. Put it in like [`glass`].
pub fn sheet(radius: Pixels) -> impl IntoElement {
    let thick = glass(radius).thick(0.8).high(2.);
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| match has_scene(cx) {
            // It is always night in a scene.
            true => thick.paint_in(bounds, &cx.style().by_night(cx), window, cx),
            false => thick.paint(bounds, window, cx),
        },
    )
    .absolute()
    .inset_0()
}

/// What lifts off a page for as long as somebody needs it, such as the menu on Home. Nothing below it can be read
/// through it. Put it in like [`glass`].
pub fn raised(radius: Pixels) -> Glass {
    glass(radius).thick(0.7)
}

/// Glass if `is_glass`, and paper otherwise.
fn either(radius: Pixels, glass: Glass, is_glass: fn(&App) -> bool) -> impl IntoElement {
    canvas(
        |_, window, _| window.note_native_view_placement(),
        move |bounds, (), window, cx| match is_glass(cx) {
            true => glass.paint(bounds, window, cx),
            false => paint_card(bounds, radius, window, cx),
        },
    )
    .absolute()
    .inset_0()
}

fn paint_card(bounds: Bounds<Pixels>, radius: Pixels, window: &mut Window, cx: &App) {
    let c = &cx.style().colors;
    window.paint_quad(quad(bounds, Corners::all(radius), c.card, px(1.), c.card_border, BorderStyle::Solid));
}

/// What holds things together on a page, where there is nothing to see through glass. Put it in like [`glass`].
pub fn paper(radius: Pixels) -> impl IntoElement {
    canvas(|_, _, _| {}, move |bounds, (), window, cx| paint_card(bounds, radius, window, cx)).absolute().inset_0()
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
