use std::path::Path;

use hub_protocol::Era;

use crate::settings;

/// Not with the secrets, because those come back with a restore. This is how everyone notices that there was one.
pub const FILE: &str = "era.json";

/// The era that the hub in this folder is in. A new hub begins its first one.
pub fn era(data: &Path) -> anyhow::Result<Era> {
    if data.join(FILE).exists() {
        return settings::read(data, FILE);
    }
    let first = Era::first();
    settings::save(&first, data, FILE)?;
    Ok(first)
}
