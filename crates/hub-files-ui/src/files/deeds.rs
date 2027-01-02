//! What can be done with files, and taking it back.

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardEntry, ClipboardItem, Context, Focusable, Global, ImageFormat, SharedString, Window};
use hub_app::{
    Account, AskHub, DraggedFiles, HomeBackground, Player, ToShare, add_to_do, ask_folder, ask_where_to,
    can_send_files, can_undo, choose_player, did_not_work, failure, gone, hide_shared, online, play_on, players_for,
    say_here, send_files, share,
};
use hub_client::{
    Error, FilesDone, Session,
    protocol::{Destination, File, FileKind, free_name, homes::FILES, house::Play, renamed, split_name},
};
use hub_ui::{Icon, Picked, Sure, on_desktop::has_place};
use hub_views::files::{
    deeds::{Deed, Setting, next_after, plays_as, to_put},
    named,
    places::Where,
    things,
};
use uuid::Uuid;

use super::{Explorer, Renaming, keys::keys, open_document, source_of};
use crate::{
    on_desktop::show_on_desktop,
    organizer::Organizer,
    pictures::{open_elsewhere, open_file},
    print::{can_print, print_files},
};

pub fn icon(deed: Deed) -> Icon {
    match deed {
        Deed::Preview => Icon::Eye,
        Deed::Open | Deed::Document => Icon::File,
        Deed::Elsewhere | Deed::Apart => Icon::Apart,
        Deed::Find => Icon::Folder,
        Deed::Tab => Icon::Named("tab-add"),
        Deed::Save => Icon::Download,
        Deed::Cut => Icon::Named("cut"),
        Deed::Copy => Icon::Copy,
        Deed::Paste => Icon::Named("paste"),
        Deed::Pin | Deed::Unpin => Icon::Named("pin"),
        Deed::Rename => Icon::Named("rename"),
        Deed::Share => Icon::Named("share"),
        Deed::Send => Icon::Send,
        Deed::OnTv => Icon::Named("tv"),
        Deed::OnSpeaker => Icon::Named("speaker"),
        Deed::Organize => Icon::Assistant,
        Deed::Dismiss | Deed::OutOfPhotos => Icon::Named("eye-off"),
        Deed::Print => Icon::Named("printer"),
        Deed::Background => Icon::Named("wallpaper"),
        Deed::OnDesktop | Deed::OnHome => Icon::Named("computer"),
        Deed::AddToDo => Icon::Named("chores"),
        Deed::AddToWiki => Icon::Book,
        Deed::IntoPhotos => Icon::Photos,
        Deed::About => Icon::Named("properties"),
        Deed::Trash => Icon::Delete,
        Deed::BringBack => Icon::Named("restore"),
        Deed::Erase => Icon::Named("delete-forever"),
    }
}

/// The keys for it, which are empty if it has none.
pub fn shortcut(deed: Deed) -> &'static str {
    match deed {
        Deed::Preview => "Space",
        Deed::Open => "Enter",
        Deed::Tab => "Ctrl+Enter",
        Deed::Save => "Ctrl+S",
        Deed::Cut => "Ctrl+X",
        Deed::Copy => "Ctrl+C",
        Deed::Rename => "F2",
        Deed::Dismiss | Deed::Trash => "Delete",
        Deed::About => "Alt+Enter",
        Deed::Erase => "Shift+Delete",
        _ => "",
    }
}

pub fn picked(deed: Deed) -> Picked {
    let (picked, shortcut) = (Picked::from(deed.name()).icon(icon(deed)), shortcut(deed));
    let picked = if shortcut.is_empty() { picked } else { picked.keys(keys(shortcut)) };
    if deed.begins_group() { picked.divided() } else { picked }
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

/// The TVs and speakers at home that can play all of these.
fn players(files: &[File], cx: &App) -> Vec<Player> {
    let Some(mut kinds) = files.iter().map(plays_as).collect::<Option<Vec<_>>>() else { return Vec::new() };
    kinds.dedup();
    players_for(&kinds, cx)
}

impl Explorer {
    pub fn deeds(&self, files: &[File], cx: &App) -> Vec<Deed> {
        let (pinned, can_paste) = (self.habits.read(cx).pinned(), || self.can_paste(cx));
        let can_organize = self.organizer.read(cx).is_there();
        let setting = Setting {
            here: &self.here,
            pinned,
            has_desktop: has_place(cx),
            can_organize,
            can_send: can_send_files(cx),
            player: match players(files, cx) {
                all if all.is_empty() => None,
                all if all.iter().any(|one| one.is_tv) => Some(Deed::OnTv),
                _ => Some(Deed::OnSpeaker),
            },
            can_print: can_print(files),
            can_paste: &can_paste,
        };
        setting.deeds(files)
    }

    pub fn act(&mut self, deed: Deed, files: &[File], window: &mut Window, cx: &mut Context<Self>) {
        let deed = match deed.with(files) {
            Ok(deed) => deed,
            Err(why) => return self.say(why, cx),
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
            (Deed::Apart, [file, ..]) => crate::viewer::open_one_apart(file.id, cx),
            (Deed::Rename, [file, ..]) => self.rename(file, window, cx),
            (Deed::AddToDo, [file, ..]) => {
                let source = source_of(file.id, file.title(), file.space);
                // What stands below a picture in a document has no ending.
                let name = match file.within {
                    Some(_) => file.title(),
                    None => split_name(&file.name, file.kind == FileKind::Folder).0,
                };
                add_to_do(source, name, window, cx);
            }
            (Deed::AddToWiki, [file, ..]) => {
                let (session, id, name) = (Account::session(cx), file.id, file.name.clone());
                cx.ask(async move { session.ai().read_for_the_wiki(id).await }, move |_, asked, cx| match asked {
                    Ok(()) => say_here(format!("Adding “{name}” to the wiki. This takes a few minutes.").into(), cx),
                    Err(error) => did_not_work("Couldn't add the file to the wiki.", &error, cx),
                })
                .detach();
            }
            (Deed::Pin | Deed::Unpin, [file, ..]) => {
                let id = file.id;
                self.folders.update(cx, |folders, _| folders.learn(file));
                self.habits.update(cx, |habits, cx| habits.pin(id, deed == Deed::Pin, cx));
            }
            (Deed::Paste, [file, ..]) => {
                self.paste(Destination { space: file.space, parent: Some(file.id) }, window, cx);
            }
            (Deed::About, _) => self.set_aside(true, cx),
            (Deed::Save, _) => self.save(files.to_vec(), window, cx),
            (Deed::Cut | Deed::Copy, _) => self.hold(files, deed == Deed::Cut, cx),
            (Deed::Share, [file]) => share(ToShare::new(FILES, file.id, file.name.clone()), window, cx),
            (Deed::Share, _) => {
                let all = files.iter().map(|file| (file.id, file.space));
                share(ToShare::all(FILES, all, things(files.len())), window, cx);
            }
            (Deed::Send, _) => {
                let ids: Vec<Uuid> = files.iter().map(|file| file.id).collect();
                send_files(DraggedFiles::new(ids, Icon::File, named(files)), cx);
            }
            (Deed::OnTv | Deed::OnSpeaker, _) => {
                let ids: Vec<Uuid> = files.iter().map(|file| file.id).collect();
                choose_player(players(files, cx), window, cx, move |player, _, cx| {
                    play_on(player.id, Play { files: ids.clone(), ..Play::default() }, cx);
                });
            }
            (Deed::Print, _) => print_files(files, cx),
            (Deed::Organize, _) => {
                let ids: Vec<Uuid> = files.iter().map(|file| file.id).collect();
                let organizer = self.organizer.clone();
                let organize = move |_: &mut Window, cx: &mut App| {
                    organizer.update(cx, |organizer, cx| organizer.organize(ids.clone(), cx));
                };
                Organizer::when_allowed(organize, |_, _| {}, window, cx);
            }
            (Deed::Dismiss, _) => {
                self.choose_next(files, cx);
                hide_shared(files.iter().map(|file| file.id).collect(), named(files), cx);
            }
            (Deed::Background, [file, ..]) => HomeBackground::choose_photo(file.id, cx),
            (Deed::OnDesktop | Deed::OnHome, [file, ..]) => show_on_desktop(file.id, cx),
            (Deed::OutOfPhotos | Deed::IntoPhotos, [file, ..]) => self.keep_out(file, deed == Deed::OutOfPhotos, cx),
            (Deed::Trash, _) => self.trash(files, cx),
            (Deed::BringBack, _) => self.bring_back(files, cx),
            (Deed::Erase, _) => self.ask_to_erase(files, window, cx),
        }
    }

    fn keep_out(&mut self, folder: &File, keep_out: bool, cx: &mut Context<Self>) {
        let (id, session) = (folder.id, Account::session(cx));
        self.run(cx, async move { session.keep_out_of_photos(id, keep_out).await }, |_, _| None);
    }

    /// Asks the hub to do something. What changes is heard from it, too. `then` can say something about it, where nobody
    /// would see it otherwise.
    fn run(
        &mut self,
        cx: &mut Context<Self>,
        work: impl Future<Output = FilesDone> + Send + 'static,
        then: impl FnOnce(&mut Self, &mut FilesDone) -> Option<String> + 'static,
    ) {
        cx.ask(work, |this, mut done, cx| {
            let said = then(this, &mut done);
            this.trouble = done.error.map(|error| failure(&error, cx));
            if this.trouble.is_some() {
                this.said = None;
            }
            let back = done.undo.map(|undo| async move |session: Session| session.undo_in_files(undo).await);
            match (back, said) {
                // What went to the trash may be wanted back.
                (Some(back), Some(said)) => gone(said, back, cx),
                (Some(back), None) => can_undo(back, cx),
                (None, Some(said)) => this.say(said, cx),
                (None, None) => {}
            }
            if !done.made.is_empty() {
                this.expected = done.made;
            }
            this.load(cx);
            cx.notify();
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
    pub fn put(&mut self, files: &[File], to: Destination, copy: bool, cx: &mut Context<Self>) {
        let (files, copy) = to_put(files, to, copy, self.folders.read(cx));
        if files.is_empty() {
            return;
        }
        let is_here = to.parent.map_or(Where::Top(to.space), Where::Folder) == self.here;
        let session = Account::session(cx);
        self.run(cx, async move { session.put_files(files, to, copy).await }, move |_, done| {
            if !is_here {
                done.made.clear();
            }
            None
        });
    }

    /// Something was dropped on a folder. As everywhere, a key makes it a copy.
    pub fn drop_on(&mut self, dragged: &DraggedFiles, to: Destination, window: &mut Window, cx: &mut Context<Self>) {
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
        cx.ask_in(
            window,
            async move {
                let mut files = Vec::new();
                for id in ids.iter() {
                    files.push(session.file(*id).await?);
                }
                Ok::<_, Error>(files)
            },
            |this, answer, window, cx| match answer {
                Ok(files) => then(this, files, window, cx),
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            },
        )
        .detach();
    }

    /// Brings files from the computer.
    pub fn bring(&mut self, paths: Vec<PathBuf>, to: Destination, window: &Window, cx: &mut Context<Self>) {
        self.uploads.update(cx, |uploads, cx| uploads.add(paths, to, false, window.window_handle(), cx));
    }

    fn trash(&mut self, files: &[File], cx: &mut Context<Self>) {
        self.choose_next(files, cx);
        let (session, files) = (Account::session(cx), files.to_vec());
        self.run(cx, async move { session.move_files_to_trash(files).await }, |_, done| {
            (!done.done.is_empty()).then(|| format!("Moved {} to trash", named(&done.done)))
        });
    }

    /// Chooses what stands after things that go away, so that the keys go on from there.
    fn choose_next(&mut self, going: &[File], cx: &mut Context<Self>) {
        match next_after(self.files(), going) {
            Some(next) => self.chosen.only(next),
            None => self.chosen.clear(),
        }
        cx.notify();
    }

    fn bring_back(&mut self, files: &[File], cx: &mut Context<Self>) {
        let (session, files) = (Account::session(cx), files.to_vec());
        self.chosen.clear();
        self.run(cx, async move { session.bring_back_files(files).await }, |_, _| None);
    }

    /// Gives a file what it held before. What it holds now can be restored in the same way.
    pub(super) fn restore_version(&mut self, file: Uuid, version: Uuid, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        cx.ask(async move { session.restore_version(file, version).await }, move |this, answer, cx| {
            this.trouble = answer.as_ref().err().map(|error| failure(error, cx));
            if answer.is_ok() {
                this.say("Restored the earlier version", cx);
            }
            this.load(cx);
            this.look_aside(cx);
        })
        .detach();
    }

    /// Shows what a file held before.
    pub(super) fn open_version(&mut self, version: Uuid, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.file(version).await });
        cx.spawn(async move |this, cx| {
            let opened = match answer.await {
                Ok(file) => cx.update(|cx| open_file(&file, cx)).await,
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                this.trouble = opened.err().map(|error| failure(&error, cx));
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_to_erase(&mut self, files: &[File], window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Permanently delete {}?", named(files));
        let words = "This can't be undone. The files are also deleted from your backups.";
        let files = files.to_vec();
        let then = Sure::then(move |this: &mut Self, _, cx| this.erase(files.clone(), cx), window, cx);
        Sure::lose(title, words, "Delete", then, window, cx);
    }

    fn erase(&mut self, files: Vec<File>, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        self.chosen.clear();
        self.run(cx, async move { session.erase_files(files).await }, |_, _| None);
    }

    /// Writes files to this computer, and folders with everything in them.
    pub fn save(&mut self, files: Vec<File>, window: &Window, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let one = match files.as_slice() {
            [] => return,
            [file] if file.kind != FileKind::Folder => Some(file.clone()),
            _ => None,
        };
        let as_one = one.as_ref().map(|file| ask_where_to(&file.name, cx));
        let as_many = one.is_none().then(|| ask_folder(&format!("Save {}", named(&files)), window));
        cx.spawn(async move |this, cx| {
            let path = match (as_one, as_many) {
                (Some(asked), _) => asked.await,
                (_, Some(asked)) => asked.await,
                _ => None,
            };
            let Some(path) = path else { return };
            let _ = this.update(cx, |this, cx| {
                // Stays there until it is done.
                (this.said, this.saying) = (Some(format!("Downloading {}…", named(&files)).into()), None);
                let all = files.clone();
                let work = async move {
                    let saved = match one {
                        Some(file) => session.download(file.id, &path).await,
                        None => session.download_files(all, path).await,
                    };
                    FilesDone { error: saved.err(), ..Default::default() }
                };
                // Nothing in the app shows that it is there now.
                this.run(cx, work, move |_, done| {
                    done.error.is_none().then(|| format!("Downloaded {}", named(&files)))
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
    pub fn paste(&mut self, to: Destination, window: &Window, cx: &mut Context<Self>) {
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
                ClipboardEntry::ExternalPaths(paths) => self.bring(paths.paths().to_vec(), to, window, cx),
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

    fn keep_picture(&mut self, bytes: Vec<u8>, ending: &'static str, to: Destination, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let work = async move {
            let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H.%M.%S").to_string();
            let kept = async {
                let folder = hub_disk::Passing::new()?;
                let path = folder.join(format!("Image {now}.{ending}"));
                hub_disk::write(&path, bytes).await?;
                Ok::<_, std::io::Error>((folder, path))
            };
            match kept.await {
                Ok((_folder, path)) => session.bring_file(&path, to).await,
                Err(error) => FilesDone { error: Some(error.into()), ..Default::default() },
            }
        };
        self.run(cx, work, |_, _| None);
    }

    /// Makes a folder and asks for its name where it stands.
    pub fn make_folder(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.folders.read(cx).target(&self.here) else { return };
        let name = free_name("New folder", true, |name| has_name(self.files(), name));
        let session = Account::session(cx);
        self.run(cx, async move { session.make_folder(target, name).await }, Self::name_next);
    }

    /// An empty text to write in. It is Markdown, which any program can open.
    pub fn make_text_file(&mut self, cx: &mut Context<Self>) {
        self.make_text_file_in(&self.here.clone(), cx);
    }

    /// The same in a place that they are on the way to.
    pub fn make_text_file_in(&mut self, place: &Where, cx: &mut Context<Self>) {
        let Some(target) = self.folders.read(cx).target(place) else { return };
        let there = if *place == self.here { self.files() } else { self.seen.get(place).map_or(&[][..], |it| it) };
        let name = free_name("New text file.md", false, |name| has_name(there, name));
        let session = Account::session(cx);
        self.run(cx, async move { session.make_file(target, name).await }, Self::name_next);
    }

    /// Something new gets its name as soon as it is here.
    fn name_next(&mut self, done: &mut FilesDone) -> Option<String> {
        self.unnamed = done.made.first().copied().or(self.unnamed);
        None
    }

    /// Something new was made and is here now, so it gets its name.
    pub fn name_what_is_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.unnamed.and_then(|id| self.files().iter().find(|file| file.id == id)).cloned() else {
            return;
        };
        self.unnamed = None;
        cx.defer_in(window, move |this, window, cx| {
            this.rename(&file, window, cx);
            if let Some(renaming) = &mut this.renaming {
                renaming.is_new_note = file.kind == FileKind::File;
            }
        });
    }

    pub fn rename(&mut self, file: &File, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (file.id, file.name.clone());
        let input = cx.new(|cx| InputState::new(window, cx));
        // The ending says what kind of file it is, and rarely changes.
        let stem = split_name(&name, file.kind == FileKind::Folder).0.len();
        input.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.set_selected_range(0..stem, cx);
            input.focus(window, cx);
        });
        let done = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                let note = this.renaming.as_ref().filter(|it| it.is_new_note).map(|it| it.id);
                let name = this.finish_renaming(true, cx);
                window.focus(&this.focus, cx);
                let note = note.and_then(|id| this.files().iter().find(|file| file.id == id)).cloned();
                if let Some(note) = note {
                    this.open(&File { name: name.unwrap_or(note.name.clone()), ..note }, cx);
                }
            }
            InputEvent::Blur => drop(this.finish_renaming(true, cx)),
            _ => {}
        });
        self.renaming = Some(Renaming { id, is_new_note: false, input, _done: done });
        cx.notify();
    }

    /// The new name, if there is one.
    pub fn finish_renaming(&mut self, keep: bool, cx: &mut Context<Self>) -> Option<String> {
        let renaming = self.renaming.take()?;
        cx.notify();
        let name = renaming.input.read(cx).value().trim().to_owned();
        let file = self.files().iter().find(|file| file.id == renaming.id)?;
        let name = if file.kind == FileKind::Folder || name.is_empty() { name } else { renamed(&file.name, &name) };
        if !keep || name.is_empty() || name == file.name {
            return None;
        }
        self.give_name(file.id, file.name.clone(), name.clone(), cx);
        Some(name)
    }

    pub fn give_name(&mut self, id: Uuid, old: String, name: String, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        self.run(cx, async move { session.rename_file(id, old, name).await }, |_, _| None);
    }

    pub fn is_renaming(&self, window: &Window, cx: &App) -> bool {
        self.renaming.as_ref().is_some_and(|it| it.input.focus_handle(cx).is_focused(window))
    }
}

fn has_name(files: &[File], name: &str) -> bool {
    files.iter().any(|file| file.name.eq_ignore_ascii_case(name))
}
