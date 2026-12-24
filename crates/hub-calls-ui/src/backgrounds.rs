//! The pictures of their own that somebody can have behind them in calls. The app keeps a copy of each, so that it does
//! not matter what becomes of the file they chose.

use std::{fs, io, path::PathBuf, time::SystemTime};

use hub_media::MediaError;
use image::imageops::FilterType;
use uuid::Uuid;

/// Larger than this is more than others ever see.
const WIDEST: u32 = 1920;
const HIGHEST: u32 = 1200;
/// Next to each picture there is a small one with this in front of its name.
const SMALL: &str = "small-";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Background {
    pub picture: PathBuf,
    pub thumbnail: PathBuf,
}

fn folder() -> io::Result<PathBuf> {
    let folder = hub_app::folder().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
    Ok(folder.join("backgrounds"))
}

/// All of them, the first one that was added first.
pub fn all() -> Vec<Background> {
    let Ok(files) = folder().and_then(fs::read_dir) else { return Vec::new() };
    let mut all: Vec<(SystemTime, Background)> = files
        .flatten()
        .filter_map(|file| {
            let name = file.file_name().into_string().ok()?;
            let thumbnail = file.path().with_file_name(format!("{SMALL}{name}"));
            let is_whole = !name.starts_with(SMALL) && thumbnail.exists();
            let added = file.metadata().and_then(|it| it.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            is_whole.then(|| (added, Background { picture: file.path(), thumbnail }))
        })
        .collect();
    all.sort_by_key(|(added, _)| *added);
    all.into_iter().map(|(_, background)| background).collect()
}

/// Copies a picture. This takes a moment.
pub fn add(file: PathBuf) -> Result<Background, MediaError> {
    let picture = hub_media::open(&fs::read(file)?)?;
    let folder = folder()?;
    fs::create_dir_all(&folder)?;
    let name = format!("{}.jpg", Uuid::new_v4());
    let background = Background { picture: folder.join(&name), thumbnail: folder.join(format!("{SMALL}{name}")) };
    let sizes = [(&background.picture, WIDEST, HIGHEST), (&background.thumbnail, 320, 200)];
    for (file, width, height) in sizes {
        let is_smaller = picture.width() <= width && picture.height() <= height;
        let fitting = if is_smaller { picture.clone() } else { picture.resize(width, height, FilterType::Lanczos3) };
        fs::write(file, hub_media::jpeg(&hub_media::on_white(fitting), 90)?)?;
    }
    Ok(background)
}

pub fn remove(background: &Background) {
    for file in [&background.picture, &background.thumbnail] {
        if let Err(error) = fs::remove_file(file) {
            tracing::warn!(%error, "a background could not be removed");
        }
    }
}
