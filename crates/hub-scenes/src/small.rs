//! Pictures of the scenes that need no graphics card.

use hub_gpu::Picture;
use hub_protocol::background::Scene;
use image::ImageFormat;

/// A scene as a small JPEG that is there at once. `examples/small.rs` makes them.
pub fn small(scene: Scene) -> &'static [u8] {
    match scene {
        Scene::Earth => include_bytes!("../pictures/small/earth.jpg"),
        Scene::Moon => include_bytes!("../pictures/small/moon.jpg"),
        Scene::Mars => include_bytes!("../pictures/small/mars.jpg"),
        Scene::NorthernLights => include_bytes!("../pictures/small/northern-lights.jpg"),
        Scene::SnowyChurch => include_bytes!("../pictures/small/snowy-church.jpg"),
        Scene::WinterForest => include_bytes!("../pictures/small/winter-forest.jpg"),
        Scene::CherryBlossoms => include_bytes!("../pictures/small/cherry-blossoms.jpg"),
        Scene::Lofoten => include_bytes!("../pictures/small/lofoten.jpg"),
        Scene::BeechForest => include_bytes!("../pictures/small/beech-forest.jpg"),
        Scene::Udaipur => include_bytes!("../pictures/small/udaipur.jpg"),
    }
}

/// A scene for a computer that cannot draw it, or not yet: the photograph as it is, or else the small picture.
pub fn still(scene: Scene) -> Option<Picture> {
    let photo = crate::photo::file(scene.id()).filter(|_| crate::photo::Photo::of(scene).is_some());
    let file = photo.unwrap_or_else(|| small(scene).into());
    let mut picture = image::load_from_memory_with_format(&file, ImageFormat::Jpeg).ok()?.into_rgba8();
    // Blue comes first in a window.
    picture.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    let size = picture.dimensions();
    Some(Picture { size, bytes: picture.into_raw(), stride: size.0 * 4 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_has_one() {
        for scene in Scene::ALL {
            assert!(still(scene).is_some(), "{}", scene.id());
        }
    }
}
