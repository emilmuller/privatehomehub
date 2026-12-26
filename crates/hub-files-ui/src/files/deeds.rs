//! What can be done with files, and taking it back.

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClipboardEntry, ClipboardItem, Context, Focusable, Global, ImageFormat, SharedString, WeakEntity, Window, div,
    px,
};
use hub_app::{
    Account, DraggedFiles, HomeBackground, ToShare, add_to_do, ask_folder, can_undo, failure, gone, hide_shared,
    online, open, share,
};
use hub_client::{
    Error, Session,
    protocol::{ChangeFile, Destination, File, FileKind, NewFolder, homes::FILES},
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Picked, StyledText, close_dialog, dialog_buttons, is_text, open_dialog};
use uuid::Uuid;

use super::{Explorer, Renaming, keys::keys, open_document, places::Where, source_of, things};
use crate::{
    on_desktop::{has_widget, show_on_desktop},
    pictures::open_elsewhere,
    uploads::Target,
};

/// What can be done with something that is chosen.
#[derive(Clone, Copy, PartialEq)]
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
    /// Takes what another home shares off the pages here.
    Dismiss,
    Background,
    /// In the photo widget.
    OnDesktop,
    /// Asks what somebody has to do because of it.
    AddToDo,
    /// Photos in a folder are not among the photos, or are again.
    OutOfPhotos,
    IntoPhotos,
    About,
    Trash,
    BringBack,
    Erase,
}

impl Deed {
    pub fn looks(self) -> (Icon, &'static str, &'static str) {
        match self {
            Self::Preview => (Icon::Eye, "Preview", "Space"),
            Self::Open => (Icon::File, "Open", "Enter"),
            Self::Elsewhere => (Icon::Apart, "Open in another app", ""),
            Self::Document => (Icon::File, "Open document", ""),
            Self::Find => (Icon::Folder, "Show in folder", ""),
            Self::Tab => (Icon::Named("tab-add"), "Open in new tab", "Ctrl+Enter"),
            Self::Apart => (Icon::Apart, "Open in new window", ""),
            Self::Save => (Icon::Download, "Download", "Ctrl+S"),
            Self::Cut => (Icon::Named("cut"), "Cut", "Ctrl+X"),
            Self::Copy => (Icon::Copy, "Copy", "Ctrl+C"),
            Self::Paste => (Icon::Named("paste"), "Paste into folder", ""),
            Self::Pin => (Icon::Named("pin"), "Pin to sidebar", ""),
            Self::Unpin => (Icon::Named("pin"), "Unpin from sidebar", ""),
            Self::Rename => (Icon::Named("rename"), "Rename", "F2"),
            Self::Share => (Icon::Named("share"), "Share", ""),
            Self::Dismiss => (Icon::Named("eye-off"), "Hide", "Delete"),
            Self::Background => (Icon::Named("wallpaper"), "Set as background", ""),
            Self::OnDesktop => (Icon::Named("computer"), "Show on desktop", ""),
            Self::AddToDo => (Icon::Named("chores"), "Add to To-do", ""),
            Self::OutOfPhotos => (Icon::Named("eye-off"), "Hide from Photos", ""),
            Self::IntoPhotos => (Icon::Photos, "Show in Photos", ""),
            Self::About => (Icon::Named("properties"), "Details", "Alt+Enter"),
            Self::Trash => (Icon::Delete, "Move to trash", "Delete"),
            Self::BringBack => (Icon::Named("restore"), "Restore", ""),
            Self::Erase => (Icon::Named("delete-forever"), "Delete permanently", "Shift+Delete"),
        }
    }

    pub fn picked(self) -> Picked {
        let (icon, text, shortcut) = self.looks();
        let picked = Picked::from(text).icon(icon);
        let picked = if shortcut.is_empty() { picked } else { picked.keys(keys(shortcut)) };
        let first_of_group =
            matches!(self, Self::Cut | Self::Rename | Self::Trash | Self::Dismiss | Self::Erase | Self::About);
        if first_of_group { picked.divided() } else { picked }
    }
}

/// How to take something back.
pub enum Undo {
    Move(Vec<(Uuid, Destination)>),
    Rename(Uuid, String),
    /// Whether photos in a folder stay out of Photos.
    KeepOut(Uuid, bool),
    /// Out of the trash again.
    BringBack(Vec<Uuid>),
    /// What was made goes to the trash.
    Remove(Vec<Uuid>),
}

impl Undo {
    async fn run(self, session: Session) -> Result<(), Error> {
        let mut all = Ok(());
        match self {
            Self::Move(from) => {
                for (id, to) in from {
                    let change = ChangeFile { move_to: Some(to), ..Default::default() };
                    all = all.and(session.change_file(id, &change).await.map(drop));
                }
            }
            Self::Rename(id, name) => {
                let change = ChangeFile { name: Some(name), ..Default::default() };
                all = session.change_file(id, &change).await.map(drop);
            }
            Self::KeepOut(id, keep_out) => {
                let change = ChangeFile { keep_out_of_photos: Some(keep_out), ..Default::default() };
                all = session.change_file(id, &change).await.map(drop);
            }
            Self::BringBack(ids) => {
                for id in ids {
                    all = all.and(session.bring_back(id).await.map(drop));
                }
            }
            Self::Remove(ids) => {
                for id in ids {
                    all = all.and(session.move_to_trash(id).await);
                }
            }
        }
        all
    }
}

/// How something went.
#[derive(Default)]
struct Done {
    error: Option<Error>,
    undo: Option<Undo>,
    /// What is said about it. Everything else can be seen.
    said: Option<String>,
    /// What should be chosen now.
    made: Vec<Uuid>,
    /// A new thing that gets its name now.
    unnamed: Option<Uuid>,
}

impl Done {
    /// Something new, which gets its name now.
    fn made(new: Uuid) -> Self {
        Self { undo: Some(Undo::Remove(vec![new])), made: vec![new], unnamed: Some(new), ..Self::default() }
    }
}

/// What was cut or copied. The clipboard has the names too, for other programs, and tells whether this still counts.
struct Held {
    files: Arc<[File]>,
    names: String,
    cut: bool,
}

impl Global for Held {}

/// Whether it was cut and waits to be put somewhere.
pub fn is_cut(id: Uuid, cx: &App) -> bool {
    cx.try_global::<Held>().is_some_and(|held| held.cut && held.files.iter().any(|file| file.id == id))
}

pub fn destination(target: Target) -> Destination {
    Destination { space: target.space, parent: target.folder }
}

/// The start of a sentence about some files.
fn named(files: &[File]) -> String {
    match files {
        [file] => format!("“{}”", file.name),
        files => things(files.len()),
    }
}

/// Does it with every one, and says with which it worked. If it does not work for some, it is still done for the others.
async fn every<T, F>(files: &[File], call: impl Fn(Uuid) -> F) -> (Vec<(File, T)>, Option<Error>)
where
    F: Future<Output = Result<T, Error>>,
{
    let (mut done, mut trouble) = (Vec::new(), None);
    for file in files {
        match call(file.id).await {
            Ok(answer) => done.push((file.clone(), answer)),
            Err(error) => trouble = trouble.or(Some(error)),
        }
    }
    (done, trouble)
}

impl Explorer {
    pub fn deeds(&self, files: &[File], cx: &App) -> Vec<Deed> {
        if self.here == Where::Trash {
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
            return self.deeds_elsewhere(files, cx);
        }
        let [file] = files else {
            return vec![Deed::Save, Deed::Cut, Deed::Copy, Deed::Share, Deed::Trash];
        };
        let mut deeds = match file.kind {
            _ if !open::can_open(&file.name) && file.kind == FileKind::File => vec![],
            FileKind::Photo => vec![Deed::Open, Deed::Apart, Deed::Elsewhere],
            FileKind::Video => vec![Deed::Open, Deed::Elsewhere],
            FileKind::Folder => vec![Deed::Open, Deed::Tab, Deed::Apart],
            _ if is_text(&file.name) && !open::is_program(&file.name) => vec![Deed::Open, Deed::Elsewhere],
            _ => vec![Deed::Open],
        };
        if self.here.is_mixed() {
            deeds.push(Deed::Find);
        }
        if file.kind == FileKind::Folder {
            let pinned = self.habits.read(cx).pinned().contains(&file.id);
            deeds.push(if pinned { Deed::Unpin } else { Deed::Pin });
        }
        deeds.extend([Deed::Save, Deed::Cut, Deed::Copy]);
        if file.kind == FileKind::Folder && self.can_paste(cx) {
            deeds.push(Deed::Paste);
        }
        deeds.extend([Deed::Rename, Deed::Share]);
        match file.kind {
            FileKind::Photo => {
                deeds.push(Deed::Background);
                deeds.extend(has_widget(cx).then_some(Deed::OnDesktop));
            }
            FileKind::Folder => deeds.push(if file.keep_out_of_photos { Deed::IntoPhotos } else { Deed::OutOfPhotos }),
            _ => {}
        }
        if file.kind != FileKind::Folder {
            deeds.push(Deed::AddToDo);
        }
        deeds.extend([Deed::Trash, Deed::About]);
        deeds
    }

    /// What can be done with files of other homes. What is not possible there is left out.
    fn deeds_elsewhere(&self, files: &[File], cx: &App) -> Vec<Deed> {
        let is_shared_itself = |file: &File| file.home.is_some() && file.parent.is_none();
        let can_edit = |file: &File| file.home.as_ref().is_none_or(|home| home.can_edit);
        let all_inside = files.iter().all(|file| can_edit(file) && !is_shared_itself(file));
        let mut deeds = match files {
            [file] if file.kind == FileKind::Folder => {
                let pinned = self.habits.read(cx).pinned().contains(&file.id);
                vec![Deed::Open, Deed::Tab, Deed::Apart, if pinned { Deed::Unpin } else { Deed::Pin }]
            }
            [file] if file.kind == FileKind::Photo => vec![Deed::Open, Deed::Apart],
            [file] if !open::is_program(&file.name) => vec![Deed::Open],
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
        if let [file] = files {
            if file.kind == FileKind::Folder && can_edit(file) && self.can_paste(cx) {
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

    pub fn act(&mut self, deed: Deed, files: &[File], window: &mut Window, cx: &mut Context<Self>) {
        // The keys do not ask first what can be done.
        let deed = match deed {
            Deed::Cut if files.iter().any(|file| file.within.is_some()) => Deed::Copy,
            Deed::Rename | Deed::Trash if files.iter().any(|file| file.within.is_some()) => {
                return self.say("This image is part of a document and can't be changed separately", cx);
            }
            Deed::Trash if files.iter().all(|file| file.home.is_some() && file.parent.is_none()) => Deed::Dismiss,
            deed => deed,
        };
        match (deed, files) {
            (_, []) => {}
            (Deed::Document, [file, ..]) => {
                if let Some(within) = &file.within {
                    self.trouble = None;
                    open_document(within, cx);
                }
            }
            (Deed::Preview, _) => self.turn_preview(window, cx),
            (Deed::Open, [file, ..]) => self.click(file, window, cx),
            (Deed::Elsewhere, [file, ..]) => {
                let opened = open_elsewhere(file, cx);
                self.wait_for(file.id, opened, cx);
            }
            (Deed::Find, [file, ..]) => {
                let id = file.within.as_ref().map_or(file.id, |within| within.file);
                self.go(Where::around(file), window, cx);
                self.expected = vec![id];
            }
            (Deed::Tab | Deed::Apart, [file, ..]) if file.kind == FileKind::Folder => {
                self.folders.update(cx, |folders, _| folders.learn(file));
                self.open_apart(Where::Folder(file.id), deed == Deed::Tab, window, cx);
            }
            (Deed::Tab, _) => {}
            (Deed::Apart, [file, ..]) => {
                let id = file.id.to_string();
                cx.defer(move |cx| crate::viewer::reopen(&id, cx));
            }
            (Deed::Rename, [file, ..]) => self.rename(file, window, cx),
            (Deed::AddToDo, [file, ..]) => {
                let source = source_of(file.id, file.title(), file.space);
                add_to_do(source, "", window, cx);
            }
            (Deed::Pin | Deed::Unpin, [file, ..]) => {
                let id = file.id;
                self.folders.update(cx, |folders, _| folders.learn(file));
                self.habits.update(cx, |habits, cx| habits.pin(id, deed == Deed::Pin, cx));
            }
            (Deed::Paste, [file, ..]) => {
                self.paste(Target { space: file.space, folder: Some(file.id) }, cx);
            }
            (Deed::About, _) => self.set_aside(true, cx),
            (Deed::Save, _) => self.save(files.to_vec(), window, cx),
            (Deed::Cut | Deed::Copy, _) => self.hold(files, deed == Deed::Cut, cx),
            (Deed::Share, [file]) => share(ToShare::new(FILES, file.id, file.name.clone()), window, cx),
            (Deed::Share, _) => {
                let all = files.iter().map(|file| (file.id, file.space));
                share(ToShare::all(FILES, all, things(files.len())), window, cx);
            }
            (Deed::Dismiss, _) => {
                self.choose_next(files, cx);
                hide_shared(files.iter().map(|file| file.id).collect(), named(files), cx);
            }
            (Deed::Background, [file, ..]) => HomeBackground::choose_photo(file.id, cx),
            (Deed::OnDesktop, [file, ..]) => show_on_desktop(file.id, cx),
            (Deed::OutOfPhotos | Deed::IntoPhotos, [file, ..]) => self.keep_out(file, deed == Deed::OutOfPhotos, cx),
            (Deed::Trash, _) => self.trash(files, cx),
            (Deed::BringBack, _) => self.bring_back(files, cx),
            (Deed::Erase, _) => self.ask_to_erase(files, window, cx),
        }
    }

    fn keep_out(&mut self, folder: &File, keep_out: bool, cx: &mut Context<Self>) {
        let (id, session) = (folder.id, Account::session(cx));
        self.run(cx, async move {
            let change = ChangeFile { keep_out_of_photos: Some(keep_out), ..Default::default() };
            match session.change_file(id, &change).await {
                Ok(_) => Done { undo: Some(Undo::KeepOut(id, !keep_out)), ..Default::default() },
                Err(error) => Done { error: Some(error), ..Default::default() },
            }
        });
    }

    /// Asks the hub to do something. What changes is heard from it, too.
    fn run(&mut self, cx: &mut Context<Self>, work: impl Future<Output = Done> + Send + 'static) {
        let done = online(cx, work);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                this.trouble = done.error.map(|error| failure(&error, cx));
                if this.trouble.is_some() {
                    this.said = None;
                }
                match (done.undo, done.said) {
                    // What went to the trash may be wanted back.
                    (Some(undo), Some(said)) => gone(said, |session| undo.run(session), cx),
                    (Some(undo), None) => can_undo(|session| undo.run(session), cx),
                    (None, Some(said)) => this.say(said, cx),
                    (None, None) => {}
                }
                if !done.made.is_empty() {
                    this.expected = done.made;
                }
                if done.unnamed.is_some() {
                    this.unnamed = done.unnamed;
                }
                this.load(cx);
                cx.notify();
            })
        })
        .detach();
    }

    /// Says it at the bottom for a while.
    fn say(&mut self, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.said = Some(words.into());
        self.saying = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            let _ = this.update(cx, |this, cx| {
                this.said = None;
                cx.notify();
            });
        }));
    }

    /// Moves or copies files to a folder.
    pub fn put(&mut self, files: &[File], to: Target, copy: bool, cx: &mut Context<Self>) {
        let there = |file: &File| !copy && (file.space, file.parent) == (to.space, to.folder);
        // A folder that is dropped on itself was only dragged by accident.
        let itself = |file: &File| Some(file.id) == to.folder;
        let files: Vec<File> = files.iter().filter(|file| !there(file) && !itself(file)).cloned().collect();
        if files.is_empty() {
            return;
        }
        let is_here = to.folder.map_or(Where::Top(to.space), Where::Folder) == self.here;
        // Nothing moves from one home to another. It is there twice then, and each home has its own.
        let folders = self.folders.read(cx);
        let there = folders.share_of(to.folder);
        let crosses = files.iter().any(|file| {
            let share = file.home.as_ref().and_then(|_| folders.share_of(file.parent).or(Some(file.id)));
            share != there
        });
        let copy = copy || crosses || files.iter().any(|file| file.within.is_some());
        let session = Account::session(cx);
        self.run(cx, async move {
            let to = destination(to);
            let (done, error) = every(&files, |id| {
                let session = session.clone();
                async move {
                    if copy {
                        session.copy_file(id, to).await
                    } else {
                        session.change_file(id, &ChangeFile { move_to: Some(to), ..Default::default() }).await
                    }
                }
            })
            .await;
            let made: Vec<Uuid> = done.iter().map(|(_, new)| new.id).collect();
            let old: Vec<File> = done.into_iter().map(|(old, _)| old).collect();
            if old.is_empty() {
                return Done { error, ..Default::default() };
            }
            let undo = if copy {
                Undo::Remove(made.clone())
            } else {
                let from = |file: &File| Destination { space: file.space, parent: file.parent };
                Undo::Move(old.iter().map(|file| (file.id, from(file))).collect())
            };
            Done { error, undo: Some(undo), made: if is_here { made } else { Vec::new() }, ..Default::default() }
        });
    }

    /// Something was dropped on a folder. As everywhere, a key makes it a copy.
    pub fn drop_on(&mut self, dragged: &DraggedFiles, to: Target, window: &mut Window, cx: &mut Context<Self>) {
        let keys = window.modifiers();
        let copy = if cfg!(target_os = "macos") { keys.alt } else { keys.control };
        self.with_dropped(dragged, window, cx, move |this, files, _, cx| this.put(&files, to, copy, cx));
    }

    /// Does something with files that were dragged here, maybe from a window that shows something else.
    pub fn with_dropped(
        &mut self,
        dragged: &DraggedFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Vec<File>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.with_files(dragged.ids.clone(), window, cx, then);
    }

    /// Does something with files that may not be in the list here.
    pub fn with_files(
        &mut self,
        ids: Arc<[Uuid]>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Vec<File>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let here = |id: &Uuid| self.files().iter().find(|file| file.id == *id).cloned();
        if let Some(files) = ids.iter().map(here).collect::<Option<Vec<File>>>() {
            return then(self, files, window, cx);
        }
        let session = Account::session(cx);
        let answer = online(cx, async move {
            let mut files = Vec::new();
            for id in ids.iter() {
                files.push(session.file(*id).await?);
            }
            Ok::<_, Error>(files)
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(files) => then(this, files, window, cx),
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }

    /// Brings files from the computer.
    pub fn bring(&mut self, paths: Vec<PathBuf>, to: Target, cx: &mut Context<Self>) {
        self.uploads.update(cx, |uploads, cx| uploads.add(paths, to, false, cx));
    }

    fn trash(&mut self, files: &[File], cx: &mut Context<Self>) {
        self.choose_next(files, cx);
        let (session, files) = (Account::session(cx), files.to_vec());
        self.run(cx, async move {
            let (done, error) = every(&files, |id| {
                let session = session.clone();
                async move { session.move_to_trash(id).await }
            })
            .await;
            let done: Vec<File> = done.into_iter().map(|(file, ())| file).collect();
            if done.is_empty() {
                return Done { error, ..Default::default() };
            }
            let said = Some(format!("Moved {} to trash", named(&done)));
            let undo = Some(Undo::BringBack(done.iter().map(|file| file.id).collect()));
            Done { error, undo, said, ..Default::default() }
        });
    }

    /// Chooses what stands after things that go away, so that the keys go on from there.
    fn choose_next(&mut self, going: &[File], cx: &mut Context<Self>) {
        let goes = |file: &File| going.iter().any(|it| it.id == file.id);
        let files = self.files();
        let last = files.iter().rposition(goes);
        let next = last.and_then(|last| files.get(last + 1).or_else(|| files[..last].iter().rfind(|file| !goes(file))));
        match next.map(|file| file.id) {
            Some(next) => self.chosen.only(next),
            None => self.chosen.clear(),
        }
        cx.notify();
    }

    fn bring_back(&mut self, files: &[File], cx: &mut Context<Self>) {
        let (session, files) = (Account::session(cx), files.to_vec());
        self.chosen.clear();
        self.run(cx, async move {
            let (_, error) = every(&files, |id| {
                let session = session.clone();
                async move { session.bring_back(id).await }
            })
            .await;
            Done { error, ..Default::default() }
        });
    }

    fn ask_to_erase(&mut self, files: &[File], window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Permanently delete {}?", named(files));
        let (page, files) = (cx.entity().downgrade(), files.to_vec());
        open_dialog(title, px(440.), |_, cx| cx.new(|_| Sure { page, files }), window, cx);
    }

    fn erase(&mut self, files: Vec<File>, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        self.chosen.clear();
        self.run(cx, async move {
            let (_, error) = every(&files, |id| {
                let session = session.clone();
                let trashed = files.iter().any(|file| file.id == id && file.trashed_at.is_some());
                async move {
                    if !trashed {
                        session.move_to_trash(id).await?;
                    }
                    session.erase(id).await
                }
            })
            .await;
            Done { error, ..Default::default() }
        });
    }

    /// Writes files to this computer, and folders with everything in them.
    pub fn save(&mut self, files: Vec<File>, window: &Window, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let one = match files.as_slice() {
            [] => return,
            [file] if file.kind != FileKind::Folder => Some(file.clone()),
            _ => None,
        };
        let home = std::env::home_dir().unwrap_or_default();
        let as_one = one.as_ref().map(|file| cx.prompt_for_new_path(&home, Some(&open::safe_name(&file.name))));
        let as_many = one.is_none().then(|| ask_folder(&format!("Save {}", named(&files)), window));
        cx.spawn(async move |this, cx| {
            let path = match (as_one, as_many) {
                (Some(asked), _) => asked.await.ok().and_then(Result::ok).flatten(),
                (_, Some(asked)) => asked.await,
                _ => None,
            };
            let Some(path) = path else { return };
            let _ = this.update(cx, |this, cx| {
                // Stays there until it is done.
                (this.said, this.saying) = (Some(format!("Downloading {}…", named(&files)).into()), None);
                this.run(cx, async move {
                    let saved = match one {
                        Some(file) => session.download(file.id, &path).await,
                        None => save_all(&session, files.clone(), path).await,
                    };
                    // Nothing in the app shows that it is there now.
                    let said = saved.is_ok().then(|| format!("Downloaded {}", named(&files)));
                    Done { error: saved.err(), said, ..Default::default() }
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Cuts or copies.
    pub fn hold(&mut self, files: &[File], cut: bool, cx: &mut Context<Self>) {
        if files.is_empty() || self.here == Where::Trash {
            return;
        }
        let names = files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>().join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(names.clone()));
        cx.set_global(Held { files: files.into(), names, cut });
        self.has_held = true;
        cx.notify();
    }

    /// Lets go of what was cut.
    pub fn hold_nothing(&mut self, cx: &mut Context<Self>) -> bool {
        let cut = cx.try_global::<Held>().is_some_and(|held| held.cut);
        if cut {
            cx.remove_global::<Held>();
            self.has_held = self.can_paste(cx);
            cx.notify();
        }
        cut
    }

    pub fn can_paste(&self, cx: &App) -> bool {
        cx.read_from_clipboard().is_some_and(|item| match item.entries().first() {
            Some(ClipboardEntry::String(text)) => {
                cx.try_global::<Held>().is_some_and(|held| held.names == *text.text())
            }
            other => other.is_some(),
        })
    }

    /// Puts what was cut or copied into a folder, here or in another program: files, and also a picture.
    pub fn paste(&mut self, to: Target, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        for entry in item.into_entries() {
            match entry {
                ClipboardEntry::String(text) => {
                    let Some(held) = cx.try_global::<Held>().filter(|held| held.names == *text.text()) else {
                        continue;
                    };
                    let (files, cut) = (held.files.clone(), held.cut);
                    if cut {
                        cx.remove_global::<Held>();
                    }
                    self.put(&files, to, !cut, cx);
                }
                ClipboardEntry::ExternalPaths(paths) => self.bring(paths.paths().to_vec(), to, cx),
                ClipboardEntry::Image(image) => {
                    let ending = match image.format {
                        ImageFormat::Jpeg => "jpg",
                        ImageFormat::Webp => "webp",
                        ImageFormat::Gif => "gif",
                        ImageFormat::Svg => "svg",
                        ImageFormat::Bmp => "bmp",
                        ImageFormat::Tiff => "tiff",
                        _ => "png",
                    };
                    self.keep_picture(image.bytes.clone(), ending, to, cx);
                }
            }
            return;
        }
    }

    fn keep_picture(&mut self, bytes: Vec<u8>, ending: &'static str, to: Target, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        self.run(cx, async move {
            let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H.%M.%S").to_string();
            let folder = std::env::temp_dir().join(format!("homehub-paste-{}", Uuid::new_v4()));
            let path = folder.join(format!("Image {now}.{ending}"));
            let kept = async {
                #[cfg_attr(not(unix), expect(unused_mut))]
                let mut private = tokio::fs::DirBuilder::new();
                #[cfg(unix)]
                private.mode(0o700);
                private.create(&folder).await?;
                tokio::fs::write(&path, bytes).await?;
                session.upload(&path, to.space, to.folder, |_| {}).await
            };
            let kept = kept.await;
            let _ = tokio::fs::remove_dir_all(&folder).await;
            match kept {
                Ok(file) => Done { undo: Some(Undo::Remove(vec![file.id])), made: vec![file.id], ..Default::default() },
                Err(error) => Done { error: Some(error), ..Default::default() },
            }
        });
    }

    /// Makes a folder and asks for its name where it stands.
    pub fn make_folder(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.folders.read(cx).target(&self.here) else { return };
        let name = self.free_name("New folder", "");
        let session = Account::session(cx);
        self.run(cx, async move {
            let folder = NewFolder { space: target.space, parent: target.folder, name, keep_out_of_photos: false };
            match session.create_folder(&folder).await {
                Ok(new) => Done::made(new.id),
                Err(error) => Done { error: Some(error), ..Default::default() },
            }
        });
    }

    /// An empty text to write in. It is Markdown, which any program can open.
    pub fn make_note(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.folders.read(cx).target(&self.here) else { return };
        let name = self.free_name("New note", ".md");
        let session = Account::session(cx);
        self.run(cx, async move {
            match session.add_content(target.space, target.folder, name, Vec::new()).await {
                Ok(new) => Done::made(new.id),
                Err(error) => Done { error: Some(error), ..Default::default() },
            }
        });
    }

    /// A name that nothing here has yet.
    fn free_name(&self, name: &str, ending: &str) -> String {
        let is_taken = |name: &String| self.files().iter().any(|file| file.name.eq_ignore_ascii_case(name));
        let names = (1..).map(|n| if n == 1 { format!("{name}{ending}") } else { format!("{name} ({n}){ending}") });
        names.into_iter().find(|name| !is_taken(name)).expect("there is always another number")
    }

    /// Something new was made and is here now, so it gets its name.
    pub fn name_what_is_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.unnamed.and_then(|id| self.files().iter().find(|file| file.id == id)).cloned() else {
            return;
        };
        self.unnamed = None;
        cx.defer_in(window, move |this, window, cx| this.rename(&file, window, cx));
    }

    pub fn rename(&mut self, file: &File, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (file.id, file.name.clone());
        let input = cx.new(|cx| InputState::new(window, cx));
        // The ending says what kind of file it is, and rarely changes.
        let stem = match name.rfind('.') {
            Some(dot) if dot > 0 && file.kind != FileKind::Folder => dot,
            _ => name.len(),
        };
        input.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.set_selected_range(0..stem, cx);
            input.focus(window, cx);
        });
        let done = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.finish_renaming(true, cx);
                window.focus(&this.focus, cx);
            }
            InputEvent::Blur => this.finish_renaming(true, cx),
            _ => {}
        });
        self.renaming = Some(Renaming { id, input, _done: done });
        cx.notify();
    }

    pub fn finish_renaming(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else { return };
        cx.notify();
        let name = renaming.input.read(cx).value().trim().to_owned();
        let Some(file) = self.files().iter().find(|file| file.id == renaming.id) else { return };
        if !keep || name.is_empty() || name == file.name {
            return;
        }
        self.give_name(file.id, file.name.clone(), name, cx);
    }

    pub fn give_name(&mut self, id: Uuid, old: String, name: String, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        self.run(cx, async move {
            let change = ChangeFile { name: Some(name), ..Default::default() };
            match session.change_file(id, &change).await {
                Ok(_) => Done { undo: Some(Undo::Rename(id, old)), made: vec![id], ..Default::default() },
                Err(error) => Done { error: Some(error), ..Default::default() },
            }
        });
    }

    pub fn is_renaming(&self, window: &Window, cx: &App) -> bool {
        self.renaming.as_ref().is_some_and(|it| it.input.focus_handle(cx).is_focused(window))
    }
}

/// Writes everything into a folder of this computer. Nothing that is there already is touched.
async fn save_all(session: &Session, files: Vec<File>, into: PathBuf) -> Result<(), Error> {
    let mut all = Ok(());
    let mut waiting: Vec<(File, PathBuf)> = files.into_iter().map(|file| (file, into.clone())).collect();
    while let Some((file, into)) = waiting.pop() {
        let path = free_path(&into, &open::safe_name(&file.name));
        if file.kind != FileKind::Folder {
            all = all.and(session.download(file.id, &path).await);
            continue;
        }
        tokio::fs::create_dir(&path).await?;
        let mut count = 0;
        loop {
            let page = session.files(file.space, Some(file.id), count).await?;
            if page.is_empty() {
                break;
            }
            count += page.len();
            waiting.extend(page.into_iter().map(|file| (file, path.clone())));
        }
    }
    all
}

fn free_path(folder: &std::path::Path, name: &str) -> PathBuf {
    let (stem, ending) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    let numbered = (2..).map(|n| format!("{stem} ({n}){ending}"));
    let mut paths = std::iter::once(name.to_owned()).chain(numbered).map(|name| folder.join(name));
    paths.find(|path| !path.exists()).expect("there is always another number")
}

/// Asks before something is gone for good.
struct Sure {
    page: WeakEntity<Explorer>,
    files: Vec<File>,
}

impl Render for Sure {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (page, files) = (self.page.clone(), self.files.clone());
        let words = "This can't be undone. The files are also deleted from your backups.";
        div().flex().flex_col().gap(px(18.)).child(div().text_body(&cx.style()).child(words)).child(dialog_buttons(
            Button::new("erase", "Delete").kind(Kind::Primary).on_click(move |_, window, cx| {
                close_dialog(window, cx);
                let _ = page.update(cx, |page, cx| page.erase(files.clone(), cx));
            }),
            Button::cancel("keep").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}
