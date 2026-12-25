//! A pane that bends what is behind it at its edge, out of nothing but pictures that Windows moves and scales itself.
//!
//! Light that comes through a round edge is moved towards the middle, by as much as the edge is steep there. Along a
//! straight side, everything that is equally far from the edge moves equally far, so a strip one pixel wide shows a
//! moved picture. Around a corner it moves towards the middle of that corner, so a thin ring shows a smaller picture.

use windows::{
    Foundation::Size,
    UI::Composition::{
        CompositionBrush, CompositionEffectFactory, CompositionStretch, CompositionSurfaceBrush,
        CompositionVisualSurface, Compositor, ContainerVisual,
    },
};
use windows_core::{HSTRING, Interface, Result};
use windows_numerics::{Vector2, Vector3};

use crate::effects::{factory, flood, given, mixed};

pub struct Shape {
    pub size: (f32, f32),
    pub radius: f32,
    /// How wide the round edge is, how much higher the middle is than the edge, and how thick the edge is.
    pub edge: f32,
    pub height: f32,
    pub base: f32,
}

/// How far light moves towards the middle, `far` from the edge, in glass that slows light down by `index`.
pub fn bend(shape: &Shape, far: f32, index: f32) -> f32 {
    let x = (far / shape.edge).clamp(0.002, 1.);
    let left = 1. - x;
    let round = 1. - left.powi(4);
    let steep = shape.height / shape.edge * left.powi(3) * round.powf(-0.75);
    let falls = steep.atan();
    let turned = falls - (falls.sin() / index).asin();
    (shape.base + shape.height * round.powf(0.25)) * turned.tan()
}

/// Red, green and blue each through glass that bends them a little differently.
pub struct Colors(CompositionEffectFactory);

impl Colors {
    pub fn new(compositor: &Compositor) -> Result<Self> {
        let only = |name: &str, color| {
            mixed(&format!("Only{name}"), [1., 0., 0., 0.], given(name), flood(&format!("Color{name}"), color))
        };
        let red = only("Red", [1., 0., 0., 1.]);
        let green = only("Green", [0., 1., 0., 0.]);
        let blue = only("Blue", [0., 0., 1., 0.]);
        let two = mixed("Two", [0., 1., 1., 0.], red, green);
        Ok(Self(factory(compositor, &mixed("Three", [0., 1., 1., 0.], two, blue))?))
    }
}

/// A picture that is drawn larger or smaller around `middle`, or moved.
struct Look {
    scale: f32,
    offset: (f32, f32),
}

fn look(compositor: &Compositor, surface: &CompositionVisualSurface, look: Look) -> Result<CompositionSurfaceBrush> {
    let brush = compositor.CreateSurfaceBrushWithSurface(surface)?;
    brush.SetStretch(CompositionStretch::None)?;
    brush.SetHorizontalAlignmentRatio(0.)?;
    brush.SetVerticalAlignmentRatio(0.)?;
    brush.SetScale(Vector2 { X: look.scale, Y: look.scale })?;
    brush.SetOffset(Vector2 { X: look.offset.0, Y: look.offset.1 })?;
    Ok(brush)
}

/// `behind` is a picture as large as the pane, and `margin` larger on each side.
pub fn rings(
    compositor: &Compositor,
    shape: &Shape,
    behind: &CompositionVisualSurface,
    margin: f32,
    colors: Option<&Colors>,
    into: &ContainerVisual,
) -> Result<usize> {
    let mut made = 0;
    let (width, height) = shape.size;
    let r = shape.radius;
    let spread = [("Red", 1.47), ("Green", 1.5), ("Blue", 1.535)];
    let mut piece =
        |place: (f32, f32), size: (f32, f32), looks: &dyn Fn(f32) -> Look, clip: Option<(f32, f32, f32)>| {
            let sprite = compositor.CreateSpriteVisual()?;
            sprite.SetOffset(Vector3 { X: place.0, Y: place.1, Z: 0. })?;
            sprite.SetSize(Vector2 { X: size.0, Y: size.1 })?;
            let brush: CompositionBrush = match colors {
                Some(colors) => {
                    let brush = colors.0.CreateBrush()?;
                    for (name, index) in spread {
                        brush.SetSourceParameter(&HSTRING::from(name), &look(compositor, behind, looks(index))?)?;
                    }
                    brush.cast()?
                }
                None => look(compositor, behind, looks(1.5))?.cast()?,
            };
            sprite.SetBrush(&brush)?;
            if let Some((x, y, radius)) = clip {
                let circle = compositor.CreateEllipseGeometry()?;
                circle.SetCenter(Vector2 { X: x, Y: y })?;
                circle.SetRadius(Vector2 { X: radius, Y: radius })?;
                sprite.SetClip(&compositor.CreateGeometricClipWithGeometry(&circle)?)?;
            }
            into.Children()?.InsertAtTop(&sprite)?;
            made += 1;
            Result::Ok(())
        };
    let steps = shape.edge.max(1.) as usize;
    for step in 0..steps {
        let far = step as f32;
        let by = |index: f32| bend(shape, far + 0.5, index);
        let still = |x: f32, y: f32| Look { scale: 1., offset: (-margin - x, -margin - y) };
        // Up, down, left and right.
        if far + 0.5 < r {
            piece((r, far), (width - 2. * r, 1.), &|i| still(r, far + by(i)), None)?;
            piece((r, height - far - 1.), (width - 2. * r, 1.), &|i| still(r, height - far - 1. - by(i)), None)?;
            piece((far, r), (1., height - 2. * r), &|i| still(far + by(i), r), None)?;
            piece((width - far - 1., r), (1., height - 2. * r), &|i| still(width - far - 1. - by(i), r), None)?;
        }
        let ring = r - far;
        if ring <= 0.5 {
            continue;
        }
        for (right, below) in [(false, false), (true, false), (false, true), (true, true)] {
            let middle = (if right { width - r } else { r }, if below { height - r } else { r });
            let place =
                (if right { middle.0 } else { middle.0 - ring }, if below { middle.1 } else { middle.1 - ring });
            // Where light comes from is as far from the middle of the corner as this says.
            let looks = |index: f32| {
                let share = (ring - 0.5 - by(index)) / (ring - 0.5);
                let share = if share.abs() < 0.02 { 0.02 } else { share };
                let at = |middle: f32, place: f32| middle - place - (margin + middle) / share;
                Look { scale: 1. / share, offset: (at(middle.0, place.0), at(middle.1, place.1)) }
            };
            piece(place, (ring, ring), &looks, Some((middle.0 - place.0, middle.1 - place.1, ring)))?;
        }
    }
    Ok(made)
}

pub fn surface(
    compositor: &Compositor,
    of: &windows::UI::Composition::Visual,
    size: Size,
) -> Result<CompositionVisualSurface> {
    let surface = compositor.CreateVisualSurface()?;
    surface.SetSourceVisual(of)?;
    surface.SetSourceSize(Vector2 { X: size.Width, Y: size.Height })?;
    Ok(surface)
}
