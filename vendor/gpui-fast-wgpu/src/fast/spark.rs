// Added by Private Home Hub, see ../../CHANGES.md.
//! The assistant's icon, which is drawn anew for every frame.
//!
//! To GPUI it is a dynamic texture that nobody writes, so it has its place in the drawing order like any other sprite.
//! `hub_glass::spark` knows how it looks right now and draws it.

use gpui::{AtlasTextureId, Bounds, DynamicTextureId, PolychromeSprite, ScaledPixels};
use hub_glass::spark::{Drawn, drawn};

pub(crate) fn is_spark(texture_id: AtlasTextureId) -> bool {
    DynamicTextureId::from_atlas_texture_id(texture_id).is_some() && hub_glass::spark::is_spark(texture_id.index)
}

/// What is to be drawn for these sprites.
pub(crate) fn sparks(sprites: &[PolychromeSprite]) -> impl Iterator<Item = Drawn> {
    sprites.iter().filter_map(|sprite| {
        let sides =
            |bounds: &Bounds<ScaledPixels>| [bounds.left().0, bounds.top().0, bounds.right().0, bounds.bottom().0];
        let texture = sprite.tile.texture_id.index;
        drawn(texture, sides(&sprite.bounds), sides(&sprite.content_mask.bounds), sprite.opacity)
    })
}
