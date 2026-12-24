//! A mail service that is only made up, for tests and for the test home. It speaks as much IMAP and SMTP as the hub
//! needs, without encryption and only on this computer.
//!
//! Its mailboxes know each other: what one sends to another arrives there.

mod imap;
mod smtp;

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::Ipv4Addr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use jiff::Timestamp;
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

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone, Default)]
struct Folder {
    /// Such as `\Sent`.
    mark: Option<&'static str>,
    validity: u32,
    next_uid: u32,
    letters: Vec<Letter>,
}

#[derive(Debug, Default)]
struct Mailbox {
    password: String,
    folders: BTreeMap<String, Folder>,
}

#[derive(Debug, Default)]
struct Post {
    mailboxes: BTreeMap<String, Mailbox>,
    state: u64,
    /// Everything that somebody sent: from, to and the mail.
    sent: Vec<Sent>,
    refuses: Option<String>,
}

#[derive(Debug, Clone)]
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
}

impl Office {
    fn post(&self) -> MutexGuard<'_, Post> {
        self.post.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<T>(&self, change: impl FnOnce(&mut Post) -> T) -> T {
        let result = change(&mut self.post());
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
        let folder = self.mailboxes.get_mut(email)?.folders.get_mut(folder)?;
        let uid = folder.next_uid;
        folder.next_uid += 1;
        let flags = flags.iter().map(|flag| (*flag).to_owned()).collect();
        folder.letters.push(Letter { uid, flags, state, came, raw: raw.to_vec() });
        Some(uid)
    }

    fn add_folder(&mut self, email: &str, name: &str, mark: Option<&'static str>) {
        self.state += 1;
        let validity = self.state as u32;
        if let Some(mailbox) = self.mailboxes.get_mut(email) {
            let folder = Folder { mark, validity, next_uid: 1, letters: vec![] };
            mailbox.folders.entry(name.into()).or_insert(folder);
        }
    }
}

impl PretendMail {
    pub async fn start(skills: Skills) -> io::Result<Self> {
        let office = Office { post: Default::default(), skills, news: watch::Sender::new(0) };
        let (imap, smtp) =
            (TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?, TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?);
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
                if on { letter.flags.insert(flag.into()) } else { letter.flags.remove(flag) };
                letter.state = state;
            }
        });
    }

    pub fn remove(&self, email: &str, folder: &str, uid: u32) {
        self.0.office.change(|post| {
            post.state += 1;
            if let Some(folder) = post.mailboxes.get_mut(email).and_then(|mailbox| mailbox.folders.get_mut(folder)) {
                folder.letters.retain(|letter| letter.uid != uid);
            }
        });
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
