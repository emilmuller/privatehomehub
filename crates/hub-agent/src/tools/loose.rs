//! Files that are not among those of the hub: what people sent in a chat, and what came with an email. They are used
//! where they are, so nobody has to save them first.

use std::{borrow::Cow, fmt, str::FromStr};

use hub_files::Loose;
use hub_protocol::{Keep, Kept, changes::How, mail::MailFile};
use hub_words::shortened;
use jiff::tz::TimeZone;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Work, library, mail, reading::viewer};
use crate::{
    account::WorksFor,
    backs::Back,
    clock,
    post::{Listener, SentFile},
    recorder,
    secrecy::Secrecy,
};

/// Larger ones would not fit into the memory of a small computer.
const LARGEST: u64 = 100 << 20;

/// What the AI calls a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum FileId {
    /// Of the hub, or sent in a chat.
    Id(Uuid),
    Mail {
        mail: Uuid,
        file: u32,
    },
}

impl fmt::Display for FileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => write!(f, "{id}"),
            Self::Mail { mail, file } => write!(f, "{mail}/{file}"),
        }
    }
}

impl FromStr for FileId {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let known = match text.trim().split_once('/') {
            None => text.trim().parse().ok().map(Self::Id),
            Some((mail, file)) => {
                mail.parse().ok().zip(file.parse().ok()).map(|(mail, file)| Self::Mail { mail, file })
            }
        };
        known.ok_or_else(|| format!("“{text}” is not the id of a file. Take one that another tool gave you"))
    }
}

impl TryFrom<String> for FileId {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl JsonSchema for FileId {
    fn schema_name() -> Cow<'static, str> {
        "FileId".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

/// Where a file is.
enum Origin {
    Chat(SentFile),
    Mail { mail: Uuid, file: u32 },
}

pub struct Found {
    pub name: String,
    mime: String,
    pub size: u64,
    pub secrecy: Secrecy,
    /// Such as “sent by Anna in a chat”.
    from: String,
    origin: Origin,
}

/// None if there is no such file, or if this one is not for whoever the AI works for.
pub async fn find(work: &Work, id: FileId, zone: &TimeZone) -> Result<Option<Found>, Failure> {
    let (listener, secrecy) = match &work.account.works_for {
        WorksFor::Person { user, .. } => (Listener::Account(*user), Secrecy::Own),
        // Everybody there knows what was sent there.
        WorksFor::Chat(chat) => (Listener::Everyone { chat: chat.room().chat }, Secrecy::Open),
        WorksFor::Home | WorksFor::Group(_) => return Ok(None),
    };
    Ok(match id {
        FileId::Id(id) => {
            let Some(chats) = work.account.hub.post.chats() else { return Ok(None) };
            chats.sent(listener, id).await.map(|sent| Found {
                name: sent.name.clone(),
                mime: sent.mime.clone(),
                size: sent.size,
                secrecy,
                from: format!("sent by {} in a chat, {}", sent.by, clock::written(sent.at, zone)),
                origin: Origin::Chat(sent),
            })
        }
        FileId::Mail { mail, file } => {
            let files: Vec<MailFile> = mail::get(work, format!("/mail/mails/{mail}/files")).await?;
            files.into_iter().find(|known| known.index == file).map(|known| Found {
                name: known.name,
                mime: known.mime,
                size: known.size,
                secrecy,
                from: "came with an email".into(),
                origin: Origin::Mail { mail, file },
            })
        }
    })
}

impl Found {
    /// What the AI needs to know to talk about it and to use it.
    pub fn about(&self, id: FileId) -> String {
        format!("“{}” ({}, id {id})", shortened(&self.name, 200), self.from)
    }

    pub async fn open(&self, work: &Work) -> Result<Loose, Failure> {
        if self.size > LARGEST {
            let (name, size) = (&self.name, self.size >> 20);
            return Err(Failure(format!("“{name}” has {size} MB, and you can open up to {} MB", LARGEST >> 20)));
        }
        let content = match &self.origin {
            Origin::Chat(sent) => {
                let chats = work.account.hub.post.chats().ok_or_else(|| Failure("The chats aren't open yet".into()))?;
                chats.fetch(sent).await?
            }
            Origin::Mail { mail, file } => mail::fetch(work, format!("/mail/mails/{mail}/files/{file}")).await?,
        };
        Ok(Loose { name: self.name.clone(), mime: self.mime.clone(), content })
    }

    /// A small picture that was sent along, for what is too large itself.
    pub async fn preview(&self, work: &Work) -> Result<Option<Loose>, Failure> {
        let (Origin::Chat(sent), Some(chats)) = (&self.origin, work.account.hub.post.chats()) else { return Ok(None) };
        let Some(preview) = sent.preview() else { return Ok(None) };
        let content = chats.fetch(&preview).await?;
        Ok(Some(Loose { name: preview.name, mime: preview.mime, content }))
    }

    fn is_from_a_guest(&self) -> bool {
        matches!(&self.origin, Origin::Chat(sent) if sent.is_from_a_guest)
    }

    /// Whether it is a photo, another picture or a video, so that there is nothing to read.
    pub fn is_seen(&self) -> bool {
        self.mime.starts_with("image/") || self.mime.starts_with("video/")
    }

    pub fn is_too_large(&self) -> bool {
        self.size > LARGEST
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct KeepFileInput {
    /// As the email or the chat shows it.
    id: FileId,
}

pub struct KeepFile;

impl Job for KeepFile {
    type Input = KeepFileInput;
    const NAME: &'static str = "keep_file";
    const ABOUT: &'static str = "Saves a file from a chat or an email among the person's own photos and files, where nobody \
        else sees it. Do it without being asked with a document that they will need again, such as a ticket, a contract, an \
        invoice, a certificate or the manual of something they bought, and with one that you make an event, a to-do or \
        anything else from. Not with advertising, logos of a signature, or what only matters today. If they have the same \
        file already, you get that one. The hub chooses the folder for a new one, so only use change_files if they want it \
        in a certain place. If it belongs to an event or something else, attach it there instead, which saves it as well. \
        To read a file, open it where it is.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        match input.id {
            FileId::Id(_) => "Saving a file from a chat".into(),
            FileId::Mail { .. } => "Saving a file from an email".into(),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let found = find(work, input.id, &mail::zone(work).await?).await?;
        let found = found.ok_or_else(|| Failure(format!("They have no file with the id {}", input.id)))?;
        let kept = keep(work, input.id, &found).await?;
        recorder::about([&*kept.file.name]);
        Ok(Output::new(said_of(&found.name, &kept), Secrecy::Own))
    }
}

/// Keeps it among the files of the person, see [`hub_files::Files::keep`].
pub async fn keep(work: &Work, id: FileId, found: &Found) -> Result<Kept, Failure> {
    let kept: Kept = match id {
        FileId::Mail { mail, file } => {
            mail::post(work, &format!("/mail/mails/{mail}/files/{file}/keep"), &Keep::UNSORTED).await?
        }
        FileId::Id(_) => {
            let Loose { name, mime, content } = found.open(work).await?;
            let me = viewer(work).await?;
            let me = if found.is_from_a_guest() { me.handing_on() } else { me };
            work.account.hub.files.keep(&me, name, mime, content).await?
        }
    };
    if !kept.was_there {
        let told = library::told(How::Added, &kept.file);
        work.can_go_back(Back::ToTrash { id: kept.file.id }, vec![told]).await?;
    }
    Ok(kept)
}

/// What became of a file that was called `name`, for the AI.
pub fn said_of(name: &str, kept: &Kept) -> String {
    let Kept { file, was_there } = kept;
    match was_there {
        true if file.name == name => format!("“{name}” was in their files already. Its id is {}.", file.id),
        true => format!("“{name}” was in their files already, as “{}”. Its id is {}.", file.name, file.id),
        false => format!("“{name}” is in their files now. Its id is {}.", file.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_called_what_the_tools_call_them() {
        let id = Uuid::from_u128(7);
        for file in [FileId::Id(id), FileId::Mail { mail: id, file: 2 }] {
            assert_eq!(file.to_string().parse(), Ok(file));
        }
        for wrong in ["", "2", "invoice.pdf", &format!("{id}/"), &format!("{id}/two")] {
            assert!(wrong.parse::<FileId>().is_err(), "{wrong}");
        }
    }
}
