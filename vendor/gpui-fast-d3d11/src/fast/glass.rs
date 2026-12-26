// Added by Private Home Hub, see ../../CHANGES.md.
//! Panes of glass, which blur and bend what the frame has drawn below them.
//!
//! To GPUI a pane is a dynamic texture that nobody writes, so it has its place in the drawing order like any other
//! sprite. `hub_glass` knows what each one is made of and paints it.

use std::ops::Range;

use gpui::{AtlasTextureId, Bounds, DynamicTextureId, PolychromeSprite, PrimitiveBatch, ScaledPixels, Scene};
use hub_glass::Pane;

use crate::fast::rounded_clip;

pub(crate) fn is_glass(texture_id: AtlasTextureId) -> bool {
    DynamicTextureId::from_atlas_texture_id(texture_id).is_some() && hub_glass::glass_of(texture_id.index).is_some()
}

/// The panes that these sprites are.
pub(crate) fn panes(sprites: &[PolychromeSprite]) -> impl Iterator<Item = Pane> {
    sprites.iter().filter_map(|sprite| {
        let glass = hub_glass::glass_of(sprite.tile.texture_id.index)?.times(sprite.scale());
        let sides =
            |bounds: &Bounds<ScaledPixels>| [bounds.left().0, bounds.top().0, bounds.right().0, bounds.bottom().0];
        Some(Pane::new(&glass, sides(&sprite.bounds), sides(&sprite.content_mask.bounds), sprite.opacity))
    })
}

/// These sprites, if they are glass that sees the same as the panes before it. Panes with the same place in the drawing
/// order don't overlap.
pub(crate) fn goes_with(batch: &PrimitiveBatch, order: u32, scene: &Scene) -> bool {
    matches!(batch, PrimitiveBatch::PolychromeSprites { texture_id, range }
        if scene.polychrome_sprites[range.start].order == order && is_glass(*texture_id))
}

/// Quads of a scene, and the first of its batches that those that are opaque can come before.
pub(crate) struct Cut {
    pub from: usize,
    pub quads: Range<u32>,
}

/// Cuts the quads of a scene wherever there is glass.
///
/// Opaque rectangles are drawn before everything else, the frontmost first. Glass would then show what lies above it, so
/// only those below it come before it, and the others after it.
pub(crate) fn cut(scene: &Scene) -> Vec<Cut> {
    let mut cuts = Vec::new();
    let (mut quads, mut start, mut from) = (0, 0, 0);
    for (at, batch) in scene.batches().enumerate() {
        match batch {
            PrimitiveBatch::Quads(range) => quads += range.len() as u32,
            PrimitiveBatch::PolychromeSprites { texture_id, .. } if is_seen_through(texture_id, scene) => {
                if quads > start {
                    cuts.push(Cut { from, quads: start..quads });
                }
                (start, from) = (quads, at + 1);
            }
            _ => {}
        }
    }
    cuts.push(Cut { from, quads: start..scene.quads.len() as u32 });
    cuts
}

/// Whether there is any glass in a scene.
pub(crate) fn is_in(scene: &Scene) -> bool {
    scene.polychrome_sprites.iter().any(|sprite| is_seen_through(sprite.tile.texture_id, scene))
}

/// Whether this is glass, or a rounded clip with some glass in it.
fn is_seen_through(texture_id: AtlasTextureId, scene: &Scene) -> bool {
    match rounded_clip::group(scene, texture_id) {
        Some(group) => group.content.scene().is_some_and(is_in),
        None => is_glass(texture_id),
    }
}
