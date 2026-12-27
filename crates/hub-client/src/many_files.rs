//! What somebody does with files in a list, one or many at once, and how to take it back.

use std::path::{Path, PathBuf};

use futures::TryFutureExt;
use hub_protocol::{ChangeFile, Destination, File, FileKind, NewFolder, free_name, safe_name};
use uuid::Uuid;

use crate::{Error, Session, disk::create_folder};

type Result<T> = std::result::Result<T, Error>;

/// How to take something back.
#[derive(Debug, Clone, PartialEq)]
pub enum FilesUndo {
    Move(Vec<(Uuid, Destination)>),
    Rename(Uuid, String),
    /// Whether photos in a folder stay out of Photos.
    KeepOut(Uuid, bool),
    /// Out of the trash again.
    BringBack(Vec<Uuid>),
    /// What was made goes to the trash.
    Remove(Vec<Uuid>),
}

/// How something went. If it doesn't work for some files, it is still done for the others.
#[derive(Debug, Default)]
pub struct FilesDone {
    /// Those with which it worked, as they were before.
    pub done: Vec<File>,
    /// Where they are now, which for a copy is something new.
    pub made: Vec<Uuid>,
    /// The first thing that went wrong.
    pub error: Option<Error>,
    pub undo: Option<FilesUndo>,
}

impl FilesDone {
    /// Something new. Taking it back puts it in the trash.
    fn made(new: Result<File>) -> Self {
        Self::one(new.map(|file| (file.id, FilesUndo::Remove(vec![file.id]))))
    }

    fn one(answer: Result<(Uuid, FilesUndo)>) -> Self {
        match answer {
            Ok((id, undo)) => Self { made: vec![id], undo: Some(undo), ..Self::default() },
            Err(error) => Self { error: Some(error), ..Self::default() },
        }
    }
}

impl Session {
    /// Moves files into a folder, or copies them.
    pub async fn put_files(&self, files: Vec<File>, to: Destination, copy: bool) -> FilesDone {
        let mut all = FilesDone::default();
        let mut from = Vec::new();
        for file in files {
            let put = match copy {
                true => self.copy_file(file.id, to).await,
                false => self.change_file(file.id, &ChangeFile { move_to: Some(to), ..Default::default() }).await,
            };
            match put {
                Ok(new) => {
                    from.push((file.id, Destination { space: file.space, parent: file.parent }));
                    all.made.push(new.id);
                    all.done.push(file);
                }
                Err(error) => all.error = all.error.or(Some(error)),
            }
        }
        if !all.done.is_empty() {
            all.undo = Some(if copy { FilesUndo::Remove(all.made.clone()) } else { FilesUndo::Move(from) });
        }
        all
    }

    pub async fn move_files_to_trash(&self, files: Vec<File>) -> FilesDone {
        let mut all = self.each_file(files, |file| self.move_to_trash(file.id)).await;
        if !all.done.is_empty() {
            all.undo = Some(FilesUndo::BringBack(all.done.iter().map(|file| file.id).collect()));
        }
        all
    }

    /// Out of the trash again.
    pub async fn bring_back_files(&self, files: Vec<File>) -> FilesDone {
        self.each_file(files, |file| self.bring_back(file.id).map_ok(drop)).await
    }

    /// For good, also those that are not in the trash yet.
    pub async fn erase_files(&self, files: Vec<File>) -> FilesDone {
        let erase = |file: &File| {
            let (id, is_in_trash) = (file.id, file.trashed_at.is_some());
            async move {
                if !is_in_trash {
                    self.move_to_trash(id).await?;
                }
                self.erase(id).await
            }
        };
        self.each_file(files, erase).await
    }

    async fn each_file<F>(&self, files: Vec<File>, work: impl Fn(&File) -> F) -> FilesDone
    where
        F: Future<Output = Result<()>>,
    {
        let mut all = FilesDone::default();
        for file in files {
            match work(&file).await {
                Ok(()) => all.done.push(file),
                Err(error) => all.error = all.error.or(Some(error)),
            }
        }
        all
    }

    /// `old` is the name it has now.
    pub async fn rename_file(&self, id: Uuid, old: String, name: String) -> FilesDone {
        let change = ChangeFile { name: Some(name), ..Default::default() };
        FilesDone::one(self.change_file(id, &change).await.map(|_| (id, FilesUndo::Rename(id, old))))
    }

    /// Keeps the photos in a folder out of Photos, or shows them there.
    pub async fn keep_out_of_photos(&self, folder: Uuid, keep_out: bool) -> FilesDone {
        let change = ChangeFile { keep_out_of_photos: Some(keep_out), ..Default::default() };
        let answer = self.change_file(folder, &change).await;
        FilesDone::one(answer.map(|_| (folder, FilesUndo::KeepOut(folder, !keep_out))))
    }

    pub async fn make_folder(&self, to: Destination, name: String) -> FilesDone {
        let folder = NewFolder { space: to.space, parent: to.parent, name, keep_out_of_photos: false };
        FilesDone::made(self.create_folder(&folder).await)
    }

    /// An empty file to write in.
    pub async fn make_file(&self, to: Destination, name: String) -> FilesDone {
        FilesDone::made(self.add_content(to.space, to.parent, name, Vec::new()).await)
    }

    /// Sends a file from this device.
    pub async fn bring_file(&self, path: &Path, to: Destination) -> FilesDone {
        FilesDone::made(self.upload(path, to.space, to.parent, |_| {}).await)
    }

    pub async fn undo_in_files(&self, undo: FilesUndo) -> Result<()> {
        let change = async |id: Uuid, change: ChangeFile| self.change_file(id, &change).await.map(drop);
        let mut all = Ok(());
        match undo {
            FilesUndo::Move(from) => {
                for (id, to) in from {
                    all = all.and(change(id, ChangeFile { move_to: Some(to), ..Default::default() }).await);
                }
            }
            FilesUndo::Rename(id, name) => {
                all = change(id, ChangeFile { name: Some(name), ..Default::default() }).await;
            }
            FilesUndo::KeepOut(id, keep_out) => {
                all = change(id, ChangeFile { keep_out_of_photos: Some(keep_out), ..Default::default() }).await;
            }
            FilesUndo::BringBack(ids) => {
                for id in ids {
                    all = all.and(self.bring_back(id).await.map(drop));
                }
            }
            FilesUndo::Remove(ids) => {
                for id in ids {
                    all = all.and(self.move_to_trash(id).await);
                }
            }
        }
        all
    }

    /// Writes files into a folder of this device, and folders with everything in them. Nothing that is there already is
    /// touched.
    pub async fn download_files(&self, files: Vec<File>, into: PathBuf) -> Result<()> {
        let mut all = Ok(());
        let mut waiting: Vec<(File, PathBuf)> = files.into_iter().map(|file| (file, into.clone())).collect();
        while let Some((file, into)) = waiting.pop() {
            let is_folder = file.kind == FileKind::Folder;
            let path = into.join(free_name(&safe_name(&file.name), is_folder, |name| into.join(name).exists()));
            if !is_folder {
                all = all.and(self.download(file.id, &path).await);
                continue;
            }
            create_folder(&path).await?;
            let mut count = 0;
            loop {
                let page = self.files(file.space, Some(file.id), count).await?;
                if page.is_empty() {
                    break;
                }
                count += page.len();
                waiting.extend(page.into_iter().map(|file| (file, path.clone())));
            }
        }
        all
    }
}
