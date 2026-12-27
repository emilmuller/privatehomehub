//! Every program gets to all disks on these systems.

use std::{io, path::Path};

use crate::Taken;

pub fn connect_disks() -> Vec<Taken> {
    Vec::new()
}

pub fn take_disk(_: &Path) -> io::Result<()> {
    Ok(())
}
