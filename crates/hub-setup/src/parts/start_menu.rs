//! A shortcut for each part, in a folder of the Start menu of Windows.

use std::{
    io,
    path::{Path, PathBuf},
};

use super::Part;
use crate::windows::{Shortcut, start_folder};

pub fn folder() -> io::Result<PathBuf> {
    start_folder()
}

/// Windows shows the name of the file.
pub fn file(name: &str, _: &Part) -> String {
    format!("{name}.lnk")
}

pub fn write(path: &Path, part: &Part, app: &Path) -> io::Result<()> {
    let shortcut = Shortcut {
        program: app,
        arguments: &part.arguments.join(" "),
        about: &part.about,
        id: &part.id,
        icon: Some(&part.icon),
    };
    shortcut.save(path)
}
