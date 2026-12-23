//! What grows on the far shore.

use std::fmt::Write;

/// Top and bottom of each layer of branches as a share of the height, and how far it reaches.
const TREE_TIERS: [(f64, f64, f64); 4] = [(0.0, 0.34, 0.46), (0.2, 0.58, 0.68), (0.42, 0.8, 0.86), (0.62, 1.0, 1.0)];

pub(super) fn tree(x: f64, y: f64, tall: f64, spread: f64) -> String {
    TREE_TIERS.into_iter().fold(String::new(), |mut path, (top, bottom, half)| {
        let half = half * tall * spread;
        let _ = write!(
            path,
            "M{x:.1} {:.1} L{:.1} {:.1} Q{x:.1} {:.1} {:.1} {:.1}Z ",
            y - tall * (1.0 - top),
            x + half,
            y - tall * (1.0 - bottom),
            y - tall * (1.0 - bottom) + tall * 0.035,
            x - half,
            y - tall * (1.0 - bottom),
        );
        path
    })
}

/// An oval around a point, as part of a path.
pub(super) fn blob(x: f64, y: f64, half_width: f64, half_height: f64) -> String {
    format!(
        "M{:.1} {y:.1} a{half_width:.1} {half_height:.1} 0 1 0 {:.1} 0 a{half_width:.1} {half_height:.1} 0 1 0 {:.1} 0Z ",
        x - half_width,
        half_width * 2.0,
        -half_width * 2.0,
    )
}
