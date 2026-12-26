use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// When and where a photo or video was taken, for when the camera did not know it. Only what is set changes. The file
/// itself stays as it is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PhotoFacts {
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<TakenIn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TakenIn {
    /// Latitude and longitude, or nothing if nobody knows.
    pub at: Option<(f64, f64)>,
}

impl PhotoFacts {
    /// The earliest of them was taken at `first`. The others move along, so that the time between them stays: a camera
    /// with a wrong clock is wrong in the same way for all of its photos.
    pub fn moved(photos: &[(Uuid, Timestamp)], first: Timestamp) -> Vec<Self> {
        let Some(earliest) = photos.iter().map(|(_, at)| *at).min() else { return Vec::new() };
        let by = first.duration_since(earliest);
        photos.iter().map(|&(id, at)| Self { id, taken_at: at.checked_add(by).ok(), place: None }).collect()
    }

    pub fn taken_in(photos: impl IntoIterator<Item = Uuid>, at: Option<(f64, f64)>) -> Vec<Self> {
        photos.into_iter().map(|id| Self { id, taken_at: None, place: Some(TakenIn { at }) }).collect()
    }
}
