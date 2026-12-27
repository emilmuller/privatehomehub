use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Audience, Bytes, Edit, HubKey, Talk};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Folder,
    Photo,
    Video,
    /// Anything else.
    File,
    /// Belongs to a photo, which is its `parent`: the original of an edited one, or how a live photo moves. It goes
    /// wherever the photo goes and only shows up in its details.
    Part,
    /// A picture, a chart or a file in a document, which is its `parent`, see [`File::within`]. It goes wherever the
    /// document goes. It can be found and copied, and changes only with the document.
    Enclosed,
}

/// The document something is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Within {
    /// What it is in. That can be in something itself, such as a presentation in an email.
    pub document: Uuid,
    /// Of the document.
    pub name: String,
    /// The file that all of it is in, and the folder where that lies.
    pub file: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<Uuid>,
    /// Where in it, such as `Page 3`, or the heading or the name of the sheet above it. Empty if nobody can tell.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    /// Counted from 1, the same way as pages of its text. It may be on several.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<u32>,
    /// Its caption, and what else the document says about it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub id: Uuid,
    /// Set for photos that another home shares with this one. They can be looked at and copied, nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<HomeOf>,
    pub space: Audience,
    /// The folder it is in. `None` at the top.
    pub parent: Option<Uuid>,
    pub kind: FileKind,
    pub name: String,
    pub mime: String,
    /// Zero for folders.
    pub size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// How long a video is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f32>,
    /// When the photo or video was taken, or else when the file was last changed before the upload.
    pub taken_at: Timestamp,
    /// Where it was taken, as latitude and longitude.
    pub place: Option<(f64, f64)>,
    /// The town, region and country there, such as `Edinburgh, Scotland, United Kingdom`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location: String,
    pub has_preview: bool,
    /// The picture as a blur, see [`WallPhoto::glimpse`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glimpse: Option<Bytes>,
    /// How many things are in a folder, not counting what is in the folders inside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<u64>,
    /// See [`NewFolder::keep_out_of_photos`]. Only says something about this folder, not about those around it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_out_of_photos: bool,
    /// A photo that also has a short video of how it moves, see `GET /files/{id}/motion`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moves: bool,
    /// The file with that video, if it is not inside the photo. Whoever wants the whole photo takes it along.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<Uuid>,
    /// Set for [`FileKind::Enclosed`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Within>,
    /// What it is, in a sentence that the assistant or a person wrote. Everybody who sees the file sees it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// See [`NewUpload::unsorted`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsorted: bool,
    pub uploaded_by: Uuid,
    pub added_at: Timestamp,
    pub trashed_at: Option<Timestamp>,
    /// Set if it is in the trash because another file has its content now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub became: Option<Became>,
}

/// The file that something turned out to be a newer version of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Became {
    pub file: Uuid,
    /// That one held the same already.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub was_same: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewFolder {
    pub space: Audience,
    pub parent: Option<Uuid>,
    pub name: String,
    /// Photos in it, and in the folders inside it, are kept for other reasons than to look at them, such as letters.
    /// They are not among the photos or on Home, and nobody is recognised in them. Files and the search have them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_out_of_photos: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewUpload {
    pub space: Audience,
    pub parent: Option<Uuid>,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// BLAKE3 of the content. If this space has the same content already, nothing needs to be sent.
    pub content: Bytes,
    /// When the file was last changed on the device.
    pub modified_at: Option<Timestamp>,
    /// Set if this is new content for a file that exists. The name and the folder above then don't matter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Replaces>,
    /// Set for something that comes along from another service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<History>,
    /// Whoever uploads it has not said where it belongs, so the assistant puts it away. Until then it is in `space` and
    /// `parent`, and apps choose [`Audience::Private`] there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsorted: bool,
    /// What happens if there is a file of this name in the folder already.
    #[serde(default, skip_serializing_if = "SameName::is_usual")]
    pub same_name: SameName,
}

/// See [`NewUpload::same_name`]. Upper and lower case don't matter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SameName {
    /// Both have it. Cameras use the same names again and again.
    #[default]
    Both,
    /// The new one gets a number, such as `Menu (2).pdf`.
    Number,
    /// The file that is there gets the new content. What it held is in its version history.
    Replace,
}

impl SameName {
    pub fn is_usual(&self) -> bool {
        *self == Self::Both
    }
}

/// Where something goes that is in the hub already but not among the files, such as a file from an email.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keep {
    #[serde(flatten)]
    pub to: Destination,
    /// Nobody has said where it belongs, see [`NewUpload::unsorted`]. Then it is not added again either if the person
    /// sees a file with the same content already.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsorted: bool,
}

impl Keep {
    /// The assistant finds a place for it.
    pub const UNSORTED: Self = Self { to: Destination { space: Audience::Private, parent: None }, unsorted: true };
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Kept {
    #[serde(flatten)]
    pub file: File,
    /// It is the one that the person had already, maybe with another name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub was_there: bool,
}

/// The file that gets new content, and what it held when the person began to change it. If somebody else was quicker, the
/// hub refuses with a conflict instead of overwriting what they did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replaces {
    pub file: Uuid,
    /// BLAKE3 of the content.
    pub content: Bytes,
}

/// Everything somebody can see, or what has changed in it since they last asked. For computers that keep a copy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tree {
    /// Send it the next time to get only what is new. The same change may come twice.
    pub cursor: String,
    /// Whether this is all there is. Then everything else that a computer knows of is gone.
    pub complete: bool,
    /// Every audience this person belongs to right now. What a computer has from any other one is not theirs any more.
    #[serde(default)]
    pub spaces: Vec<TreeSpace>,
    /// In no order.
    pub items: Vec<TreeItem>,
    /// What is in the trash, erased, or not for this person any more.
    pub gone: Vec<Uuid>,
    /// Set if the hub was restored from a backup since the last time: it has lost everything that happened from this
    /// revision on. What a computer knows from then is newer than what is on the hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_from: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeSpace {
    pub space: Audience,
    /// What its folder is called for this person. No two have the same name.
    pub name: String,
}

/// The folder with the photos and videos of an audience that are in no other folder.
pub fn photos_folder(name: &str) -> String {
    format!("Photos ({name})")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeItem {
    pub id: Uuid,
    pub space: Audience,
    pub parent: Option<Uuid>,
    pub kind: FileKind,
    pub name: String,
    /// Zero for folders.
    #[serde(default)]
    pub size: u64,
    /// BLAKE3 of the content. `None` for folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Bytes>,
    /// See [`File::taken_at`].
    pub taken_at: Timestamp,
    /// When its content last changed. `None` as long as it is the one that came first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<Timestamp>,
    /// Another one after every change.
    pub revision: u64,
}

/// What somebody saw in a file or folder before they deleted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// How many things: itself, and everything below it.
    pub things: u64,
    /// The highest [`revision`](TreeItem::revision) among them.
    pub latest: u64,
}

/// What another service knew about a photo or video. With this, an upload can be repeated: the hub remembers what
/// somebody brought along, does not add it twice, and does not bring back what they deleted here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct History {
    /// Counts more than what is in the file, because people correct it there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<Timestamp>,
    /// Latitude and longitude.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<(f64, f64)>,
    /// What the person wrote about it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub caption: String,
    #[serde(default)]
    pub loved: bool,
    /// Names of private albums it goes into. The hub makes those that are not there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub albums: Vec<String>,
    /// Names of who is in it. The hub tags those it knows by exactly that name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<String>,
    /// The photo this belongs to, see [`FileKind::Part`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_of: Option<Uuid>,
    /// False if the service did not say anything about it, for example because that part of the export is missing. What
    /// it says another time is then added.
    #[serde(default)]
    pub is_complete: bool,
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
    /// This person brought it along before and has deleted it since. Only for uploads with a [`History`].
    Deleted,
}

/// Only what is set changes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChangeFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_to: Option<Destination>,
    /// Only for folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_out_of_photos: Option<bool>,
    /// Whether a photo that moves takes its video along. In Photos the two are one, among the files they are not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    /// See [`File::about`]. Nothing takes it away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// True asks the assistant to put it away, like something new that is [unsorted](NewUpload::unsorted). False says that
    /// it stays where it is, and so does moving it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsorted: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Destination {
    pub space: Audience,
    pub parent: Option<Uuid>,
}

/// A folder among all others, to show them as a tree and to find the way to one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderPlace {
    pub id: Uuid,
    pub space: Audience,
    pub parent: Option<Uuid>,
    pub name: String,
    /// Set if it belongs to another home that shares it. Of those, only the ones that somebody has seen are known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<HomeOf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewSize {
    /// 560 pixels, for grids.
    Small,
    /// 1600 pixels, for the whole screen.
    Large,
    /// 3840 pixels, for a screen that shows more than the others have. It is made when an app asks for it, and not kept.
    /// Where there is no more to show, it is the same as [`PreviewSize::Large`].
    Screen,
}

/// A photo or video on the wall. Just enough to lay out a whole life of photos at once and to show something right away.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallPhoto {
    pub id: Uuid,
    pub space: Audience,
    /// True for a video.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub video: bool,
    /// How long it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub taken_at: Timestamp,
    /// A ThumbHash: the picture as a blur, in about 25 bytes. Missing as long as there is no preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glimpse: Option<Bytes>,
    /// See [`File::moves`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moves: bool,
    /// How many photos there are that show nearly the same. This is the best one, and the others are not on the wall.
    #[serde(default, skip_serializing_if = "is_none")]
    pub alike: u32,
    /// It belongs to another home, see [`File::home`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub away: bool,
    /// See [`File::within`]. Such a picture is not on the wall, but can be looked at like one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Box<Within>>,
    /// What stays in view where the photo is cut, as shares of its width and height: the faces, or where most is going
    /// on. Only there where photos are cut, such as in the calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<(f32, f32)>,
}

fn is_none(count: &u32) -> bool {
    *count == 0
}

/// What is kept apart from the photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotoSort {
    Screenshot,
    Paper,
}

/// How many photos are kept apart from the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PhotosApart {
    pub screenshots: u32,
    pub papers: u32,
}

/// Something the hub did on its own to keep photos in order. Anybody who sees it can take it back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Deed {
    pub id: Uuid,
    pub space: Audience,
    pub at: Timestamp,
    pub what: DeedKind,
    /// Of the album.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<Uuid>,
    /// Some of them.
    pub photos: Vec<WallPhoto>,
    pub count: u64,
    /// How much room there would be without the copies.
    #[serde(default)]
    pub bytes: u64,
    pub undone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeedKind {
    /// Made an album of a trip or a party.
    Album,
    /// Set them apart.
    Screenshots,
    Papers,
    /// Put nearly equal ones behind the best.
    Alike,
    /// Put copies behind their originals.
    Copies,
}

/// Whether the hub keeps photos in order by itself.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KeepsOrder {
    pub space: Audience,
    pub on: bool,
    /// What the AI has not seen, because that would cost more than what is spent without asking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<PhotosWaiting>,
}

/// Photos that wait until somebody wants the AI to see them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PhotosWaiting {
    pub photos: u32,
    /// About what it costs.
    pub dollars: f64,
}

/// All photos, or what has changed since an app last asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Photos {
    /// To ask with the next time. Missing if this is only the beginning of everything.
    pub cursor: Option<String>,
    /// These are all photos there are. Otherwise they are new or different.
    pub complete: bool,
    /// The newest first.
    pub photos: Vec<WallPhoto>,
    /// What is not to be seen any more.
    pub gone: Vec<Uuid>,
}

/// Everything about one file that only matters when somebody looks at it closely.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileDetails {
    pub file: File,
    /// Set if somebody turned or cropped it here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited: Option<Edited>,
    #[serde(default)]
    pub parts: Vec<File>,
    /// What it held before, the newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<FileVersion>,
    /// The pictures, charts and files in a document, in its order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inside: Vec<File>,
    pub tags: Vec<Tag>,
    pub albums: Vec<Uuid>,
    pub talk: Talk,
}

/// What a file held before it got new content. `GET /files/{id}/content` has it, like that of any other file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileVersion {
    pub id: Uuid,
    pub size: u64,
    /// When something else took its place.
    pub until: Timestamp,
}

impl FileDetails {
    /// For a file about which only this is known.
    pub fn only(file: File, talk: Talk) -> Self {
        let (parts, versions, inside, tags, albums) = Default::default();
        Self { file, edited: None, parts, versions, inside, tags, albums, talk }
    }
}

impl File {
    /// A photo, or a picture in a document.
    pub fn is_picture(&self) -> bool {
        self.kind == FileKind::Photo || self.kind == FileKind::Enclosed && self.mime.starts_with("image/")
    }

    pub fn is_video(&self) -> bool {
        self.kind == FileKind::Video || self.kind == FileKind::Enclosed && self.mime.starts_with("video/")
    }

    /// What to call it. Pictures in documents have a number, but their caption says more.
    pub fn title(&self) -> &str {
        match &self.within {
            Some(within) if self.is_picture() && !within.about.is_empty() => &within.about,
            _ => &self.name,
        }
    }
}

impl Within {
    /// Such as `Manual.pdf · Page 3`.
    pub fn written(&self) -> String {
        if self.place.is_empty() { self.name.clone() } else { format!("{} · {}", self.name, self.place) }
    }
}

impl WallPhoto {
    /// `None` for what is neither a photo nor a video.
    pub fn of(file: &File) -> Option<Self> {
        (file.is_picture() || file.is_video()).then(|| Self::first_page(file))
    }

    /// The same for a document, of which the first page can be seen.
    pub fn first_page(file: &File) -> Self {
        Self {
            id: file.id,
            space: file.space,
            video: file.is_video(),
            seconds: file.seconds,
            width: file.width,
            height: file.height,
            taken_at: file.taken_at,
            glimpse: file.glimpse.clone(),
            moves: file.moves,
            alike: 0,
            away: file.home.is_some(),
            within: file.within.clone().map(Box::new),
            focus: None,
        }
    }
}

/// The home that something belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeOf {
    pub id: Uuid,
    pub name: String,
    /// Whether it lets people here change this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_edit: bool,
}

/// What was done to a photo, and the file with the photo as it was before.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Edited {
    pub from: Uuid,
    pub edit: Edit,
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    /// The best match first.
    pub files: Vec<File>,
    /// How many pictures the hub has not looked at yet. They can only be found by their names until it has.
    pub unseen: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Album {
    pub id: Uuid,
    /// Set if another home shares it with this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<HomeOf>,
    pub space: Audience,
    pub name: String,
    pub count: u64,
    /// The photo that stands for it, or else the newest.
    pub cover: Option<Uuid>,
    /// The same with everything about it, if the photo is not on the wall of this home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<WallPhoto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rename {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewAlbum {
    pub space: Audience,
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
    /// Who can see the contact, and so this tag. `None` for anybody else, whom everyone sees who can see the photo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_by: Option<Audience>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewTag {
    pub who: Tagged,
    /// Only counts for somebody from another home, for when that home cannot be asked. The hub knows the others.
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<Face>,
}

impl NewTag {
    pub fn of(who: Tagged) -> Self {
        Self { who, name: String::new(), face: None }
    }
}

/// Whom a tag is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tagged {
    /// Somebody who lives here.
    Person(Uuid),
    /// Somebody from outside. Only those who can see the contact see that it is in the photo.
    Contact(Uuid),
    /// Somebody who lives in another home, with their id over there.
    Elsewhere { home: HubKey, person: Uuid },
}

impl Tagged {
    pub fn id(self) -> Uuid {
        match self {
            Self::Person(id) | Self::Contact(id) | Self::Elsewhere { person: id, .. } => id,
        }
    }
}

/// A contact that is in photos which whoever asks can see.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContactInPhotos {
    pub contact: Uuid,
    pub name: String,
    /// Who can see the contact.
    pub audience: Audience,
    pub count: u64,
    /// A good one of them.
    pub portrait: FaceIn,
}

/// What photos know about somebody at home.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InPhotos {
    pub person: Uuid,
    /// How many photos and videos whoever asks can see of them.
    pub count: u64,
    /// A good one of them.
    pub portrait: Option<FaceIn>,
    /// Whether the hub recognises them in new photos. It recognises nobody until somebody says yes.
    pub recognised: bool,
    /// Whether whoever asks can change that: everybody for themselves, and whoever looks after them for
    /// those without an account.
    pub may_decide: bool,
    /// Where the hub thinks that it saw them and nobody has said yet whether that is right. Only the newest.
    pub guesses: Vec<Guess>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FaceIn {
    pub file: Uuid,
    pub face: Option<Face>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Guess {
    /// The tag to remove if it is wrong.
    pub tag: Uuid,
    pub file: Uuid,
    pub face: Face,
}

/// Where a face is, as shares of the photo's width and height between 0 and 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
