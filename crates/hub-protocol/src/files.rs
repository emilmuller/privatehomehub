use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Bytes, HubKey};

/// Who may see something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Space {
    /// Everyone with an account on this hub.
    Household,
    /// Only the user asking. Not even the owner of the hub.
    Private,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Folder,
    Photo,
    Video,
    /// Anything else.
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub id: Uuid,
    pub space: Space,
    /// The folder it is in. `None` at the top.
    pub parent: Option<Uuid>,
    pub kind: FileKind,
    pub name: String,
    pub mime: String,
    /// Zero for folders.
    pub size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// When the photo or video was taken, or else when the file was last changed before the upload.
    pub taken_at: Timestamp,
    /// Where it was taken, as latitude and longitude.
    pub place: Option<(f64, f64)>,
    pub has_preview: bool,
    pub uploaded_by: Uuid,
    pub added_at: Timestamp,
    pub trashed_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewFolder {
    pub space: Space,
    pub parent: Option<Uuid>,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewUpload {
    pub space: Space,
    pub parent: Option<Uuid>,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// BLAKE3 of the content. If this space has the same content already, nothing needs to be sent.
    pub content: Bytes,
    /// When the file was last changed on the device.
    pub modified_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadState {
    /// Send the content from this position on.
    Send {
        upload: Uuid,
        offset: u64,
    },
    Done(Box<File>),
}

/// Only what is set changes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChangeFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_to: Option<Destination>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Destination {
    pub space: Space,
    pub parent: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewSize {
    /// 400 pixels, for grids.
    Small,
    /// 1600 pixels, for the whole screen.
    Large,
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    /// The best match first.
    pub files: Vec<File>,
    /// How many pictures the hub has not looked at yet. They can only be found by their names until it has.
    pub unseen: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Album {
    pub id: Uuid,
    pub space: Space,
    pub name: String,
    pub count: u64,
    /// The newest photo.
    pub cover: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewAlbum {
    pub space: Space,
    pub name: String,
}

/// Somebody in a photo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tag {
    pub id: Uuid,
    #[serde(flatten)]
    pub tag: NewTag,
    /// False for a guess by the AI that nobody has looked at yet.
    pub confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewTag {
    pub person: Uuid,
    /// Set if the person belongs to another home. `person` is then their id over there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<HubKey>,
    /// What to show when that home cannot be asked.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<Face>,
}

/// Where a face is, as shares of the photo's width and height between 0 and 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
