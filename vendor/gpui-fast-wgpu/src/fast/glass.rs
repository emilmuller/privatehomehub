// Added by Private Home Hub, see ../../CHANGES.md.
//! Panes of glass, which blur and bend what the frame has drawn below them.
//!
//! To GPUI a pane is a dynamic texture that nobody writes, so it has its place in the drawing order like any other
//! sprite. `hub_glass` knows what each one is made of and paints it.

use std::ops::Range;

use gpui::{AtlasTextureId, PolychromeSprite, PrimitiveBatch, Scene, ScaledPixels};
use hub_glass::Pane;

use crate::fast::frame::DrawGraph;

pub(crate) fn is_glass(texture_id: AtlasTextureId) -> bool {
    gpui::DynamicTextureId::from_atlas_texture_id(texture_id).is_some()
        && hub_glass::glass_of(texture_id.index).is_some()
}

/// The panes that these sprites are.
pub(crate) fn panes(sprites: &[PolychromeSprite]) -> impl Iterator<Item = Pane> {
    sprites.iter().filter_map(|sprite| {
        let glass = hub_glass::glass_of(sprite.tile.texture_id.index)?;
        let sides = |bounds: &gpui::Bounds<ScaledPixels>| {
            [bounds.left().0, bounds.top().0, bounds.right().0, bounds.bottom().0]
        };
        Some(Pane::new(&glass, sides(&sprite.bounds), sides(&sprite.content_mask.bounds), sprite.opacity))
    })
}

/// Cuts the quads of a scene wherever there is glass above some of them.
///
/// Opaque rectangles are drawn before everything else, the frontmost first. Glass would then show what lies above it,
/// so only those below it come before it, and the others after it.
pub(crate) fn cut(index: usize, graph: &DrawGraph) -> Vec<Range<u32>> {
    let scene = graph.scene(index);
    let mut cuts = Vec::new();
    let (mut quads, mut start) = (0, 0);
    for batch in scene.batches() {
        match batch {
            PrimitiveBatch::Quads(range) => quads += range.len() as u32,
            PrimitiveBatch::PolychromeSprites { texture_id, .. }
                if quads > start && is_seen_through(texture_id, scene, index, graph) =>
            {
                cuts.push(start..quads);
                start = quads;
            }
            _ => {}
        }
    }
    cuts.push(start..scene.quads.len() as u32);
    cuts
}

/// Whether this is glass, or a rounded clip with some glass in it.
fn is_seen_through(texture_id: AtlasTextureId, scene: &Scene, index: usize, graph: &DrawGraph) -> bool {
    if crate::fast::rounded_clip::group(scene, texture_id).is_none() {
        return is_glass(texture_id);
    }
    graph.content(index, texture_id).is_some_and(|content| {
        let scene = graph.scene(content);
        let mut sprites = scene.polychrome_sprites.iter().map(|sprite| sprite.tile.texture_id);
        sprites.any(|texture_id| is_seen_through(texture_id, scene, content, graph))
    })
}
