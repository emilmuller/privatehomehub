//! The photos and letters of a conversation, one after the other in a window of their own, without another program.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, RenderImage, SharedString};
use hub_app::{
    Account, Thing, failure, on_change, online,
    words::{at, size},
};
use hub_client::{
    Error,
    protocol::{
        Audience, Destination,
        mail::{MAIL as TOPIC, Mail, MailFile, Thread},
    },
};
use hub_viewer_ui::{Content, Item, Look, Looker, Source, Work, looks_at};
use uuid::Uuid;

use crate::{
    ENVELOPE, MAIL,
    looks::{Looks, Sheet},
};

/// Before the ids in the key of such a window.
const FILE: &str = "file/";

/// Has the file of a mail brought here.
pub fn fetch(mail: Uuid, file: u32, cx: &App) -> Box<dyn FnOnce(PathBuf) -> Work + Send> {
    let session = Account::session(cx);
    Box::new(move |path| {
        Box::pin(async move {
            let content = session.mail_file(mail, file).await?;
            tokio::fs::write(path, content).await.map_err(|error| Error::Disk(error.into()))
        })
    })
}

/// Each file of a mail has an id of its own, by its place there.
pub fn id_of(mail: Uuid, file: u32) -> Uuid {
    Uuid::from_u128(mail.as_u128() ^ (u128::from(file) + 1))
}

fn key_of(thread: Uuid, mail: Uuid, file: u32) -> SharedString {
    format!("{}:{FILE}{thread}/{mail}/{file}", MAIL.id).into()
}

/// Whose file it is, and its place there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Of {
    mail: Uuid,
    file: u32,
}

fn item(thread: Uuid, mail: &Mail, file: &MailFile) -> Item<Of> {
    let from = if mail.is_mine { "From you".to_owned() } else { format!("From {}", mail.from.called()) };
    Item {
        id: id_of(mail.id, file.index),
        key: key_of(thread, mail.id, file.index),
        title: file.name.clone().into(),
        detail: format!("{from}, {}, {}", at(mail.at), size(file.size.cast_signed())).into(),
        file: file.name.clone().into(),
        is_paper: !file.is_photo(),
        what: Of { mail: mail.id, file: file.index },
    }
}

/// A file of a conversation, and all the others in it that the app can show are next to it.
pub fn file_of(thread: &Thread, mail: Uuid, file: &MailFile) -> Thing {
    let (id, all) = (thread.line.id, items_of(thread));
    window(id, mail, file.index, file.name.clone(), Some(all))
}

/// The same for one that comes back after the app was closed.
pub fn thing(key: &str, _: &mut App) -> Option<Thing> {
    let mut parts = key.strip_prefix(FILE)?.split('/');
    let (thread, mail) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    Some(window(thread, mail, parts.next()?.parse().ok()?, "Attachment", None))
}

fn window(thread: Uuid, mail: Uuid, file: u32, title: impl Into<SharedString>, seen: Option<Vec<Item<Of>>>) -> Thing {
    let about = (key_of(thread, mail, file), title, ENVELOPE);
    looks_at(id_of(mail, file), about, "", move |cx| {
        let seen = seen.clone();
        Attachments(cx.new(|cx| Attached::new(thread, seen, cx)), Looks::of(cx))
    })
}

/// Everything that the app can show, whichever mail it came with.
fn items_of(thread: &Thread) -> Vec<Item<Of>> {
    let files = thread.mails.iter().flat_map(|mail| mail.files.iter().map(move |file| (mail, file)));
    files.filter(|(_, file)| file.has_look()).map(|(mail, file)| item(thread.line.id, mail, file)).collect()
}

/// Keeps up with a conversation as long as a window shows its files.
struct Attached {
    thread: Uuid,
    seen: Option<Vec<Item<Of>>>,
    trouble: Option<SharedString>,
}

impl Attached {
    fn new(thread: Uuid, seen: Option<Vec<Item<Of>>>, cx: &mut Context<Self>) -> Self {
        on_change(cx, &[TOPIC], Self::load);
        let mut this = Self { thread, seen, trouble: None };
        if this.seen.is_none() {
            this.load(cx);
        }
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (session, thread) = (Account::session(cx), self.thread);
        let answer = online(cx, async move { session.mail_thread(thread).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(thread) => (this.seen, this.trouble) = (Some(items_of(&thread)), None),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
    }
}

struct Attachments(Entity<Attached>, Entity<Looks>);

impl Source for Attachments {
    type What = Of;

    fn content(&self, cx: &mut App) -> Content<Of> {
        let attached = self.0.read(cx);
        match (&attached.seen, &attached.trouble) {
            (Some(seen), _) => Content::Here(seen.clone()),
            (None, Some(why)) => Content::Failed(why.clone()),
            (None, None) => Content::Coming,
        }
    }

    fn look(&self, item: &Item<Of>, cx: &mut App) -> Look {
        let Of { mail, file } = item.what;
        self.1.update(cx, |looks, cx| {
            if looks.has_failed(Sheet { mail, file, page: 0, is_large: true }) {
                return Look::Nothing;
            }
            match looks.look(mail, file, cx) {
                None => Look::Coming,
                Some(look) if look.pages.is_empty() => Look::Nothing,
                Some(look) => Look::Pages(look.pages.clone()),
            }
        })
    }

    fn picture(&self, item: &Item<Of>, page: u32, is_large: bool, cx: &mut App) -> Option<Arc<RenderImage>> {
        let Of { mail, file } = item.what;
        let sheet = Sheet { mail, file, page, is_large };
        // The small ones of all pages are only there if a list has them. Nobody waits for one while the large one comes.
        self.1.update(cx, |looks, cx| if is_large || page == 0 { looks.picture(sheet, cx) } else { looks.known(sheet) })
    }

    fn fetch(&self, item: &Item<Of>, cx: &App) -> Box<dyn FnOnce(PathBuf) -> Work + Send> {
        fetch(item.what.mail, item.what.file, cx)
    }

    fn keep(&self, item: &Item<Of>, cx: &App) -> Work {
        let (session, Of { mail, file }) = (Account::session(cx), item.what);
        Box::pin(async move {
            session.keep_mail_file(mail, file, &Destination { space: Audience::Private, parent: None }).await.map(drop)
        })
    }

    fn watch(&self, cx: &mut Context<Looker<Self>>) {
        cx.observe(&self.0, Looker::follow).detach();
        cx.observe(&self.1, Looker::follow).detach();
    }
}
