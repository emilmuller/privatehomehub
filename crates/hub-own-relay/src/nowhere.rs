//! For systems that nobody rents a server with. The relay runs there, but not as a service.

use anyhow::bail;

use crate::Wishes;

const ONLY_ON_LINUX: &str = "The relay can only be installed on Linux";

pub async fn install(_: &Wishes) -> anyhow::Result<()> {
    bail!(ONLY_ON_LINUX)
}

pub fn address() -> anyhow::Result<()> {
    bail!(ONLY_ON_LINUX)
}

pub fn uninstall() -> anyhow::Result<()> {
    bail!(ONLY_ON_LINUX)
}

pub fn secret() -> anyhow::Result<String> {
    bail!(ONLY_ON_LINUX)
}
