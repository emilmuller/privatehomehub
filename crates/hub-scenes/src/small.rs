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

#[cfg(test)]
mod tests {
    use hub_themes::{Scene, themes};

    use super::*;

    #[test]
    fn every_theme_with_a_scene_has_one() {
        for theme in themes() {
            assert_eq!(small(theme.id).is_some(), theme.scene != Scene::None, "{}", theme.id);
        }
    }
}
