//! Prints photos and texts.

use gpui_kit::App;
use hub_app::{Account, print, print_when};
use hub_client::{
    Error, Session,
    protocol::{File, FileKind, PreviewSize},
};
use hub_ui::{is_markdown, is_text};
use hub_views::{
    files::text::read,
    paper::{Picture, Sheet},
};
use uuid::Uuid;

/// Whether these can go on paper together: photos, each on a page of its own, or one text. The program that opens other
/// documents prints them, too.
pub fn can_print(files: &[File]) -> bool {
    let is_photo = |file: &File| file.kind == FileKind::Photo;
    match files {
        [file] if file.kind == FileKind::File => is_text(&file.name),
        files => !files.is_empty() && files.iter().all(is_photo),
    }
}

/// Fetches them and opens what the browser prints. See [`can_print`].
pub fn print_files(files: &[File], cx: &mut App) {
    let Some(file) = files.first() else { return };
    let (session, name) = (Account::session(cx), file.name.clone());
    if file.kind != FileKind::Photo {
        let (id, size) = (file.id, file.size);
        return print_when(async move { text(&session, id, size, name).await }, cx);
    }
    let photos = files.iter().map(|file| (file.id, file.width > file.height)).collect();
    print_photos(name, photos, cx);
}

/// The same for photos that are on the wall: which ones, and whether each is wider than high.
pub fn print_photos(name: String, photos: Vec<(Uuid, bool)>, cx: &mut App) {
    let session = Account::session(cx);
    let sheet = async move {
        let mut pictures = Vec::with_capacity(photos.len());
        for (id, is_wide) in photos {
            // The way they are after editing, and in a format that every browser knows.
            let jpeg = session.preview(id, PreviewSize::Screen).await?;
            pictures.push(Picture { kind: "image/jpeg", content: jpeg.to_vec(), is_wide });
        }
        Ok(Sheet::pictures(name, &pictures))
    };
    print_when(sheet, cx);
}

/// What somebody reads or writes right now.
pub fn print_text(name: &str, text: &str, cx: &mut App) {
    print(on_paper(name, text), cx);
}

async fn text(session: &Session, id: Uuid, size: u64, name: String) -> Result<Sheet, Error> {
    let content = session.content(id, 0..size).await?;
    let text = read(&content).map(|(text, _)| text).unwrap_or_default();
    Ok(on_paper(&name, &text))
}

fn on_paper(name: &str, text: &str) -> Sheet {
    if !is_markdown(name) {
        return Sheet::plain(name, text);
    }
    // On paper nobody needs to know what kind of file it was.
    let title = name.rsplit_once('.').map_or(name, |(title, _)| title);
    Sheet::markdown(title, text)
}
