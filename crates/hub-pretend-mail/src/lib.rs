//! A mail service that is only made up, for tests and for the test home. It speaks as much IMAP and SMTP as the hub
//! needs, without encryption and only on this computer.
//!
//! Its mailboxes know each other: what one sends to another arrives there.

mod imap;
mod smtp;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use tokio::{net::TcpListener, sync::watch, task::JoinSet};

/// What the servers can do besides what all of them do. Real ones differ a lot.
#[derive(Debug, Clone, Copy)]
pub struct Skills {
    pub idle: bool,
    pub moves: bool,
    pub counts: bool,
    pub expunges_some: bool,
    /// Whether folders say what they are for.
    pub marks: bool,
}

impl Skills {
    pub const ALL: Self = Self { idle: true, moves: true, counts: true, expunges_some: true, marks: true };
    pub const NONE: Self = Self { idle: false, moves: false, counts: false, expunges_some: false, marks: false };
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Letter {
    pub uid: u32,
    pub flags: BTreeSet<String>,
    pub state: u64,
    pub came: Timestamp,
    pub raw: Vec<u8>,
}

impl Letter {
    pub fn is(&self, flag: &str) -> bool {
        self.flags.contains(flag)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.raw).into_owned()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Folder {
    /// Such as `\Sent`.
    mark: Option<String>,
    validity: u32,
    next_uid: u32,
    letters: Vec<Letter>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Mailbox {
    password: String,
    folders: BTreeMap<String, Folder>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Post {
    mailboxes: BTreeMap<String, Mailbox>,
    state: u64,
    /// Everything that somebody sent: from, to and the mail.
    sent: Vec<Sent>,
    refuses: Option<String>,
    /// Where it listened the last time. Whoever knew it then still finds it.
    #[serde(default)]
    ports: [u16; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sent {
    pub from: String,
    pub to: Vec<String>,
    pub raw: Vec<u8>,
}

/// The servers run for as long as one of these exists. Cheap to clone.
#[derive(Clone)]
pub struct PretendMail(Arc<Inner>);

struct Inner {
    address: String,
    office: Office,
    _running: JoinSet<()>,
}

#[derive(Clone)]
struct Office {
    post: Arc<Mutex<Post>>,
    skills: Skills,
    /// Counts up whenever something changes.
    news: watch::Sender<u64>,
    /// Where everything is kept, if it should still be there the next time.
    file: Option<Arc<PathBuf>>,
}

impl Office {
    fn post(&self) -> MutexGuard<'_, Post> {
        self.post.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<T>(&self, change: impl FnOnce(&mut Post) -> T) -> T {
        let result = {
            let mut post = self.post();
            let result = change(&mut post);
            if let Some(file) = &self.file {
                // It is only made up, so nothing is lost that matters.
                let _ = serde_json::to_vec(&*post).map(|all| fs::write(file.as_path(), all));
            }
            result
        };
        self.news.send_modify(|count| *count += 1);
        result
    }

    /// Whether this is the password, or for signing in on a page, the key.
    fn lets_in(&self, email: &str, password: &str) -> bool {
        self.post().mailboxes.get(email).is_some_and(|mailbox| mailbox.password == password)
    }
}

impl Post {
    fn put(&mut self, email: &str, folder: &str, raw: &[u8], flags: &[&str], came: Timestamp) -> Option<u32> {
        self.state += 1;
        let state = self.state;
        let folders = &mut self.mailboxes.get_mut(email)?.folders;
        // Where a folder has everything, it has each mail once, and the others are labels.
        let is_all = |folder: &Folder| folder.mark.as_deref() == Some("\\All");
        let is_left_out = |name: &str| ["Trash", "Spam"].iter().any(|left_out| name.ends_with(left_out));
        if let Some(name) = folders.iter().find(|(_, folder)| is_all(folder)).map(|(name, _)| name.clone()) {
            if let Some(known) = folders[&name].letters.iter().find(|letter| letter.raw == raw && name == folder) {
                return Some(known.uid);
            }
            let is_there = folders[&name].letters.iter().any(|letter| letter.raw == raw);
            if name != folder && !is_there && !is_left_out(folder) {
                self.put(email, &name, raw, flags, came);
            }
        }
        let folder = self.mailboxes.get_mut(email)?.folders.get_mut(folder)?;
        let uid = folder.next_uid;
        folder.next_uid += 1;
        let flags = flags.iter().map(|flag| (*flag).to_owned()).collect();
        folder.letters.push(Letter { uid, flags, state, came, raw: raw.to_vec() });
        Some(uid)
    }

    /// Takes letters out of a folder for good. Where all mail is in one folder, drafts are not only labels: they leave that
    /// one, too, and end up in the trash if a program removes them, as at Gmail.
    fn take_out(&mut self, email: &str, folder: &str, by_program: bool, goes: impl Fn(&Letter) -> bool) {
        self.state += 1;
        let Some(folders) = self.mailboxes.get_mut(email).map(|mailbox| &mut mailbox.folders) else { return };
        let Some(from) = folders.get_mut(folder) else { return };
        let is_drafts = from.mark.as_deref() == Some("\\Drafts");
        let (gone, stays) = std::mem::take(&mut from.letters).into_iter().partition(goes);
        from.letters = stays;
        let gone: Vec<Letter> = gone;
        let all = folders.values_mut().find(|folder| folder.mark.as_deref() == Some("\\All"));
        let Some(all) = all.filter(|_| is_drafts) else { return };
        all.letters.retain(|letter| !gone.iter().any(|gone| gone.raw == letter.raw));
        for letter in gone.into_iter().filter(|_| by_program) {
            self.put(email, "Trash", &letter.raw, &["\\Seen"], letter.came);
        }
    }

    fn add_folder(&mut self, email: &str, name: &str, mark: Option<&'static str>) {
        self.state += 1;
        let validity = self.state as u32;
        if let Some(mailbox) = self.mailboxes.get_mut(email) {
            let mark = mark.map(str::to_owned);
            let folder = Folder { mark, validity, next_uid: 1, letters: vec![] };
            mailbox.folders.entry(name.into()).or_insert(folder);
        }
    }
}

/// At this port, or at another one if somebody else has it by now.
async fn listen(port: u16) -> io::Result<TcpListener> {
    match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
        Err(_) if port != 0 => TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await,
        listener => listener,
    }
}

impl PretendMail {
    pub async fn start(skills: Skills) -> io::Result<Self> {
        Self::run(skills, Post::default(), None).await
    }

    /// The same with everything that was in it the last time, as `file` has it.
    pub async fn start_with(skills: Skills, file: &Path) -> io::Result<Self> {
        let post = fs::read(file).ok().and_then(|all| serde_json::from_slice(&all).ok()).unwrap_or_default();
        Self::run(skills, post, Some(Arc::new(file.to_owned()))).await
    }

    async fn run(skills: Skills, mut post: Post, file: Option<Arc<PathBuf>>) -> io::Result<Self> {
        let (imap, smtp) = (listen(post.ports[0]).await?, listen(post.ports[1]).await?);
        post.ports = [imap.local_addr()?.port(), smtp.local_addr()?.port()];
        let office = Office { post: Arc::new(Mutex::new(post)), skills, news: watch::Sender::new(0), file };
        let address = format!("{}/{}", imap.local_addr()?, smtp.local_addr()?);
        let mut running = JoinSet::new();
        let (one, other) = (office.clone(), office.clone());
        running.spawn(async move {
            let mut talks = JoinSet::new();
            while let Ok((stream, _)) = imap.accept().await {
                talks.spawn(imap::talk(stream, one.clone()));
            }
        });
        running.spawn(async move {
            let mut talks = JoinSet::new();
            while let Ok((stream, _)) = smtp.accept().await {
                talks.spawn(smtp::talk(stream, other.clone()));
            }
        });
        Ok(Self(Arc::new(Inner { address, office, _running: running })))
    }

    /// Both servers, the way the hub wants to know it.
    pub fn address(&self) -> &str {
        &self.0.address
    }

    pub fn add_mailbox(&self, email: &str, password: &str) {
        self.0.office.change(|post| {
            post.mailboxes.insert(email.into(), Mailbox { password: password.into(), folders: BTreeMap::new() });
            for (name, mark) in [
                ("INBOX", None),
                ("Sent", Some("\\Sent")),
                ("Drafts", Some("\\Drafts")),
                ("Junk", Some("\\Junk")),
                ("Trash", Some("\\Trash")),
            ] {
                post.add_folder(email, name, mark);
            }
        });
    }

    pub fn add_folder(&self, email: &str, name: &str, mark: Option<&'static str>) {
        self.0.office.change(|post| post.add_folder(email, name, mark));
    }

    pub fn set_password(&self, email: &str, password: &str) {
        self.0.office.change(|post| {
            if let Some(mailbox) = post.mailboxes.get_mut(email) {
                mailbox.password = password.into();
            }
        });
    }

    /// Something new arrives in the inbox.
    pub fn deliver(&self, email: &str, raw: &str) {
        self.put(email, "INBOX", raw, &[], Timestamp::now());
    }

    pub fn put(&self, email: &str, folder: &str, raw: &str, flags: &[&str], came: Timestamp) -> Option<u32> {
        let raw = raw.replace("\r\n", "\n").replace('\n', "\r\n");
        self.0.office.change(|post| post.put(email, folder, raw.as_bytes(), flags, came))
    }

    /// Somebody did something with a mail in another program.
    pub fn flag(&self, email: &str, folder: &str, uid: u32, flag: &str, on: bool) {
        self.0.office.change(|post| {
            post.state += 1;
            let state = post.state;
            let folder = post.mailboxes.get_mut(email).and_then(|mailbox| mailbox.folders.get_mut(folder));
            if let Some(letter) = folder.and_then(|folder| folder.letters.iter_mut().find(|letter| letter.uid == uid)) {
                if on {
                    letter.flags.insert(flag.into())
                } else {
                    letter.flags.remove(flag)
                };
                letter.state = state;
            }
        });
    }

    pub fn remove(&self, email: &str, folder: &str, uid: u32) {
        self.0.office.change(|post| post.take_out(email, folder, false, |letter| letter.uid == uid));
    }

    pub fn letters(&self, email: &str, folder: &str) -> Vec<Letter> {
        let post = self.0.office.post();
        let folder = post.mailboxes.get(email).and_then(|mailbox| mailbox.folders.get(folder));
        folder.map(|folder| folder.letters.clone()).unwrap_or_default()
    }

    pub fn sent(&self) -> Vec<Sent> {
        self.0.office.post().sent.clone()
    }

    /// From now on nothing can be sent, for this reason.
    pub fn refuse_to_send(&self, why: Option<&str>) {
        self.0.office.change(|post| post.refuses = why.map(str::to_owned));
    }
}
