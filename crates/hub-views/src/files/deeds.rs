//! What can be done with files that are chosen, in the order of a menu.

use hub_protocol::{Destination, File, FileKind};
use hub_words::{can_open, is_program, is_text};
use uuid::Uuid;

use super::places::{Folders, Where};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    /// Shows what is in it, large above the others.
    Preview,
    Open,
    /// What the app shows itself, in the program somebody likes to use for it.
    Elsewhere,
    /// Opens the document that something is in.
    Document,
    /// Goes to the folder something is in.
    Find,
    Tab,
    Apart,
    Save,
    Cut,
    Copy,
    /// Into a folder.
    Paste,
    Pin,
    Unpin,
    Rename,
    /// Asks who can see it, at home and in other homes.
    Share,
    /// Asks which chat or email it goes to.
    Send,
    /// On a TV at home.
    OnTv,
    OnSpeaker,
    Print,
    /// Has the assistant find a place for it.
    Organize,
    /// Takes what another home shares off the pages here.
    Dismiss,
    Background,
    /// In the photo widget.
    OnDesktop,
    OnHome,
    /// Asks what somebody has to do because of it.
    AddToDo,
    /// Has the assistant read it, and put what matters into the wiki.
    AddToWiki,
    /// Photos in a folder are not among the photos, or are again.
    OutOfPhotos,
    IntoPhotos,
    About,
    Trash,
    BringBack,
    Erase,
}

impl Deed {
    pub fn name(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::Open => "Open",
            Self::Elsewhere => "Open in another app",
            Self::Document => "Open document",
            Self::Find => "Show in folder",
            Self::Tab => "Open in new tab",
            Self::Apart => "Open in new window",
            Self::Save => "Download",
            Self::Cut => "Cut",
            Self::Copy => "Copy",
            Self::Paste => "Paste into folder",
            Self::Pin => "Pin to sidebar",
            Self::Unpin => "Unpin from sidebar",
            Self::Rename => "Rename",
            Self::Share => "Share",
            Self::Send => "Send",
            Self::OnTv => "Show on TV",
            Self::OnSpeaker => "Play on speaker",
            Self::Print => "Print",
            Self::Organize => "Organize automatically",
            Self::Dismiss => "Hide",
            Self::Background => "Set as background",
            Self::OnDesktop => "Show on desktop",
            Self::OnHome => "Show on Home",
            Self::AddToDo => "Add to To-do",
            Self::AddToWiki => "Add to wiki",
            Self::OutOfPhotos => "Hide from Photos",
            Self::IntoPhotos => "Show in Photos",
            Self::About => "Details",
            Self::Trash => "Move to trash",
            Self::BringBack => "Restore",
            Self::Erase => "Delete permanently",
        }
    }

    /// Whether a menu has a line above it.
    pub fn begins_group(self) -> bool {
        matches!(self, Self::Cut | Self::Rename | Self::Trash | Self::Dismiss | Self::Erase | Self::About)
    }

    /// What to do when somebody wants this with files that it doesn't fit, as with a key, which doesn't ask first. Or
    /// why it can't be done.
    pub fn with(self, files: &[File]) -> Result<Self, &'static str> {
        let in_a_document = files.iter().any(|file| file.within.is_some());
        match self {
            Self::Cut if in_a_document => Ok(Self::Copy),
            Self::Rename | Self::Trash if in_a_document => {
                Err("This image is part of a document and can't be changed separately")
            }
            Self::Trash if files.iter().all(is_shared_itself) => Ok(Self::Dismiss),
            deed => Ok(deed),
        }
    }
}

/// What matters besides the files themselves.
pub struct Setting<'a> {
    pub here: &'a Where,
    /// The folders at the side.
    pub pinned: &'a [Uuid],
    /// Widgets are on the desktop, and not on Home.
    pub has_desktop: bool,
    /// There is an AI that can find a place for something.
    pub can_organize: bool,
    /// The app can put files into a chat or an email.
    pub can_send: bool,
    /// There is a TV or a speaker at home that can play all of these.
    pub player: Option<Deed>,
    /// The app can put all of these on paper.
    pub can_print: bool,
    /// Something was cut or copied. It is only asked when it matters, because that can take a while.
    pub can_paste: &'a dyn Fn() -> bool,
}

impl Setting<'_> {
    pub fn deeds(&self, files: &[File]) -> Vec<Deed> {
        if *self.here == Where::Trash {
            return vec![Deed::BringBack, Deed::Erase];
        }
        // What is in a document stays there, but a copy can go anywhere.
        if files.iter().any(|file| file.within.is_some()) {
            return match files {
                [file] if file.is_picture() => {
                    vec![Deed::Open, Deed::Apart, Deed::Document, Deed::Find, Deed::Save, Deed::Copy, Deed::About]
                }
                [_] => vec![Deed::Open, Deed::Document, Deed::Find, Deed::Save, Deed::Copy, Deed::About],
                _ => vec![Deed::Save, Deed::Copy],
            };
        }
        if files.iter().any(|file| file.home.is_some()) {
            return self.deeds_elsewhere(files);
        }
        let [file] = files else {
            let mut deeds = vec![Deed::Save, Deed::Cut, Deed::Copy, Deed::Share];
            let has_folder = files.iter().any(|file| file.kind == FileKind::Folder);
            deeds.extend((self.can_send && !has_folder).then_some(Deed::Send));
            deeds.extend(self.player);
            deeds.extend(self.can_print.then_some(Deed::Print));
            deeds.extend(self.can_organize.then_some(Deed::Organize));
            deeds.push(Deed::Trash);
            return deeds;
        };
        let is_folder = file.kind == FileKind::Folder;
        let mut deeds = match file.kind {
            _ if !can_open(&file.name) && file.kind == FileKind::File => vec![],
            FileKind::Photo => vec![Deed::Open, Deed::Apart, Deed::Elsewhere],
            FileKind::Video => vec![Deed::Open, Deed::Elsewhere],
            FileKind::Folder => vec![Deed::Open, Deed::Tab, Deed::Apart],
            _ if is_text(&file.name) && !is_program(&file.name) => vec![Deed::Open, Deed::Elsewhere],
            _ => vec![Deed::Open],
        };
        if self.here.is_mixed() {
            deeds.push(Deed::Find);
        }
        if is_folder {
            deeds.push(self.pin(file));
        }
        deeds.extend([Deed::Save, Deed::Cut, Deed::Copy]);
        if is_folder && (self.can_paste)() {
            deeds.push(Deed::Paste);
        }
        deeds.extend([Deed::Rename, Deed::Share]);
        deeds.extend((self.can_send && !is_folder).then_some(Deed::Send));
        deeds.extend(self.player);
        deeds.extend(self.can_print.then_some(Deed::Print));
        deeds.extend(self.can_organize.then_some(Deed::Organize));
        match file.kind {
            FileKind::Photo => {
                deeds.push(Deed::Background);
                deeds.push(if self.has_desktop { Deed::OnDesktop } else { Deed::OnHome });
            }
            FileKind::Folder => deeds.push(if file.keep_out_of_photos { Deed::IntoPhotos } else { Deed::OutOfPhotos }),
            _ => {}
        }
        if !is_folder {
            deeds.push(Deed::AddToDo);
        }
        if file.kind == FileKind::File {
            deeds.push(Deed::AddToWiki);
        }
        deeds.extend([Deed::Trash, Deed::About]);
        deeds
    }

    /// What can be done with files of other homes. What is not possible there is left out.
    fn deeds_elsewhere(&self, files: &[File]) -> Vec<Deed> {
        let can_edit = |file: &File| file.home.as_ref().is_none_or(|home| home.can_edit);
        let all_inside = files.iter().all(|file| can_edit(file) && !is_shared_itself(file));
        let mut deeds = match files {
            [file] if file.kind == FileKind::Folder => vec![Deed::Open, Deed::Tab, Deed::Apart, self.pin(file)],
            [file] if file.kind == FileKind::Photo => vec![Deed::Open, Deed::Apart],
            [file] if !is_program(&file.name) => vec![Deed::Open],
            _ => vec![],
        };
        if files.len() == 1 && self.here.is_mixed() {
            deeds.push(Deed::Find);
        }
        deeds.push(Deed::Save);
        if all_inside {
            deeds.push(Deed::Cut);
        }
        deeds.push(Deed::Copy);
        deeds.extend(self.player);
        if let [file] = files {
            if file.kind == FileKind::Folder && can_edit(file) && (self.can_paste)() {
                deeds.push(Deed::Paste);
            }
            if all_inside {
                deeds.push(Deed::Rename);
            }
        }
        if all_inside {
            deeds.push(Deed::Trash);
        } else if files.iter().all(is_shared_itself) {
            deeds.push(Deed::Dismiss);
        }
        if files.len() == 1 {
            deeds.push(Deed::About);
        }
        deeds
    }

    fn pin(&self, folder: &File) -> Deed {
        if self.pinned.contains(&folder.id) { Deed::Unpin } else { Deed::Pin }
    }
}

/// What kind of thing it is for a TV or a speaker, see `DeviceDetails::plays`. None if they can't play it.
pub fn plays_as(file: &File) -> Option<&'static str> {
    match file.kind {
        FileKind::Photo => Some("image"),
        FileKind::Video => Some("video"),
        _ => file.mime.starts_with("audio/").then_some("audio"),
    }
}

/// Whether another home shares this very file, and not a folder around it.
fn is_shared_itself(file: &File) -> bool {
    file.home.is_some() && file.parent.is_none()
}

/// Which of these files to put into a folder, and whether they become copies there. `copy` is what somebody wants.
pub fn to_put(files: &[File], to: Destination, copy: bool, folders: &Folders) -> (Vec<File>, bool) {
    let there = |file: &File| !copy && (file.space, file.parent) == (to.space, to.parent);
    // A folder that is dropped on itself was only dragged by accident.
    let itself = |file: &File| Some(file.id) == to.parent;
    let files: Vec<File> = files.iter().filter(|file| !there(file) && !itself(file)).cloned().collect();
    // Nothing moves from one home to another. It is there twice then, and each home has its own.
    let there = folders.share_of(to.parent);
    let crosses = files.iter().any(|file| {
        let share = file.home.as_ref().and_then(|_| folders.share_of(file.parent).or(Some(file.id)));
        share != there
    });
    let copy = copy || crosses || files.iter().any(|file| file.within.is_some());
    (files, copy)
}

/// What stands after files that go away, so that the keys go on from there.
pub fn next_after(files: &[File], going: &[File]) -> Option<Uuid> {
    let goes = |file: &File| going.iter().any(|it| it.id == file.id);
    let last = files.iter().rposition(goes)?;
    let next = files.get(last + 1).or_else(|| files[..last].iter().rfind(|file| !goes(file)));
    next.map(|file| file.id)
}

#[cfg(test)]
mod tests {
    use hub_protocol::{Audience, HomeOf};

    use super::*;
    use crate::files::tests::file;

    fn deeds(here: &Where, files: &[File]) -> Vec<Deed> {
        Setting {
            here,
            pinned: &[],
            has_desktop: true,
            can_organize: true,
            can_send: true,
            player: None,
            can_print: false,
            can_paste: &|| true,
        }
        .deeds(files)
    }

    #[test]
    fn programs_are_never_opened() {
        let here = Where::Top(Audience::Home);
        let [game, letter, script] = ["game.exe", "letter.pdf", "backup.sh"].map(|name| file(name, FileKind::File));
        assert!(!deeds(&here, &[game]).contains(&Deed::Open));
        assert!(deeds(&here, &[letter]).starts_with(&[Deed::Open, Deed::Save]));
        // The app shows what is in it, and nothing runs it.
        assert!(deeds(&here, &[script]).starts_with(&[Deed::Open, Deed::Save]));
    }

    #[test]
    fn what_another_home_shares_can_be_hidden_but_not_changed() {
        let home = HomeOf { id: Uuid::nil(), name: "Cabin".into(), can_edit: false };
        let shared = File { home: Some(home.clone()), ..file("Trip", FileKind::Folder) };
        let inside = File { parent: Some(shared.id), ..shared.clone() };
        let here = Where::Top(Audience::Home);
        let can = |file: &File, deed| deeds(&here, std::slice::from_ref(file)).contains(&deed);
        assert!(can(&shared, Deed::Dismiss) && !can(&shared, Deed::Trash) && !can(&shared, Deed::Paste));
        assert!(!can(&inside, Deed::Dismiss) && !can(&inside, Deed::Trash) && !can(&inside, Deed::Rename));
        let ours = File { home: Some(HomeOf { can_edit: true, ..home }), ..inside };
        assert!(can(&ours, Deed::Trash) && can(&ours, Deed::Rename) && can(&ours, Deed::Paste));
        assert_eq!(Deed::Trash.with(&[shared]), Ok(Deed::Dismiss));
    }

    #[test]
    fn files_are_put_where_they_are_not_yet() {
        let (folder, letter) = (file("Papers", FileKind::Folder), file("letter.pdf", FileKind::File));
        let folders = Folders::default();
        let put = |files: &[File], parent, copy| {
            let (files, copy) = to_put(files, Destination { space: Audience::Home, parent }, copy, &folders);
            (files.len(), copy)
        };
        let both = [folder.clone(), letter];
        assert!(deeds(&Where::Recent, &both).contains(&Deed::Organize));
        assert_eq!(put(&both, Some(folder.id), false), (1, false));
        assert_eq!(put(&both, None, false), (0, false));
        assert_eq!(put(&both, None, true), (2, true));
        assert_eq!(next_after(&both, &both[..1]), Some(both[1].id));
        assert_eq!(next_after(&both, &both[1..]), Some(both[0].id));
        assert_eq!(next_after(&both, &both), None);
    }
}
