//! The files of a real hub as a folder of a computer. On Windows it is a real folder in Explorer, and elsewhere a disk
//! in memory.

mod common;

use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

use common::{TestHub, family};
use hub_client::{
    Session,
    protocol::{Destination, NewFolder, Space},
};
use hub_sync::drive::{Drive, Place};
use tempfile::TempDir;
use tokio::runtime::Handle;

/// Longer than it ever takes.
const SOON: Duration = Duration::from_secs(30);

/// Both ways to work with a folder, with paths like `For everyone/Taxes/2025.pdf`.
#[cfg(not(windows))]
mod folder {
    use std::sync::{Arc, Mutex};

    use hub_sync::{
        place::Print,
        pretend::{Pretend, PretendDisk},
    };
    use tokio::sync::mpsc::UnboundedSender;

    use super::*;

    type News = Arc<Mutex<Option<UnboundedSender<Option<String>>>>>;

    pub struct Folder {
        disk: Arc<PretendDisk>,
        news: News,
    }

    impl Folder {
        pub fn new() -> (Self, PathBuf) {
            let source = |_, print: Print| {
                let known = super::CONTENTS.iter().find(|known| blake3::hash(known).as_bytes() == &print.0)?;
                Some(known.to_vec())
            };
            (Self { disk: Arc::new(PretendDisk::new(source)), news: News::default() }, PathBuf::new())
        }

        pub fn start(&self, session: &Session, place: Place) -> Drive {
            let show = Pretend { disk: self.disk.clone(), news: self.news.clone() };
            Drive::start_with(show, session.clone(), place, &Handle::current())
        }

        fn heard<T>(&self, result: io::Result<T>) -> io::Result<T> {
            if let Some(news) = &*self.news.lock().unwrap() {
                let _ = news.send(None);
            }
            result
        }

        pub fn write(&self, path: &str, content: &[u8]) -> io::Result<()> {
            self.heard(self.disk.write(path, content))
        }

        pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
            self.disk.read(path)
        }

        pub fn make_dir(&self, path: &str) -> io::Result<()> {
            self.heard(self.disk.make_dir(path))
        }

        pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
            self.heard(self.disk.put(from, to))
        }

        pub fn delete(&self, path: &str) -> io::Result<()> {
            self.heard(self.disk.delete(path))
        }

        pub fn all(&self) -> Vec<String> {
            self.disk.everything().into_iter().map(|(path, ..)| path).filter(|path| !path.is_empty()).collect()
        }
    }
}

#[cfg(windows)]
mod folder {
    use std::{fs, path::Path};

    use super::*;

    pub struct Folder(PathBuf);

    impl Folder {
        /// Windows does not show such a folder below the one for temporary files.
        pub fn new() -> (Self, PathBuf) {
            let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
            let path = home.join(format!("Home Hub test {}", uuid::Uuid::new_v4().simple()));
            (Self(path.clone()), path)
        }

        pub fn start(&self, session: &Session, place: Place) -> Drive {
            Drive::start(session.clone(), place, &Handle::current())
        }

        fn at(&self, path: &str) -> PathBuf {
            path.split('/').fold(self.0.clone(), |all, name| all.join(name))
        }

        pub fn write(&self, path: &str, content: &[u8]) -> io::Result<()> {
            fs::write(self.at(path), content)
        }

        pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
            fs::read(self.at(path))
        }

        pub fn make_dir(&self, path: &str) -> io::Result<()> {
            fs::create_dir(self.at(path))
        }

        pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
            fs::rename(self.at(from), self.at(to))
        }

        pub fn delete(&self, path: &str) -> io::Result<()> {
            let path = self.at(path);
            if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
        }

        pub fn all(&self) -> Vec<String> {
            fn look(root: &Path, folder: &Path, all: &mut Vec<String>) {
                for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                    let path = entry.path();
                    all.push(path.strip_prefix(root).unwrap().to_str().unwrap().replace('\\', "/"));
                    if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                        look(root, &path, all);
                    }
                }
            }
            let mut all = Vec::new();
            look(&self.0, &self.0, &mut all);
            all.sort();
            all
        }
    }
}

use folder::Folder;

const CONTENTS: [&[u8]; 5] = [b"what the hub has", b"what the hub has now", b"", b"one", b"two"];

struct Computer {
    folder: Folder,
    place: Place,
    drive: Option<Drive>,
    session: Session,
    _books: TempDir,
}

impl Computer {
    fn new(session: Session, who: &str) -> Self {
        let books = tempfile::tempdir().unwrap();
        let (folder, path) = Folder::new();
        let place = Place {
            person: uuid::Uuid::new_v4(),
            path,
            name: format!("Home Hub test {who}"),
            icon: r"C:\Windows\System32\imageres.dll,3".into(),
            books: books.path().join("books"),
            who: who.into(),
        };
        let mut computer = Self { folder, place, drive: None, session, _books: books };
        computer.start();
        computer
    }

    fn start(&mut self) {
        self.drive = Some(self.folder.start(&self.session, self.place.clone()));
    }

    #[track_caller]
    fn soon(&self, what: &str, is_so: impl Fn(&Folder) -> bool) -> impl Future<Output = ()> {
        let caller = std::panic::Location::caller();
        async move {
            let start = Instant::now();
            while !is_so(&self.folder) {
                let now = self.drive.as_ref().map(|drive| drive.now().borrow().clone());
                assert!(start.elapsed() < SOON, "{caller}: {what}\n{:#?}\n{now:#?}", self.folder.all());
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }

    async fn has(&self, path: &str) {
        self.soon(path, |folder| folder.all().iter().any(|it| it == path)).await;
    }

    async fn lacks(&self, path: &str) {
        self.soon(path, |folder| !folder.all().iter().any(|it| it == path)).await;
    }

    async fn reads(&self, path: &str, content: &[u8]) {
        self.soon(path, |folder| folder.read(path).is_ok_and(|it| it == content)).await;
    }

    async fn settled(&self) {
        let mut now = self.drive.as_ref().unwrap().now();
        let wait = now.wait_for(|now| now.is_settled);
        tokio::time::timeout(SOON, wait).await.expect("does not come to rest").unwrap();
    }

    async fn leave(mut self) -> (bool, Vec<String>) {
        let left = self.drive.take().unwrap().leave().await;
        (left, self.folder.all())
    }
}

/// Explorer should not go on showing the folder of a test that failed.
impl Drop for Computer {
    fn drop(&mut self) {
        if let Some(drive) = self.drive.take() {
            tokio::task::block_in_place(|| Handle::current().block_on(drive.leave()));
        }
    }
}

/// The names of what is on the hub, for this person.
async fn on_hub(session: &Session) -> Vec<String> {
    let mut names: Vec<_> = session.tree(None).await.unwrap().items.into_iter().map(|item| item.name).collect();
    names.sort();
    names
}

async fn upload(session: &Session, to: Destination, name: &str, content: &[u8]) -> uuid::Uuid {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(name);
    std::fs::write(&path, content).unwrap();
    session.upload(&path, to.space, to.parent, |_| {}).await.unwrap().id
}

#[tokio::test(flavor = "multi_thread")]
async fn two_computers_and_a_hub() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let taxes = NewFolder { space: Space::Household, parent: None, name: "Taxes".into(), keep_out_of_photos: false };
    let taxes = emil.create_folder(&taxes).await.unwrap();
    let there = Destination { space: Space::Household, parent: Some(taxes.id) };
    upload(&emil, there, "letter.txt", CONTENTS[0]).await;
    upload(&emil, there, "empty.txt", b"").await;
    upload(&emil, Destination { space: Space::Private, parent: None }, "secret.txt", CONTENTS[0]).await;

    let mut one = Computer::new(emil.clone(), "Emil");
    let two = Computer::new(anna.clone(), "Anna");
    one.has("For everyone/Taxes/letter.txt").await;
    two.has("For everyone/Taxes/letter.txt").await;
    one.has("Only me/secret.txt").await;
    assert!(!two.folder.all().iter().any(|path| path.contains("secret")), "that is Emil's");

    // What is here comes when it is opened, and what is written goes to the others.
    one.reads("For everyone/Taxes/letter.txt", CONTENTS[0]).await;
    one.reads("For everyone/Taxes/empty.txt", b"").await;
    one.folder.make_dir("For everyone/Trips").unwrap();
    one.folder.write("For everyone/Trips/plan.txt", CONTENTS[0]).unwrap();
    two.reads("For everyone/Trips/plan.txt", CONTENTS[0]).await;
    two.folder.write("For everyone/Trips/plan.txt", CONTENTS[1]).unwrap();
    one.reads("For everyone/Trips/plan.txt", CONTENTS[1]).await;

    // Something moves, and a file that nobody opened moves without being fetched.
    two.folder.rename("For everyone/Taxes/letter.txt", "For everyone/Trips/moved.txt").unwrap();
    one.has("For everyone/Trips/moved.txt").await;
    one.lacks("For everyone/Taxes/letter.txt").await;
    two.folder.rename("For everyone/Trips", "For everyone/Holidays").unwrap();
    one.has("For everyone/Holidays/moved.txt").await;
    one.lacks("For everyone/Trips").await;

    // It is gone for everybody, and in the trash.
    one.folder.delete("For everyone/Holidays/moved.txt").unwrap();
    two.lacks("For everyone/Holidays/moved.txt").await;
    assert!(emil.trash().await.unwrap().iter().any(|file| file.name == "moved.txt"));

    // Two people change the same file while one computer is off: both stay.
    one.settled().await;
    drop(one.drive.take());
    tokio::time::sleep(Duration::from_secs(1)).await;
    let _ = one.folder.write("For everyone/Holidays/plan.txt", b"one");
    two.folder.write("For everyone/Holidays/plan.txt", b"two").unwrap();
    two.settled().await;
    one.start();
    let both = |folder: &Folder| {
        let plans = folder.all().into_iter().filter(|path| path.contains("plan"));
        let mut plans: Vec<_> = plans.filter_map(|path| folder.read(&path).ok()).collect();
        plans.sort();
        plans == [b"one".to_vec(), b"two".to_vec()]
    };
    one.soon("both plans", both).await;
    two.soon("both plans", |folder| folder.all().iter().filter(|path| path.contains("plan")).count() == 2).await;

    // Goodbye, with something that was not sent yet.
    one.folder.write("Only me/last.txt", b"last words").unwrap();
    let (is_all, left) = one.leave().await;
    assert!(is_all && left.iter().all(|path| !path.contains('.')), "{left:?}");
    assert!(on_hub(&emil).await.contains(&"last.txt".into()));
    assert!(two.leave().await.0);
    assert_eq!(on_hub(&anna).await.iter().filter(|name| name.contains("plan")).count(), 2);
}
