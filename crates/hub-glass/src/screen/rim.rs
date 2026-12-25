//! The round edge of a window, which bends the screen behind it, out of nothing but pictures that Windows moves and
//! scales.
//!
//! Light that comes through a round edge moves towards the middle, by as much as the edge is steep there. Along a straight
//! side, everything that is equally far from the edge moves equally far, so a strip one pixel wide shows a picture that
//! is moved. Around a corner it moves towards the middle of the corner, so a thin ring shows a picture that is smaller.
//! That is exact for every pixel, as if a shader did it.

use windows::{
    UI::Composition::{
        CompositionEffectFactory, CompositionStretch, CompositionSurfaceBrush, CompositionVisualSurface, Compositor,
        ContainerVisual, Visual,
    },
    core::{HSTRING, Result},
};
use windows_numerics::{Vector2, Vector3};

use super::effects::{factory, flood, given, mixed};
use crate::{Edge, INDEX};

/// Red, green and blue each through glass that slows them down a little differently.
pub struct Colors(CompositionEffectFactory);

const PARTS: [(&str, f32); 3] = [("Red", -0.5), ("Green", 0.), ("Blue", 0.5)];

impl Colors {
    pub fn new(compositor: &Compositor) -> Result<Self> {
        let [red, green, blue] = [[1., 0., 0., 1.], [0., 1., 0., 1.], [0., 0., 1., 1.]];
        let only = |(name, _): (&str, f32), color| {
            mixed(&format!("Only{name}"), [1., 0., 0., 0.], given(name), flood(&format!("Color{name}"), color))
        };
        let sum = |name, a, b| mixed(name, [0., 1., 1., 0.], a, b);
        let two = sum("Two", only(PARTS[0], red), only(PARTS[1], green));
        Ok(Self(factory(compositor, &sum("Three", two, only(PARTS[2], blue)))?))
    }

    pub fn effect(&self) -> &CompositionEffectFactory {
        &self.0
    }
}

/// Where something is from one side to the other: at the start, at the end, or all along.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Start,
    End,
    Along,
}

/// One side or one corner. It has its own picture of what is near, so that it only has to be moved when the window
/// changes its size.
struct Part {
    at: [At; 2],
    near: CompositionVisualSurface,
}

pub struct Rim {
    pub all: ContainerVisual,
    parts: Vec<Part>,
    radius: f32,
    /// How far from the edge something may be that the rim shows.
    reach: f32,
}

/// Moves and scales a picture for one color of light.
type Look<'a> = &'a dyn Fn(f32) -> (f32, Vector2);

impl Rim {
    /// `behind` is what is seen through the window, from its upper left corner on. Lengths are in pixels.
    pub fn new(compositor: &Compositor, colors: &Colors, behind: &Visual, radius: f32, edge: &Edge) -> Result<Self> {
        let all = compositor.CreateContainerVisual()?;
        all.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
        let reach = (radius.max(edge.width) + edge.bend(0., INDEX) + 2.).ceil();
        let mut parts = Vec::new();
        for at in [
            [At::Along, At::Start],
            [At::Along, At::End],
            [At::Start, At::Along],
            [At::End, At::Along],
            [At::Start, At::Start],
            [At::End, At::Start],
            [At::Start, At::End],
            [At::End, At::End],
        ] {
            let near = compositor.CreateVisualSurface()?;
            near.SetSourceVisual(behind)?;
            parts.push(Part { at, near });
        }
        let rim = Self { all, parts, radius, reach };
        for part in &rim.parts {
            // From the outside to the inside, because each ring lies on the ones around it.
            for step in 0..edge.width.min(radius) as usize {
                rim.piece(compositor, colors, part, edge, step as f32)?;
            }
        }
        Ok(rim)
    }

    /// Fits all of it to a window of this size.
    pub fn fit(&self, size: Vector2) -> Result<()> {
        for part in &self.parts {
            let along = |at, whole: f32| match at {
                At::Start => (0., self.reach),
                At::End => (whole - self.reach, self.reach),
                At::Along => (self.radius, (whole - 2. * self.radius).max(1.)),
            };
            let ((x, width), (y, height)) = (along(part.at[0], size.X), along(part.at[1], size.Y));
            part.near.SetSourceOffset(Vector2 { X: x, Y: y })?;
            part.near.SetSourceSize(Vector2 { X: width, Y: height })?;
        }
        Ok(())
    }

    /// What is this far from the edge.
    fn piece(&self, compositor: &Compositor, colors: &Colors, part: &Part, edge: &Edge, far: f32) -> Result<()> {
        let bend = |spread: f32| edge.bend(far + 0.5, INDEX + spread * edge.apart);
        let (radius, reach, ring) = (self.radius, self.reach, self.radius - far);
        // Where the piece is and how large, in its own length and as a share of the window.
        let along = |at| match (at, part.at.contains(&At::Along)) {
            (At::Along, _) => (radius, 0., -2. * radius, 1.),
            (At::Start, true) => (far, 0., 1., 0.),
            (At::End, true) => (-far - 1., 1., 1., 0.),
            (At::Start, false) => (far, 0., ring, 0.),
            (At::End, false) => (-radius, 1., ring, 0.),
        };
        let [(left, left_share, width, width_share), (top, top_share, height, height_share)] = part.at.map(along);
        let sprite = compositor.CreateSpriteVisual()?;
        sprite.SetOffset(Vector3 { X: left, Y: top, Z: 0. })?;
        sprite.SetRelativeOffsetAdjustment(Vector3 { X: left_share, Y: top_share, Z: 0. })?;
        sprite.SetSize(Vector2 { X: width, Y: height })?;
        sprite.SetRelativeSizeAdjustment(Vector2 { X: width_share, Y: height_share })?;

        if part.at.contains(&At::Along) {
            self.paint(compositor, colors, part, &sprite, &|spread| {
                let moved = |at| match at {
                    At::Start => -far - bend(spread),
                    At::End => far + 1. + bend(spread) - reach,
                    At::Along => 0.,
                };
                (1., Vector2 { X: moved(part.at[0]), Y: moved(part.at[1]) })
            })?;
        } else {
            self.paint(compositor, colors, part, &sprite, &|spread| {
                // How far from the middle of the corner light comes from, for what is seen this far from it.
                let share = (ring - 0.5 - bend(spread)) / (ring - 0.5);
                let share = if share.abs() < 0.02 { 0.02 } else { share };
                let moved = |at| match at {
                    At::Start => ring - radius / share,
                    _ => -(reach - radius) / share,
                };
                (1. / share, Vector2 { X: moved(part.at[0]), Y: moved(part.at[1]) })
            })?;
            let middle = |at| if at == At::Start { ring } else { 0. };
            let circle = compositor.CreateEllipseGeometry()?;
            circle.SetCenter(Vector2 { X: middle(part.at[0]), Y: middle(part.at[1]) })?;
            circle.SetRadius(Vector2 { X: ring, Y: ring })?;
            sprite.SetClip(&compositor.CreateGeometricClipWithGeometry(&circle)?)?;
        }
        self.all.Children()?.InsertAtTop(&sprite)
    }

    fn paint(
        &self,
        compositor: &Compositor,
        colors: &Colors,
        part: &Part,
        sprite: &windows::UI::Composition::SpriteVisual,
        look: Look,
    ) -> Result<()> {
        let brush = colors.0.CreateBrush()?;
        for (name, spread) in PARTS {
            let picture = as_it_is(compositor, &part.near)?;
            let (scale, offset) = look(spread);
            picture.SetScale(Vector2 { X: scale, Y: scale })?;
            picture.SetOffset(offset)?;
            brush.SetSourceParameter(&HSTRING::from(name), &picture)?;
        }
        sprite.SetBrush(&brush)
    }
}

/// A picture that begins in the upper left corner and is as large as it is.
pub fn as_it_is(compositor: &Compositor, picture: &CompositionVisualSurface) -> Result<CompositionSurfaceBrush> {
    let brush = compositor.CreateSurfaceBrushWithSurface(picture)?;
    brush.SetStretch(CompositionStretch::None)?;
    brush.SetHorizontalAlignmentRatio(0.)?;
    brush.SetVerticalAlignmentRatio(0.)?;
    Ok(brush)
}
