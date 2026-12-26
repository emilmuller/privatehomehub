//! Pictures of the scenes that need no graphics card.

use hub_gpu::Picture;
use hub_themes::{Scene, themes};
use image::ImageFormat;

/// The scene of a theme as a small JPEG that is there at once. `examples/small.rs` makes them.
pub fn small(theme: &str) -> Option<&'static [u8]> {
    Some(match theme {
        "earth" => include_bytes!("../pictures/small/earth.jpg"),
        "moon" => include_bytes!("../pictures/small/moon.jpg"),
        "mars" => include_bytes!("../pictures/small/mars.jpg"),
        "northern-lights" => include_bytes!("../pictures/small/northern-lights.jpg"),
        "winter" => include_bytes!("../pictures/small/winter.jpg"),
        "spring" => include_bytes!("../pictures/small/spring.jpg"),
        "summer" => include_bytes!("../pictures/small/summer.jpg"),
        "autumn" => include_bytes!("../pictures/small/autumn.jpg"),
        "christmas" => include_bytes!("../pictures/small/christmas.jpg"),
        "diwali" => include_bytes!("../pictures/small/diwali.jpg"),
        _ => return None,
    })
}

/// A scene for a computer that cannot draw it, or not yet: the photograph as it is, or else the small picture.
pub fn still(scene: &Scene) -> Option<Picture> {
    let photo = match scene {
        Scene::Photo(photo) => crate::photo::file(photo.name),
        _ => None,
    };
    let file = match photo {
        Some(photo) => photo,
        None => small(themes().iter().find(|theme| theme.scene == *scene)?.id)?.into(),
    };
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
    fn every_theme_with_a_scene_has_one() {
        for theme in themes() {
            assert_eq!(small(theme.id).is_some(), theme.scene != Scene::None, "{}", theme.id);
            assert_eq!(still(&theme.scene).is_some(), theme.scene != Scene::None, "{}", theme.id);
        }
    }
}
