//! Carries photos and files between the hub and the folder where a conversation works, so that programs there can work
//! with them, and so that what the AI made there can be kept and shared.

use base64::{Engine, engine::general_purpose::STANDARD};
use hub_files::FilesError;
use hub_protocol::{
    Audience, Destination, File, FileKind,
    ai::{
        Content,
        computers::{COPIES_STAY, THE_HUB},
    },
};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{
    Failure, Job, Output, Request, Work,
    computer::{There, on_lent, to_change, works_with_files},
    loose::{self, FileId, Found},
    page,
    reading::viewer,
};
use crate::{
    books::{Body, Entry, Talk},
    clock,
    parcels::Load,
    recorder,
    secrecy::Secrecy,
};

fn how_many(count: usize) -> String {
    match count {
        1 => "a file".into(),
        count => format!("{count} files"),
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct BringFilesInput {
    /// Photos, videos and files of the hub, or from a chat or an email, by their ids.
    #[serde(default)]
    ids: Vec<FileId>,
    /// Also the pictures that the person added to the conversation last. They have no ids.
    #[serde(default)]
    pictures: bool,
    /// The name of a page of the wiki, such as a skill, to copy the files that belong to it.
    #[serde(default)]
    of_page: Option<String>,
}

pub struct BringFiles;

impl Job for BringFiles {
    type Input = There<BringFilesInput>;
    const NAME: &'static str = "bring_files";
    const ABOUT: &'static str = "Copies photos, videos and files from the hub, a chat or an email into the folder where you work, so that \
        Python and commands can use them. The originals stay as they are. search finds their ids.";
    const CHANGES: bool = true;
    const IS_ON_THE_COMPUTER: bool = true;
    const IS_WITH_THE_HUB: bool = true;

    fn title(input: &Self::Input) -> String {
        match (&input.what.of_page, input.what.ids.len()) {
            (Some(page), _) => format!("Copying the files of “{page}” to the folder"),
            (None, 0) => "Copying the picture to the folder".into(),
            (None, count) => format!("Copying {} to the folder", how_many(count)),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        works_with_files(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let (place, mut names, mut secrecy) = (input.place(work)?, vec![], Secrecy::Open);
        for file in files(work, &input.what.ids).await? {
            names.push(file.name().to_owned());
            secrecy = secrecy.and(file.secrecy());
        }
        if let Some(page) = &input.what.of_page {
            names.extend(
                page::files(work, page).await?.into_iter().map(|(page, file, _)| format!("{page}/{}", file.path)),
            );
        }
        let question = format!("Copy {} to this folder on {}?", how_many(names.len().max(1)), place.name);
        let asked = to_change(place, "", question, names.join("\n"))?;
        on_lent(work, place, asked, secrecy).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let (computer, viewer, input) = (input.place(work)?, viewer(work).await?, &input.what);
        let files = files(work, &input.ids).await?;
        // Whoever may not know about the file may not see either what becomes of it.
        let mut secrecy = files.iter().map(Carried::secrecy).fold(Secrecy::Open, Secrecy::and);
        work.mark(secrecy.clone()).await?;
        let mut there = vec![];
        for (file, id) in files.into_iter().zip(&input.ids) {
            recorder::about([file.name()]);
            let (name, size, load) = match file {
                Carried::Kept(file) => (file.name, file.size, Load::File(viewer.clone(), file.id)),
                Carried::Loose(found) => {
                    let file = found.open(work).await?;
                    (file.name, file.content.len() as u64, Load::Loose(file.content))
                }
            };
            let called = work.account.bring(computer, "", &name, size, load).await?;
            there.push(format!("- {called} (id {id})"));
        }
        if let Some(name) = &input.of_page {
            let files = page::files(work, name).await?;
            if files.is_empty() {
                return Err(Failure(format!("No files belong to a page called “{name}”")));
            }
            for (page, file, may_know) in files {
                work.mark(may_know.clone()).await?;
                secrecy = secrecy.and(may_know);
                let path = format!("{}/{}", page.replace('/', " "), file.path);
                let (within, name) = path.rsplit_once('/').unwrap_or(("", &path));
                let size = file.bytes.len() as u64;
                let called = work.account.bring(computer, within, name, size, Load::Loose(file.bytes.into())).await?;
                there.push(format!("- {called}"));
            }
        }
        if input.pictures {
            let path = work.account.books.path(work.talk.head).await?;
            for (number, (media_type, data)) in latest_pictures(&path).into_iter().enumerate() {
                let picture = STANDARD.decode(data)?;
                let ending = media_type.strip_prefix("image/").unwrap_or("png").replace("jpeg", "jpg");
                let name = format!("picture {}.{ending}", number + 1);
                let size = picture.len() as u64;
                let called = work.account.bring(computer, "", &name, size, Load::Loose(picture.into())).await?;
                there.push(format!("- {called}"));
            }
        }
        if there.is_empty() {
            return Err(Failure("There are no pictures in the conversation, and no ids were given".into()));
        }
        let mut text = format!("Now in the folder:\n{}", there.join("\n"));
        if computer.device_id == THE_HUB {
            text += &format!("\n[Copies that aren't used for {COPIES_STAY} days are deleted. Bring them again then.]");
        }
        Ok(Output::new(text, secrecy))
    }
}

/// Something to carry to a folder.
enum Carried {
    Kept(Box<File>),
    /// From a chat or an email.
    Loose(Found),
}

impl Carried {
    fn name(&self) -> &str {
        match self {
            Self::Kept(file) => &file.name,
            Self::Loose(found) => &found.name,
        }
    }

    fn secrecy(&self) -> Secrecy {
        match self {
            Self::Kept(file) => file.space.into(),
            Self::Loose(found) => found.secrecy.clone(),
        }
    }
}

/// The files with these ids. Only what is stored on this hub can be copied from here.
async fn files(work: &Work, ids: &[FileId]) -> Result<Vec<Carried>, Failure> {
    let viewer = viewer(work).await?;
    let zone = clock::zone(&work.account.time_zone().await?);
    let mut files = vec![];
    for id in ids {
        let file = match id {
            FileId::Id(id) => match work.account.hub.files.file(&viewer, *id).await {
                Err(FilesError::NotFound) => None,
                file => Some(file?),
            },
            FileId::Mail { .. } => None,
        };
        let Some(file) = file else {
            let found = loose::find(work, *id, &zone).await?;
            let nothing = || Failure(format!("There is no file with the id {id}. Take one that another tool gave you"));
            files.push(Carried::Loose(found.ok_or_else(nothing)?));
            continue;
        };
        if file.kind == FileKind::Folder {
            return Err(Failure(format!("“{}” is a folder. open shows what is in it", file.name)));
        }
        if let Some(home) = &file.home {
            let (file, home) = (&file.name, &home.name);
            return Err(Failure(format!("“{file}” is in the home “{home}”. Copy it to this one first: change_files")));
        }
        files.push(Carried::Kept(Box::new(file)));
    }
    Ok(files)
}

/// The pictures of the last message that has any.
fn latest_pictures(path: &[Entry]) -> Vec<(&str, &str)> {
    let of_a_person = path.iter().rev().filter_map(|entry| match &entry.body {
        Body::Person { content, .. } => Some(content),
        _ => None,
    });
    let pictures = of_a_person.map(|content| {
        let pictures = content.iter().filter_map(|part| match part {
            Content::Image { media_type, data } => Some((media_type.as_str(), data.as_str())),
            _ => None,
        });
        pictures.collect::<Vec<_>>()
    });
    pictures.into_iter().find(|pictures| !pictures.is_empty()).unwrap_or_default()
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveToHubInput {
    /// Files in the folder where you work.
    paths: Vec<String>,
}

pub struct SaveToHub;

impl Job for SaveToHub {
    type Input = There<SaveToHubInput>;
    const NAME: &'static str = "save_to_hub";
    const ABOUT: &'static str = "Saves files from the folder where you work to the hub, among the person's own photos and \
        files, where they find them on all of their devices and nobody else sees them. With the ids, change_files can \
        share them and arrange_photos can put them into an album. People see what you make in the conversation \
        already, so only do this when they want to keep, share or use it elsewhere.";
    const CHANGES: bool = true;
    const IS_ON_THE_COMPUTER: bool = true;
    const IS_WITH_THE_HUB: bool = true;

    fn title(input: &Self::Input) -> String {
        match &input.what.paths[..] {
            [path] => format!("Saving {} to the hub", path.rsplit(['/', '\\']).next().unwrap_or(path)),
            paths => format!("Saving {} to the hub", how_many(paths.len())),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        works_with_files(talk)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let (computer, viewer) = (input.place(work)?, viewer(work).await?);
        let mut kept = vec![];
        for path in &input.what.paths {
            let to = Destination { space: Audience::Private, parent: None };
            let file = work.account.keep_from(computer.device_id, &computer.folder, path, &viewer, to).await?;
            recorder::about([&*file.name]);
            kept.push(format!("- “{}”, id {}", file.name, file.id));
        }
        Ok(Output::new(format!("Among the person's own files now:\n{}", kept.join("\n")), Secrecy::Own))
    }
}
