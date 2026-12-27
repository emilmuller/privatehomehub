//! The screens for photos, files and backups.

mod backups;
mod bring;
mod choose;
mod cover;
mod designed;
mod document;
mod edit;
mod element;
mod files;
mod film;
mod library;
mod mosaic;
mod moving;
mod on_desktop;
mod order;
mod organizer;
mod photos;
mod pick;
mod pictures;
#[cfg_attr(target_family = "wasm", path = "player_in_browser.rs")]
mod player;
mod portrait;
mod print;
mod recovery_key;
mod restore_points;
mod roll;
mod shelf;
mod shot;
mod slides;
mod text;
mod tile;
mod today;
mod together;
mod uploads;
mod viewer;
mod when_where;
mod zoom;

pub use backups::BACKUPS;
pub use bring::{open_by_id, save, upload_into, upload_one_into};
pub use choose::{
    Attach, AttachFrom, attach_menu, attach_menu_with, choose_one_photo, choose_photos, choose_to_attach,
};
pub use cover::photo as photo_filling;
pub use designed::designed_photo;
pub use document::{DOCUMENT, thing as document};
pub use element::{Shown, element, files_in, photos_in, photos_of};
pub use files::{FILES, show_files};
pub use mosaic::Room;
pub use photos::{PHOTOS, show_only};
pub use pictures::Pictures;
pub use portrait::{choose_photo, choose_picture, choose_picture_of_contact};
pub use shelf::{Shelf, show_photo, show_photos};
pub use shot::{Here, Shot, bring_home};
pub use text::{TEXT, show_sent, thing as text};
pub use today::PhotoOfTheDay;
pub use together::show_together;
pub use uploads::{ask_and_upload_for, drop_for};
