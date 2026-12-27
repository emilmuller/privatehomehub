//! What `build.rs` packs and the programs unpack. Both of them have this file.

use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub struct Licenses {
    /// Our own first, then by name.
    pub works: Vec<Work>,
    /// Each text once, although most of them belong to many works.
    pub texts: Vec<String>,
}

/// Something that is part of our programs, mostly made by others.
#[derive(Serialize, Deserialize)]
pub struct Work {
    pub name: String,
    pub version: Option<String>,
    /// Who made it, as far as they say so.
    pub by: Option<String>,
    /// The way SPDX writes it, such as `MIT OR Apache-2.0`.
    pub license: String,
    /// Where its source code is.
    pub source: Option<String>,
    /// Where they are in [`Licenses::texts`].
    pub texts: Vec<usize>,
}
