//! How somebody likes to look at each place, and the folders they keep at hand. Stays on this computer.

use std::{collections::HashMap, fs, path::PathBuf, time::Duration};

use gpui_kit::{App, Context, Entity, Task};
use hub_app::{keep, own_folder};
use hub_views::files::{order::Column, places::Where};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Huge,
    Large,
    Small,
    Details,
}

impl View {
    /// From the largest to the smallest.
    pub const ALL: [Self; 4] = [Self::Huge, Self::Large, Self::Small, Self::Details];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub view: View,
    /// `None` is the order in which they were found.
    pub by: Option<Column>,
    pub down: bool,
}

impl Look {
    fn usual(place: &Where) -> Self {
        match place {
            Where::Top(_) | Where::Folder(_) => Self { view: View::Large, by: Some(Column::Name), down: false },
            Where::Recent | Where::Trash => Self { view: View::Details, by: Some(Column::Added), down: true },
            Where::Found(_) => Self { view: View::Details, by: None, down: false },
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    looks: HashMap<String, Look>,
    widths: HashMap<Column, f32>,
    pinned: Vec<Uuid>,
    aside: bool,
    /// Whether somebody wants what is known about a photo next to it.
    photo_details: Option<bool>,
    /// How loud videos are, from 0 to 1, and whether they are silent for now.
    loudness: Option<f32>,
    muted: bool,
}

pub struct Habits {
    kept: Kept,
    saving: Option<Task<()>>,
}

impl Habits {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let read = || serde_json::from_slice(&fs::read(file(cx)?).ok()?).ok();
            Self { kept: read().unwrap_or_default(), saving: None }
        })
    }

    pub fn look(&self, place: &Where) -> Look {
        self.kept.looks.get(&place.key()).copied().unwrap_or_else(|| Look::usual(place))
    }

    pub fn set_look(&mut self, place: &Where, look: Look, cx: &mut Context<Self>) {
        // Only what is not as usual, so that this does not grow with every folder.
        if look == Look::usual(place) {
            self.kept.looks.remove(&place.key());
        } else {
            self.kept.looks.insert(place.key(), look);
        }
        self.changed(cx);
    }

    pub fn width(&self, column: Column) -> f32 {
        let usual = match column {
            Column::Name => 0.,
            Column::Folder => 170.,
            Column::Added => 170.,
            Column::Kind => 130.,
            Column::Size => 90.,
        };
        self.kept.widths.get(&column).copied().unwrap_or(usual)
    }

    pub fn set_width(&mut self, column: Column, width: Option<f32>, cx: &mut Context<Self>) {
        match width {
            Some(width) => self.kept.widths.insert(column, width.clamp(60., 480.)),
            None => self.kept.widths.remove(&column),
        };
        self.changed(cx);
    }

    pub fn pinned(&self) -> &[Uuid] {
        &self.kept.pinned
    }

    pub fn pin(&mut self, folder: Uuid, pinned: bool, cx: &mut Context<Self>) {
        self.kept.pinned.retain(|it| *it != folder);
        if pinned {
            self.kept.pinned.push(folder);
        }
        self.changed(cx);
    }

    /// Whether what is chosen is shown at the side.
    pub fn aside(&self) -> bool {
        self.kept.aside
    }

    pub fn set_aside(&mut self, aside: bool, cx: &mut Context<Self>) {
        self.kept.aside = aside;
        self.changed(cx);
    }

    /// `None` as long as nobody has chosen.
    pub fn photo_details(&self) -> Option<bool> {
        self.kept.photo_details
    }

    pub fn set_photo_details(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.kept.photo_details = Some(shown);
        self.changed(cx);
    }

    pub fn loudness(&self) -> (f32, bool) {
        (self.kept.loudness.unwrap_or(1.), self.kept.muted)
    }

    pub fn set_loudness(&mut self, loudness: f32, muted: bool, cx: &mut Context<Self>) {
        (self.kept.loudness, self.kept.muted) = (Some(loudness), muted);
        self.changed(cx);
    }

    /// Writes it down once nothing more changes.
    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.saving = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let _ = this.update(cx, |this, cx| {
                let Some(file) = file(cx) else { return };
                let saved = serde_json::to_vec_pretty(&this.kept).map_err(Into::into).and_then(|json| {
                    fs::create_dir_all(file.parent().expect("it is in the folder of the app"))?;
                    fs::write(&file, json)
                });
                if let Err(error) = saved {
                    tracing::warn!(%error, "how the files look could not be kept");
                }
            });
        }));
    }
}

/// Everybody who uses this computer has their own.
fn file(cx: &App) -> Option<PathBuf> {
    Some(own_folder(cx)?.join("files.json"))
}
