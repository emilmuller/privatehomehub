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
    protocol::{Audience, Destination, NewFolder},
};
use hub_sync::drive::{Drive, Left, Place};
use parking_lot::Mutex;
use tempfile::TempDir;
use tokio::runtime::Handle;

/// Longer than it ever takes.
const SOON: Duration = Duration::from_secs(30);

/// Both ways to work with a folder, with paths like `Everyone at home/Taxes/2025.pdf`.
#[cfg(not(windows))]
mod folder {
    use std::sync::{Arc, atomic::Ordering};

    use hub_sync::{
        drive::News,
        place::Print,
        pretend::{Pretend, PretendDisk},
    };
    use tokio::sync::mpsc::UnboundedSender;

    use super::*;

    type Listener = Arc<Mutex<Option<UnboundedSender<News>>>>;

    pub struct Folder {
        disk: Arc<PretendDisk>,
        news: Listener,
    }

    impl Folder {
        pub fn new() -> (Self, PathBuf) {
            let source = |_, print: Print| {
                let known = super::CONTENTS.iter().find(|known| blake3::hash(known).as_bytes() == &print.0)?;
                Some(known.to_vec())
            };
            (Self { disk: Arc::new(PretendDisk::new(source)), news: Listener::default() }, PathBuf::new())
        }

        pub fn start(&self, session: &Session, place: Place) -> Drive {
            Drive::start_with(self.show(), session.clone(), place, &Handle::current())
        }

        pub fn put_away(&self, place: Place) -> impl Future<Output = Left> + use<> {
            Drive::put_away_with(self.show(), place, &Handle::current())
        }

        fn show(&self) -> Pretend {
            Pretend { disk: self.disk.clone(), news: self.news.clone() }
        }

        fn heard<T>(&self, result: io::Result<T>) -> io::Result<T> {
            if let Some(news) = &*self.news.lock() {
                let _ = news.send(News::Somewhere);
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

        /// The system does not say any more what happens.
        pub fn go_silent(&self) {
            if let Some(news) = self.news.lock().take() {
                let _ = news.send(News::Silence);
            }
        }

        /// Every file takes as long to remove as in a folder with many thousands.
        pub fn slow_down(&self) {
            self.disk.removal.store(100, Ordering::SeqCst);
        }

        /// The folder itself.
        pub fn delete_all(&self) -> io::Result<()> {
            self.disk.delete_all();
            self.heard(Ok(()))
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

        pub fn put_away(&self, place: Place) -> impl Future<Output = Left> + use<> {
            Drive::put_away(place, &Handle::current())
        }

        /// Windows only does it when it wants to.
        pub fn go_silent(&self) {}

        /// A real disk takes the time it takes.
        pub fn slow_down(&self) {}

        /// The folder itself.
        pub fn delete_all(&self) -> io::Result<()> {
            fs::remove_dir_all(&self.0)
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

    async fn leave(mut self) -> (Left, Vec<String>) {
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
    let taxes = NewFolder { space: Audience::Home, parent: None, name: "Taxes".into(), keep_out_of_photos: false };
    let taxes = emil.create_folder(&taxes).await.unwrap();
    let there = Destination { space: Audience::Home, parent: Some(taxes.id) };
    upload(&emil, there, "letter.txt", CONTENTS[0]).await;
    upload(&emil, there, "empty.txt", b"").await;
    upload(&emil, Destination { space: Audience::Private, parent: None }, "secret.txt", CONTENTS[0]).await;

    let mut one = Computer::new(emil.clone(), "Emil");
    let two = Computer::new(anna.clone(), "Anna");
    one.has("Everyone at home/Taxes/letter.txt").await;
    two.has("Everyone at home/Taxes/letter.txt").await;
    one.has("Private/secret.txt").await;
    assert!(!two.folder.all().iter().any(|path| path.contains("secret")), "that is Emil's");

    // What is here comes when it is opened, and what is written goes to the others.
    one.reads("Everyone at home/Taxes/letter.txt", CONTENTS[0]).await;
    one.reads("Everyone at home/Taxes/empty.txt", b"").await;
    one.folder.make_dir("Everyone at home/Trips").unwrap();
    one.folder.write("Everyone at home/Trips/plan.txt", CONTENTS[0]).unwrap();
    two.reads("Everyone at home/Trips/plan.txt", CONTENTS[0]).await;
    two.folder.write("Everyone at home/Trips/plan.txt", CONTENTS[1]).unwrap();
    one.reads("Everyone at home/Trips/plan.txt", CONTENTS[1]).await;

    // Something moves, and a file that nobody opened moves without being fetched.
    two.folder.rename("Everyone at home/Taxes/letter.txt", "Everyone at home/Trips/moved.txt").unwrap();
    one.has("Everyone at home/Trips/moved.txt").await;
    one.lacks("Everyone at home/Taxes/letter.txt").await;
    two.folder.rename("Everyone at home/Trips", "Everyone at home/Holidays").unwrap();
    one.has("Everyone at home/Holidays/moved.txt").await;
    one.lacks("Everyone at home/Trips").await;

    // It is gone for everybody, and in the trash.
    one.folder.delete("Everyone at home/Holidays/moved.txt").unwrap();
    two.lacks("Everyone at home/Holidays/moved.txt").await;
    assert!(emil.trash().await.unwrap().iter().any(|file| file.name == "moved.txt"));

    // Two people change the same file while one computer is off: both stay.
    one.settled().await;
    drop(one.drive.take());
    tokio::time::sleep(Duration::from_secs(1)).await;
    let _ = one.folder.write("Everyone at home/Holidays/plan.txt", b"one");
    two.folder.write("Everyone at home/Holidays/plan.txt", b"two").unwrap();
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
    one.folder.write("Private/last.txt", b"last words").unwrap();
    let (left, files) = one.leave().await;
    assert!(left == Left::Nothing && files.iter().all(|path| !path.contains('.')), "{left:?} {files:?}");
    assert!(on_hub(&emil).await.contains(&"last.txt".into()));
    assert_eq!(two.leave().await.0, Left::Nothing);
    assert_eq!(on_hub(&anna).await.iter().filter(|name| name.contains("plan")).count(), 2);
}

/// Nothing that happens to the folder as a whole looks as if somebody had deleted what is in it.
#[tokio::test(flavor = "multi_thread")]
async fn leaving_and_coming_right_back() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let there = Destination { space: Audience::Private, parent: None };
    let names: Vec<String> = (10..40).map(|number| format!("{number}.txt")).collect();
    for name in &names {
        upload(&emil, there, name, CONTENTS[0]).await;
    }
    let mut one = Computer::new(emil.clone(), "Emil");
    let is_all_there = |folder: &Folder| {
        let all = folder.all();
        names.iter().all(|name| all.contains(&format!("Private/{name}")))
    };
    let check = async |one: &Computer, what: &str| {
        one.soon(what, is_all_there).await;
        one.settled().await;
        // Longer than it takes until something that happened in the folder goes to the hub.
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(on_hub(&emil).await, names, "{what}");
        assert!(emil.trash().await.unwrap().is_empty(), "{what}");
    };
    check(&one, "the first time").await;
    one.reads("Private/10.txt", CONTENTS[0]).await;

    // Out and in again, faster than the folder goes away.
    for _ in 0..3 {
        let gone = one.drive.take().unwrap().leave();
        one.start();
        assert_eq!(gone.await, Left::Nothing);
        check(&one, "in again").await;
    }

    // The app was closed while the folder should have gone, and somebody signs in while it does.
    drop(one.drive.take());
    one.folder.slow_down();
    let gone = one.folder.put_away(one.place.clone());
    one.start();
    assert_eq!(gone.await, Left::Nothing);
    check(&one, "in again after a start").await;

    // Somebody deletes the folder itself, without the app and with it.
    drop(one.drive.take());
    tokio::time::sleep(Duration::from_secs(1)).await;
    one.folder.delete_all().unwrap();
    one.start();
    check(&one, "deleted without the app").await;
    one.folder.delete_all().unwrap();
    one.soon("it goes", |folder| !is_all_there(folder)).await;
    check(&one, "deleted with the app").await;

    // What happens is still noticed after the system stopped to say so.
    one.folder.go_silent();
    one.folder.write("Private/90.txt", CONTENTS[1]).unwrap();
    let start = Instant::now();
    while !on_hub(&emil).await.contains(&"90.txt".into()) {
        assert!(start.elapsed() < SOON, "nobody noticed");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(one.leave().await.0, Left::Nothing);
}

/// What only Windows does with such a folder.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn like_any_other_folder_in_windows() {
    use std::{
        fs,
        io::{Read, Seek, SeekFrom},
        os::windows::fs::MetadataExt,
        path::Path,
        process::Command,
    };

    use hub_client::{
        fingerprint,
        protocol::{NewUpload, Replaces, SameName},
    };

    /// Set for as long as the content is not here.
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    let is_here = |path: &Path| fs::metadata(path).is_ok_and(|it| it.file_attributes() & RECALL_ON_DATA_ACCESS == 0);
    let run = |program: &str, arguments: &[&str]| {
        let done = Command::new(program).args(arguments).output().unwrap();
        assert!(done.status.success(), "{program} {arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
    };

    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let there = Destination { space: Audience::Private, parent: None };
    let film: Vec<u8> = (0..40_000_000u32).map(|at| (at / 1000 % 251) as u8).collect();
    for name in ["film.bin", "keep.bin", "out.bin", "bin.bin", "never.bin"] {
        let mut content = film.clone();
        content.extend(name.as_bytes());
        upload(&emil, there, name, &content).await;
    }
    let of = |name: &str| [&film[..], name.as_bytes()].concat();

    let mut one = Computer::new(emil.clone(), "Emil");
    let root = one.place.path.join("Private");
    for name in ["film.bin", "keep.bin", "out.bin", "bin.bin", "never.bin"] {
        one.has(&format!("Private/{name}")).await;
        assert!(!is_here(&root.join(name)), "{name} was fetched although nobody wanted it");
        assert_eq!(fs::metadata(root.join(name)).unwrap().len(), of(name).len() as u64);
    }

    let outside = tempfile::tempdir_in(std::env::var_os("USERPROFILE").unwrap()).unwrap();

    // The end of a film. Windows fetches the rest as well.
    let begin = Instant::now();
    let mut file = fs::File::open(root.join("film.bin")).unwrap();
    file.seek(SeekFrom::End(-1000)).unwrap();
    let mut end = Vec::new();
    file.read_to_end(&mut end).unwrap();
    drop(file);
    eprintln!("the end came after {:?}, all here: {}", begin.elapsed(), is_here(&root.join("film.bin")));
    assert_eq!(end, of("film.bin")[of("film.bin").len() - 1000..]);
    assert_eq!(fs::read(root.join("film.bin")).unwrap(), of("film.bin"));

    // A new name is no reason to fetch or send anything.
    fs::rename(root.join("never.bin"), root.join("other name.bin")).unwrap();
    one.settled().await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    one.settled().await;
    assert!(on_hub(&emil).await.contains(&"other name.bin".into()));
    assert!(!is_here(&root.join("other name.bin")));

    // Neither is a new version that somebody else made.
    let tree = emil.tree(None).await.unwrap();
    let old = tree.items.iter().find(|item| item.name == "other name.bin").unwrap();
    let path = outside.path().join("other name.bin");
    fs::write(&path, of("newer")).unwrap();
    let mut file = tokio::fs::File::open(&path).await.unwrap();
    let new = NewUpload {
        space: old.space,
        parent: old.parent,
        name: old.name.clone(),
        mime: String::new(),
        size: of("newer").len() as u64,
        content: fingerprint(&mut file).await.unwrap().as_bytes().to_vec().into(),
        modified_at: None,
        replaces: Some(Replaces { file: old.id, content: old.content.clone().unwrap() }),
        history: None,
        unsorted: false,
        same_name: SameName::Both,
    };
    emil.send_file(&mut file, &new, |_| {}).await.unwrap();
    let other = root.join("other name.bin");
    one.soon("newer", |_| fs::metadata(&other).is_ok_and(|it| it.len() == of("newer").len() as u64)).await;
    assert!(!is_here(&other));

    // "Always keep on this device", and "Free up space".
    let keep = root.join("keep.bin");
    run("attrib", &["+P", "-U", keep.to_str().unwrap()]);
    one.soon("kept", |_| is_here(&keep)).await;
    run("attrib", &["-P", "+U", keep.to_str().unwrap()]);
    one.soon("freed", |_| !is_here(&keep)).await;
    assert_eq!(fs::read(&keep).unwrap(), of("keep.bin"));

    // Something that is not here goes to another folder, whole, and leaves the hub.
    fs::rename(root.join("out.bin"), outside.path().join("out.bin")).unwrap();
    assert_eq!(fs::read(outside.path().join("out.bin")).unwrap(), of("out.bin"));
    let bin = root.join("bin.bin");
    let delete = format!(
        "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile('{}', \
         'OnlyErrorDialogs', 'SendToRecycleBin')",
        bin.display()
    );
    run("powershell", &["-NoProfile", "-Command", &delete]);
    let start = Instant::now();
    while on_hub(&emil).await.iter().any(|name| name == "out.bin" || name == "bin.bin") {
        assert!(start.elapsed() < SOON, "still on the hub: {:?}", on_hub(&emil).await);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Programs save into a new file, and put it where the old one was.
    fs::write(root.join("letter.docx"), b"first").unwrap();
    let start = Instant::now();
    while !on_hub(&emil).await.contains(&"letter.docx".into()) {
        assert!(start.elapsed() < SOON, "it is not sent");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let before = on_hub(&emil).await;
    fs::write(root.join("~wrl.tmp"), b"second").unwrap();
    fs::rename(root.join("letter.docx"), root.join("~old.tmp")).unwrap();
    fs::rename(root.join("~wrl.tmp"), root.join("letter.docx")).unwrap();
    fs::remove_file(root.join("~old.tmp")).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    one.settled().await;
    assert_eq!(on_hub(&emil).await, before);

    // Paths may be longer than Windows used to allow.
    let long = "a long name ".repeat(12);
    let deep = format!("Private/{long}1/{long}2/{long}3");
    let mut parent = None;
    for number in 1..=3 {
        let name = format!("{long}{number}");
        let new = NewFolder { space: Audience::Private, parent, name, keep_out_of_photos: false };
        parent = Some(emil.create_folder(&new).await.unwrap().id);
    }
    upload(&emil, Destination { space: Audience::Private, parent }, "deep.txt", b"deep").await;
    let path = PathBuf::from(format!(r"\\?\{}\{}", one.place.path.display(), deep.replace('/', "\\")));
    one.soon("deep", |_| fs::read(path.join("deep.txt")).is_ok_and(|it| it == b"deep")).await;

    // Without the app what is here still opens, and the rest says that it can't instead of waiting forever.
    one.settled().await;
    drop(one.drive.take());
    tokio::time::sleep(Duration::from_secs(1)).await;
    let begin = Instant::now();
    assert_eq!(fs::read(&keep).unwrap(), of("keep.bin"));
    let away = fs::read(root.join("other name.bin"));
    eprintln!("without the app: {away:?} after {:?}", begin.elapsed());
    assert!(away.is_err() && begin.elapsed() < Duration::from_secs(90));
    one.start();
    one.reads("Private/other name.bin", &of("newer")).await;

    // What is protected from being written to is sent, gets another name and goes like everything else.
    let scan = root.join("scan.pdf");
    let protect = |path: &Path, is_protected| {
        let mut rights = fs::metadata(path).unwrap().permissions();
        rights.set_readonly(is_protected);
        fs::set_permissions(path, rights)
    };
    let from = outside.path().join("scan.pdf");
    fs::write(&from, b"a scan").unwrap();
    protect(&from, true).unwrap();
    fs::rename(&from, &scan).unwrap();
    let start = Instant::now();
    while !on_hub(&emil).await.contains(&"scan.pdf".into()) {
        assert!(start.elapsed() < SOON, "it is not sent");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    one.settled().await;
    fs::rename(&scan, root.join("receipt.pdf")).unwrap();
    let start = Instant::now();
    while !on_hub(&emil).await.contains(&"receipt.pdf".into()) {
        assert!(start.elapsed() < SOON, "its name is not sent");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    one.settled().await;
    assert!(fs::metadata(root.join("receipt.pdf")).unwrap().permissions().readonly());

    // Another icon, such as after an update of the app, changes nothing else.
    let before = (on_hub(&emil).await, one.folder.all());
    drop(one.drive.take());
    one.place.icon = r"C:\Windows\System32\imageres.dll,4".into();
    one.start();
    one.settled().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!((on_hub(&emil).await, one.folder.all()), before);
    let (left, files) = one.leave().await;
    assert_eq!(left, Left::Nothing, "{files:?}");
}

/// Asks Windows for the picture of a file in the way Explorer does, and prints its size and two of its colors.
#[cfg(windows)]
const PICTURE: &str = r#"
param([string]$path, [int]$size)
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System;
using System.Drawing;
using System.Runtime.InteropServices;

public struct Size2 { public int Width, Height; }

[ComImport, Guid("bcc18b79-ba16-442f-80c4-8a59c30c463b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IPictures { [PreserveSig] int GetImage(Size2 size, int how, out IntPtr picture); }

public static class Explorer {
    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    static extern void SHCreateItemFromParsingName(
        string path, IntPtr context, [MarshalAs(UnmanagedType.LPStruct)] Guid what, out IPictures item);

    public static string Picture(string path, int size) {
        IPictures item;
        SHCreateItemFromParsingName(path, IntPtr.Zero, typeof(IPictures).GUID, out item);
        IntPtr picture;
        // Only a real picture, not the sign for this kind of file.
        int result = item.GetImage(new Size2 { Width = size, Height = size }, 8, out picture);
        if (result != 0) return "none " + result.ToString("x8");
        using (Bitmap it = Bitmap.FromHbitmap(picture)) {
            Color left = it.GetPixel(it.Width / 4, it.Height / 2), right = it.GetPixel(it.Width * 3 / 4, it.Height / 2);
            return String.Format("{0}x{1} {2} {3}", it.Width, it.Height, Name(left), Name(right));
        }
    }

    static string Name(Color it) {
        return it.R > 200 && it.B < 80 ? "red" : it.B > 200 && it.R < 80 ? "blue" : it.ToString();
    }
}
"@
[Explorer]::Picture($path, $size)
"#;

/// Nobody wants to fetch all photos only to see which is which.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn photos_are_seen_without_fetching_them() {
    use std::{io::Cursor, os::windows::fs::MetadataExt, path::Path, process::Command};

    use hub_client::protocol::Edit;

    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    let is_here =
        |path: &Path| std::fs::metadata(path).is_ok_and(|it| it.file_attributes() & RECALL_ON_DATA_ACCESS == 0);
    let outside = TempDir::new().unwrap();
    let script = outside.path().join("picture.ps1");
    std::fs::write(&script, PICTURE).unwrap();
    // In a program of its own, as Explorer is one, too.
    let picture = |path: &Path, size: u32| {
        let done = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .args([script.as_os_str(), path.as_os_str()])
            .arg(size.to_string())
            .output()
            .unwrap();
        let (out, error) = (String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
        assert!(done.status.success() && error.is_empty(), "{error}");
        out.trim().to_owned()
    };

    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let new = NewFolder { space: Audience::Home, parent: None, name: "Trip".into(), keep_out_of_photos: false };
    let there = Destination { space: Audience::Home, parent: Some(emil.create_folder(&new).await.unwrap().id) };
    let (red, blue) = (image::Rgb([250, 10, 10]), image::Rgb([10, 10, 250]));
    let mut photo = Cursor::new(Vec::new());
    image::RgbImage::from_fn(1200, 800, |x, _| if x < 600 { red } else { blue })
        .write_to(&mut photo, image::ImageFormat::Jpeg)
        .unwrap();
    let id = upload(&emil, there, "beach.jpg", photo.get_ref()).await;
    upload(&emil, there, "list.txt", CONTENTS[0]).await;
    let begin = Instant::now();
    while !emil.file(id).await.unwrap().has_preview {
        assert!(begin.elapsed() < SOON, "the hub makes no preview");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let one = Computer::new(emil.clone(), "Emil");
    one.has("Everyone at home/Trip/beach.jpg").await;
    one.has("Everyone at home/Trip/list.txt").await;
    one.settled().await;
    let trip = one.place.path.join("Everyone at home").join("Trip");
    let beach = trip.join("beach.jpg");
    assert!(!is_here(&beach));
    assert_eq!(picture(&beach, 96), "96x64 red blue");
    assert_eq!(picture(&beach, 768), "768x512 red blue");
    assert!(!is_here(&beach), "Windows fetched all of it to show it");
    assert!(picture(&trip.join("list.txt"), 96).starts_with("none"));
    assert!(!is_here(&trip.join("list.txt")), "Windows fetched all of it to show it");

    // Somebody turns it in the app. Windows remembers the old picture for the date that the file had.
    emil.edit_photo(id, &Edit { turns: 2, ..Edit::default() }).await.unwrap();
    let begin = Instant::now();
    while picture(&beach, 96) != "96x64 blue red" {
        assert!(begin.elapsed() < SOON, "Windows shows the old picture");
    }
    assert!(!is_here(&beach));

    // Another one that is not on the hub yet.
    let mut other = Cursor::new(Vec::new());
    image::RgbImage::from_fn(1200, 600, |x, _| if x < 600 { red } else { blue })
        .write_to(&mut other, image::ImageFormat::Jpeg)
        .unwrap();
    std::fs::write(&beach, other.get_ref()).unwrap();
    assert_eq!(picture(&beach, 96), "96x48 red blue");

    let (left, files) = one.leave().await;
    assert_eq!(left, Left::Nothing, "{files:?}");
}

/// Programs look through all folders whenever they like, to look for viruses or to find things, also while this one
/// goes away or comes back. None of them may get stuck.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn nobody_who_looks_through_it_gets_stuck() {
    use std::{
        path::Path,
        process::{Child, Command, Stdio},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    /// What it looks at, since when, and what it has seen there.
    type Look = Arc<Mutex<(PathBuf, Instant, Vec<String>)>>;

    fn look(folder: &Path, now: &Look) {
        *now.lock() = (folder.into(), Instant::now(), Vec::new());
        let mut folders = Vec::new();
        for entry in std::fs::read_dir(folder).into_iter().flatten() {
            // Whatever goes wrong with one, most programs ask for the next.
            let seen = match &entry {
                Ok(entry) => entry.file_name().to_string_lossy().into_owned(),
                Err(error) => error.to_string(),
            };
            let mut now = now.lock();
            now.2.push(seen);
            let count = now.2.len();
            assert!(count < 10_000, "{} never ends: {:?}", folder.display(), &now.2[count - 10..]);
            drop(now);
            if let Ok(entry) = entry
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                folders.push(entry.path());
            }
        }
        for folder in folders {
            look(&folder, now);
        }
    }

    struct Stops(Child);

    impl Drop for Stops {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    for number in 0..12 {
        let new =
            NewFolder { space: Audience::Home, parent: None, name: format!("{number}"), keep_out_of_photos: false };
        let folder = emil.create_folder(&new).await.unwrap();
        for file in 0..10 {
            let there = Destination { space: Audience::Home, parent: Some(folder.id) };
            upload(&emil, there, &format!("{number} {file}.txt"), CONTENTS[0]).await;
        }
    }
    let mut one = Computer::new(emil.clone(), "Emil");
    one.has("Everyone at home/11/11 9.txt").await;
    one.settled().await;

    let now: Look = Arc::new(Mutex::new((PathBuf::new(), Instant::now(), Vec::new())));
    let is_over = Arc::<AtomicBool>::default();
    let looking = {
        let (path, now, is_over) = (one.place.path.clone(), now.clone(), is_over.clone());
        std::thread::spawn(move || {
            while !is_over.load(Ordering::SeqCst) {
                look(&path, &now);
            }
        })
    };
    // And one that does it in another way. It writes a line each time it is through.
    let lines = tempfile::NamedTempFile::new().unwrap();
    let script = format!(
        "while ($true) {{ $all = @(Get-ChildItem -Recurse -Force -ErrorAction SilentlyContinue -LiteralPath '{}'); \
         [Console]::Out.WriteLine($all.Count); [Console]::Out.Flush() }}",
        one.place.path.display()
    );
    let mut other = Stops(
        Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdout(lines.reopen().unwrap())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let count = || std::fs::read_to_string(lines.path()).unwrap_or_default().lines().count();
    let begin = Instant::now();
    while count() == 0 {
        assert!(begin.elapsed() < SOON, "PowerShell does not begin");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let mut stuck = Vec::new();
    for turn in 0..8 {
        // Some programs hold on to a folder, so it may take a second try until all of it is gone.
        let left = one.drive.take().unwrap().leave().await;
        let gone = one.place.path.clone();
        eprintln!("{turn}: {left:?}, there is still one: {}", gone.exists());
        let before = count();
        let begin = Instant::now();
        while count() < before + 2 && begin.elapsed() < Duration::from_secs(10) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if count() < before + 2 {
            stuck.push(format!("turn {turn}: PowerShell, after {left:?}"));
        }
        let (folder, since, seen) = now.lock().clone();
        if since.elapsed() > Duration::from_secs(5) {
            stuck.push(format!("turn {turn}: {} after {} things", folder.display(), seen.len()));
        }
        if !stuck.is_empty() {
            break;
        }
        one.start();
        one.has("Everyone at home/11/11 9.txt").await;
        one.settled().await;
    }
    is_over.store(true, Ordering::SeqCst);
    let ended = other.0.try_wait().unwrap();
    drop(other);
    assert!(stuck.is_empty() && ended.is_none(), "{stuck:#?} {ended:?}");
    looking.join().unwrap();
    if one.drive.is_none() {
        one.start();
    }
    one.settled().await;
    let (left, files) = one.leave().await;
    assert_eq!(left, Left::Nothing, "{files:?}");
}
