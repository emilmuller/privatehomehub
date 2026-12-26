// Added for Private Home Hub.
//! Writes down which words and icons a window shows, where, and in which color, so that `scripts/contrast.py` can compare
//! them with what is behind them in a picture of the window. Does nothing unless `HUB_TEXTS` names a folder.

use crate::{Bounds, DecorationRun, Hsla, Pixels, Rgba, Window};
use std::{cell::RefCell, fmt::Write, path::PathBuf, sync::LazyLock};

static FOLDER: LazyLock<Option<PathBuf>> = LazyLock::new(|| std::env::var_os("HUB_TEXTS").map(PathBuf::from));

thread_local! {
    /// What the frame that is being drawn shows, one per line.
    static SHOWN: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Only a frame that draws everything anew knows all of it.
pub(crate) fn begin_frame(window: &Window) {
    if FOLDER.is_some() {
        SHOWN.set(window.refreshing.then(String::new));
    }
}

pub(crate) fn end_frame(window: &Window) {
    let Some(folder) = &*FOLDER else { return };
    if let Some(shown) = SHOWN.take() {
        let file = folder.join(format!("{}.tsv", window.handle.window_id().as_u64()));
        if let Err(error) = std::fs::write(&file, shown) {
            log::warn!("{}: {error}", file.display());
        }
    }
}

/// Each run of a line has its own color. The first one with letters stands for all that look the same.
pub(crate) fn note_line(window: &Window, text: &str, runs: &[DecorationRun], bounds: Bounds<Pixels>) {
    if FOLDER.is_none() {
        return;
    }
    let mut colors: Vec<Hsla> = Vec::new();
    for run in runs {
        if !colors.contains(&run.color) {
            colors.push(run.color);
            note(window, "text", text, bounds, run.color);
        }
    }
}

pub(crate) fn note(window: &Window, kind: &str, what: &str, bounds: Bounds<Pixels>, color: Hsla) {
    if FOLDER.is_none() {
        return;
    }
    SHOWN.with_borrow_mut(|shown| {
        let Some(shown) = shown else { return };
        let seen = bounds.intersect(&window.content_mask().bounds);
        if seen.is_empty() || what.trim().is_empty() {
            return;
        }
        let scale = window.scale_factor();
        let Rgba { r, g, b, a } = color.to_rgb();
        let _ = writeln!(
            shown,
            "{kind}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{r:.3}\t{g:.3}\t{b:.3}\t{:.3}\t{}",
            seen.left().0 * scale,
            seen.top().0 * scale,
            seen.right().0 * scale,
            seen.bottom().0 * scale,
            a * window.element_opacity(),
            what.replace(['\n', '\t'], " "),
        );
    });
}
