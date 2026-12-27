//! What things lie on. What floats is glass: it blurs and bends what is behind it, whatever that is, and is always calm
//! enough for the words on it. What belongs to a page is paper.
//!
//! `hub_glass` paints the glass. Where it can't, or where somebody has turned transparency off in their system, there is
//! paper in its place, so nothing may depend on seeing through.

use std::sync::LazyLock;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, BorderStyle, Bounds, BoxShadow, Corners, DevicePixels, DynamicTexture, ElementId, Hsla, Pixels, Point, Rgba,
    Window, black, canvas, div, fill, px, quad, size, white,
};
use hub_glass::{Arrow, Behind, Edge, Light, Range, Shadow, Side, Through};

use crate::{ActiveStyle, Effects, Style, effects, motion::blend, system::lets_through, window::mark};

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
    is_wordless: bool,
    touch: Option<Touch>,
    points_at: Option<Bounds<Pixels>>,
}

/// The edge of all glass, which gets narrower where that is small. Measured on a widget of macOS 27.
const EDGE: Edge = Edge { width: 16., most: 0.4, bends: 20., apart: 0.06, shine: 1. };
/// A lens is hollow, so that what is behind it looks smaller. Measured on the switch of macOS 27 while it's pressed.
const LENS: Edge = Edge { width: 12., most: 0.75, bends: -8.5, apart: 0., shine: 1. };

/// How far an arrow reaches out of the glass, and how much room it needs to each side of its tip, compared with that.
/// Measured on a popover of macOS 27.
const ARROW: f32 = 10.5;
const BESIDE_ARROW: f32 = 1.5;

/// Where somebody touches the glass, from its upper left corner, and how much, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub at: Point<Pixels>,
    pub much: f32,
}

/// A pane with corners this round.
pub fn glass(radius: impl Into<Pixels>) -> Glass {
    let corners = Corners::all(radius.into());
    Glass {
        corners,
        thickness: 0.5,
        height: 1.,
        tint: None,
        is_clear: false,
        is_wordless: false,
        touch: None,
        points_at: None,
    }
}

/// The clearest there is for words that lie on a photo: one recognizes what is behind it, and its edge bends that like a
/// thick lens. As the widgets of macOS.
pub fn clear_glass(radius: impl Into<Pixels>) -> Glass {
    glass(radius).thick(0.).high(0.)
}

/// Clearer still, for a bar that has only icons on it. It leaves more of the light and all colors of what is behind it,
/// because nobody has to read anything there. As the Dock of macOS.
pub fn dock_glass(radius: impl Into<Pixels>) -> Glass {
    Glass { is_wordless: true, ..clear_glass(radius) }
}

/// For buttons that float over a page, such as those of a toolbar. What belongs together shares one.
pub fn capsule(radius: impl Into<Pixels>) -> Glass {
    glass(radius).thick(0.3).high(0.3)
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

    /// A lens without any blur, for something small that lies over what it is about, such as the knob of a switch while
    /// somebody holds it. It has no words on it.
    pub fn clear(mut self) -> Self {
        self.is_clear = true;
        self
    }

    /// Light that spreads from where somebody touches it.
    pub fn touched(mut self, touch: impl Into<Option<Touch>>) -> Self {
        self.touch = touch.into().filter(|touch| touch.much > 0.);
        self
    }

    /// With an arrow to this place in the window, out of the edge that faces it: from what floats to the button that opened
    /// it. It needs a gap of 12 between the two, and is shorter in a smaller one.
    pub fn points_at(mut self, place: impl Into<Option<Bounds<Pixels>>>) -> Self {
        self.points_at = place.into();
        self
    }

    /// The arrow of a pane that is here.
    fn arrow(&self, pane: Bounds<Pixels>) -> Option<Arrow> {
        let place = self.points_at?;
        let gaps = [
            (Side::Top, pane.top() - place.bottom()),
            (Side::Right, place.left() - pane.right()),
            (Side::Bottom, place.top() - pane.bottom()),
            (Side::Left, pane.left() - place.right()),
        ];
        let (side, gap) = gaps.into_iter().max_by(|(_, one), (_, other)| one.as_f32().total_cmp(&other.as_f32()))?;
        let high = gap.as_f32().min(ARROW);
        let round = self.corners;
        let (at, long, before, after) = match side {
            Side::Top => (place.center().x - pane.left(), pane.size.width, round.top_left, round.top_right),
            Side::Bottom => (place.center().x - pane.left(), pane.size.width, round.bottom_left, round.bottom_right),
            Side::Left => (place.center().y - pane.top(), pane.size.height, round.top_left, round.bottom_left),
            Side::Right => (place.center().y - pane.top(), pane.size.height, round.top_right, round.bottom_right),
        };
        let beside = high * BESIDE_ARROW;
        let (first, last) = (before.as_f32() + beside, (long - after).as_f32() - beside);
        // What the renderer knows about a pane is made again when the arrow is somewhere else on it. So a pane that moves
        // together with its place has to come out the same each time.
        let even = |length: f32| (length * 8.).round() / 8.;
        // Without any room it would be a dent in the edge.
        let is_there = high >= 3. && first <= last;
        is_there.then(|| Arrow { side, at: even(at.as_f32().clamp(first, last)), high: even(high) })
    }

    /// What the renderer needs to know, on a screen with this many pixels for each of ours.
    fn material(&self, pane: Bounds<Pixels>, unit: f32, style: &Style) -> hub_glass::Glass {
        let c = &style.colors;
        let thick = self.thickness;
        // The numbers are from macOS 27. There, 0 is the Dock, 0.3 a button in a toolbar, and 0.7 a menu.
        let between = |thin: f32, whole: f32| thin + (whole - thin) * thick;
        let way = |from: f32, to: f32| ((thick - from) / (to - from)).clamp(0., 1.);
        // From the clearest glass to that of buttons a lot changes, and not much after that: up to 0.6, which is what a
        // popover has, and from there to a dialog.
        let (clear, popover, dialog) = (1. - way(0., 0.3), way(0.3, 0.6), way(0.6, 1.));
        // White and black ones have to do with what is behind them, so they are a little like the page.
        let ground = Hsla { a: 1., ..c.flyout };
        let share = if self.is_clear { 0.06 } else { between(0.2, 0.75) * (1. - clear) };
        let tint = match self.tint {
            // As much color as was asked for, whatever is behind.
            Some(tint) => blend(ground, Hsla { a: 1., ..tint }, tint.a).opacity(share + (1. - share) * tint.a * 0.7),
            None if self.is_clear => white().opacity(share),
            // At night light comes from the glass itself, see `through`.
            None if style.dark => ground.opacity(0.),
            None => ground.opacity(share),
        };
        let range = match (self.is_clear || self.is_wordless, self.tint.is_some(), style.dark) {
            (true, ..) => Range::Whole,
            // Its words have a color of their own, that goes with the tint.
            (_, true, true) => Range::AtMost(0.1),
            (_, true, false) => Range::Whole,
            (_, false, true) => Range::AtMost(0.16 - 0.04 * clear - 0.06 * popover - 0.02 * dialog),
            (_, false, false) => Range::AtLeast(between(0.4, 1.1).min(0.8)),
        };
        let corners = self.corners.map(|corner| corner.as_f32() * unit);
        let through = match self.is_clear {
            true => Through::vivid(1.05),
            // Measured over black, grey, white and all colors of the rainbow.
            false if self.is_wordless && style.dark => Through { light: 0.64, color: [1.1; 3], toward: 0.24 },
            false if self.is_wordless => Through { light: 0.75, color: [1.25; 3], toward: 0.6 },
            // Measured over black, two grays, water and a sky: it is lighter than all of them, so that one sees the glass,
            // and leaves most of the difference between them. The clearest has less light to hold a color, so the same color
            // would look much stronger there.
            false if style.dark => {
                let light = 0.8 - 0.35 * clear - 0.25 * dialog;
                // What it makes of black.
                let least = 0.133 + 0.016 * popover;
                let toward = least / (1. - light) * (1. - clear) + 0.22 * clear;
                Through { light, color: [1.23 - 0.71 * clear - 0.13 * popover - 0.3 * dialog; 3], toward }
            }
            false => Through { light: 0.42 + 0.31 * clear, color: [0.95 + 0.4 * clear; 3], toward: 1. - 0.45 * clear },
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
        // What floats has a line all around, a button only a faint one, and a darker one at its sides, where no light falls
        // on its edge.
        let floats = ((self.height - 0.3) / 0.7).clamp(0., 1.);
        let (outline, sides) = match style.dark {
            true => (0.75 * floats, 0.5 + 0.1 * clear),
            false => (0.08 + 0.14 * floats, 0.18 + 0.42 * clear),
        };
        hub_glass::Glass {
            behind: Behind::Drawn,
            unit,
            corners: [corners.top_left, corners.top_right, corners.bottom_right, corners.bottom_left],
            blur: if self.is_clear { 0. } else { (2.5 + 38. * thick * thick) * unit },
            tint: parts(tint),
            ground: parts(ground),
            range,
            through,
            edge: if self.is_clear { LENS } else { EDGE }.times(unit),
            outline,
            sides,
            shadow: self.shadow(unit, style.dark),
            light,
            arrow: self.arrow(pane).map(|arrow| arrow.times(unit)),
        }
    }

    fn shadow(&self, unit: f32, is_dark: bool) -> Shadow {
        // Measured on macOS 27 around a button, a menu or a popover, and an alert: how far down, how soft and how dark.
        let (menu, alert) = if is_dark { (0.27, 0.5) } else { (0.23, 0.22) };
        let shadows = [(0., [2., 6., 0.]), (0.3, [3., 7., 0.03]), (1., [4.5, 8.2, menu]), (2., [18., 17., alert])];
        let height = self.height.min(2.);
        let above = shadows.iter().position(|(above, _)| *above >= height).unwrap_or(0).max(1);
        let ((low, from), (high, to)) = (shadows[above - 1], shadows[above]);
        let share = (height - low) / (high - low);
        let [down, blur, dark] = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * share);
        Shadow { down: down * unit, blur: blur * unit, dark }
    }

    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let style = &cx.style();
        if !is_glass(window, cx) {
            return self.paint_paper(bounds, style, window);
        }
        // Something that has left its window lies on nothing that can be seen here. It gets the ground of the window, which
        // is what glass this thick would show anyway.
        let is_beyond = window.beyond_window_area().is_some();
        let mut material = self.material(bounds, window.scale_factor(), style);
        if is_beyond && !self.is_clear {
            // What is drawn beyond a window gets as much room as gpui knows about, and it doesn't know about the shadow that
            // belongs to the glass.
            material.shadow.dark = 0.;
            self.paint_shadow(bounds, style, window);
            let [r, g, b, a] = material.tint;
            material.tint = parts(blend(Hsla { a: 1., ..style.colors.window }, Rgba { r, g, b, a: 1. }.into(), a));
        }
        if !bends(window, cx) {
            material.edge = Edge { bends: 0., apart: 0., ..material.edge };
        }
        if is_beyond {
            material.behind = Behind::Nothing;
        }
        paint_material(material, bounds, window);
    }

    /// The shadow as gpui draws it, for what one doesn't see through.
    fn paint_shadow(&self, bounds: Bounds<Pixels>, style: &Style, window: &mut Window) {
        let Shadow { down, blur, dark } = self.shadow(1., style.dark);
        let shadow = BoxShadow::new(px(0.), px(down), black().opacity(dark)).blur_radius(px(blur));
        window.paint_drop_shadows(bounds, self.corners, &[shadow]);
    }

    /// The same without anything to see through it.
    fn paint_paper(self, bounds: Bounds<Pixels>, style: &Style, window: &mut Window) {
        let c = &style.colors;
        if self.is_clear {
            let edge = white().opacity(0.3);
            return window.paint_quad(quad(bounds, self.corners, c.selected, px(1.), edge, BorderStyle::Solid));
        }
        let ground = Hsla { a: 1., ..c.flyout };
        let color = match self.tint {
            Some(tint) => blend(ground, Hsla { a: 1., ..tint }, tint.a),
            None => ground,
        };
        if hub_glass::IS_THERE && self.arrow(bounds).is_some() {
            // Only glass has arrows, so this is glass that nobody can see through and that doesn't shine.
            let glass = self.material(bounds, window.scale_factor(), style);
            let (behind, tint, edge) = (Behind::Nothing, parts(color), Edge::default());
            paint_material(hub_glass::Glass { behind, tint, edge, ..glass }, bounds, window);
        } else {
            self.paint_shadow(bounds, style, window);
            window.paint_quad(quad(bounds, self.corners, color, px(1.), c.flyout_border, BorderStyle::Solid));
        }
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

/// Whether glass is glass here, or paper: people can turn off transparency in their system and effects in the app, and a
/// computer without a graphics card has better things to do than to blur.
pub fn is_glass(window: &Window, cx: &App) -> bool {
    hub_glass::IS_THERE && wanted().unwrap_or_else(|| lets_through(cx) && effects(window, cx) != Effects::Off)
}

/// Whether its edge bends what is behind it, and it doesn't only frost that.
fn bends(window: &Window, cx: &App) -> bool {
    wanted().unwrap_or_else(|| effects(window, cx) == Effects::All)
}

/// What `HUB_GLASS` says, for trying out either: `1` for all there is to glass, and `0` for paper.
fn wanted() -> Option<bool> {
    static WANTED: LazyLock<Option<bool>> = LazyLock::new(|| Some(std::env::var("HUB_GLASS").ok()? == "1"));
    *WANTED
}

/// A thin pane in front of a picture, for what belongs together there. Put it in like [`glass`]. Where there
/// is no picture it is paper.
pub fn pane(radius: Pixels) -> impl IntoElement {
    let thin = glass(radius).thick(0.).high(0.);
    either(radius, thin, |cx| cx.style().on_photo)
}

/// The one thing in front of a picture that everything is about: thicker than most [`glass`], with a shadow that lifts
/// it off. Put it in like [`glass`].
pub fn sheet(radius: Pixels) -> Glass {
    glass(radius).thick(0.8).high(2.)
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
    window.paint_quad(fill(bounds, cx.style().colors.card).corner_radii(radius));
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
