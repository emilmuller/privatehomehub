//! The screens for photos, files and backups.

mod backups;
mod chosen;
mod cover;
mod element;
mod files;
mod motion;
mod on_home;
mod photos;
mod pick;
mod pictures;
mod portrait;
mod services;
mod tile;
mod today;
mod uploads;
mod viewer;
mod wall;

pub use backups::BACKUPS;
pub use element::element;
pub use files::FILES;
pub use photos::PHOTOS;
pub use portrait::choose_picture;
pub use today::PhotoOfTheDay;
