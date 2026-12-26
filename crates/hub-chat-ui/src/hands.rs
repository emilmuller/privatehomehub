//! The computers that the AI works on for this person, and what people ask them for. One of them is the one that this app
//! runs on, see `this_computer`. The others are reached through the hub, and everything works the same there.

use gpui_kit::{App, SharedString, Task, Window};
use hub_app::{Account, failure, go_to, kept, online};
use hub_client::protocol::ai::{
    Computer, Freedom,
    computers::{Ask, KeepFile, KnownComputer},
};
use hub_ui::{Icon, Picked};
use serde::de::DeserializeOwned;
use uuid::Uuid;

pub use crate::this_computer::{show_folder, start};
use crate::{assistant::Assistant, browse::browse, computers::COMPUTERS, this_computer};

/// What went wrong, in words for people.
pub type Told<T> = Result<T, SharedString>;

/// The one that this app runs on.
pub fn here(cx: &App) -> Uuid {
    cx.global::<Account>().me.device_id
}

/// Whether this is the computer that a conversation works on.
pub fn is_here(computer: &Computer, cx: &App) -> bool {
    here(cx) == computer.device_id
}

/// Whether it can be asked for something right now.
pub fn is_on(computer: Uuid, cx: &App) -> bool {
    computer == here(cx) || known(computer, cx).is_some_and(|known| known.is_on)
}

/// Whether commands run in a sandbox there.
pub fn has_sandbox(computer: Uuid, cx: &App) -> bool {
    known(computer, cx).is_some_and(|known| known.about.has_sandbox_for_commands)
}

fn known(computer: Uuid, cx: &App) -> Option<&KnownComputer> {
    kept::<Assistant>(cx)?.read(cx).computer(computer)
}

/// Such as `Emil's MacBook Air`.
pub fn name_of(computer: &Computer, cx: &App) -> SharedString {
    if is_here(computer, cx) {
        return "This computer".into();
    }
    // It may have another name by now.
    known(computer.device_id, cx).map_or(&computer.name, |known| &known.name).clone().into()
}

/// The same for one that only its id is known of.
pub fn name_by_id(computer: Uuid, cx: &App) -> SharedString {
    if computer == here(cx) {
        return "This computer".into();
    }
    known(computer, cx).map_or("Another computer".into(), |known| known.name.clone().into())
}

/// What the others call a computer, also the one that this app runs on.
pub fn own_name(computer: Uuid, cx: &App) -> String {
    known(computer, cx).map(|known| known.name.clone()).unwrap_or_default()
}

/// Such as `on this computer` or `on Emil's MacBook Air`.
pub fn on_which(computer: &Computer, cx: &App) -> SharedString {
    if is_here(computer, cx) { "on this computer".into() } else { format!("on {}", name_of(computer, cx)).into() }
}

/// Said where the AI can do nothing until somebody turns the computer on.
pub const OFF: &str = "Off or not connected";

/// Asks one of the person's computers for something. Each [`Ask`] says what it is answered with.
pub fn ask<T: DeserializeOwned + Send + 'static>(computer: Uuid, ask: Ask, cx: &mut App) -> Task<Told<T>> {
    if computer == here(cx) {
        return this_computer::ask(ask, cx);
    }
    let ai = Account::session(cx).ai();
    let answer = online(cx, async move { ai.ask_computer(computer, &ask).await });
    cx.spawn(async move |cx| match answer.await {
        Ok(answer) => Ok(answer),
        Err(error) => Err(cx.update(|cx| failure(&error, cx))),
    })
}

/// Puts files from a folder on that computer among the person's own on the hub.
pub fn save(computer: &Computer, paths: Vec<String>, cx: &mut App) -> Task<Told<()>> {
    let ai = Account::session(cx).ai();
    let (computer, folder) = (computer.device_id, computer.folder.clone());
    let saved = online(cx, async move {
        for path in paths {
            ai.keep_file(computer, &KeepFile { folder: folder.clone(), path }).await?;
        }
        Ok(())
    });
    cx.spawn(async move |cx| saved.await.map_err(|error| cx.update(|cx| failure(&error, cx))))
}

/// Lets the AI work in a folder that the person has just picked, as freely as the last time.
pub fn choose(computer: Uuid, folder: String, cx: &mut App) -> Task<Told<Computer>> {
    let freedom = ask::<Freedom>(computer, Ask::UseFolder { folder: folder.clone(), freedom: None }, cx);
    cx.spawn(async move |cx| {
        let freedom = freedom.await?;
        Ok(cx.update(|cx| in_folder(computer, folder, freedom, cx)))
    })
}

/// Makes a folder for a project there.
pub fn new_folder(computer: Uuid, project: &str, cx: &mut App) -> Task<Told<Computer>> {
    let made = ask::<String>(computer, Ask::NewFolder { name: project.into(), within: None }, cx);
    cx.spawn(async move |cx| {
        let folder = made.await?;
        cx.update(|cx| choose(computer, folder, cx)).await
    })
}

/// Says how much the AI may do in a folder without a question.
pub fn set_freedom(computer: &Computer, freedom: Freedom, cx: &mut App) -> Task<Told<Computer>> {
    let (id, folder, is_own) = (computer.device_id, computer.folder.clone(), computer.is_own);
    let set = ask::<Freedom>(id, Ask::UseFolder { folder: folder.clone(), freedom: Some(freedom) }, cx);
    cx.spawn(async move |cx| {
        let freedom = set.await?;
        Ok(cx.update(|cx| Computer { is_own, ..in_folder(id, folder, freedom, cx) }))
    })
}

fn in_folder(computer: Uuid, folder: String, freedom: Freedom, cx: &mut App) -> Computer {
    let known = Assistant::listening(cx).read(cx).computer(computer).cloned();
    match known.filter(|known| known.id != here(cx)) {
        Some(known) => {
            let (device_id, name, platform) = (computer, known.name, known.platform);
            Computer { device_id, name, folder, platform, freedom, is_own: false }
        }
        None => this_computer::with_folder(computer, folder, freedom),
    }
}

/// Shows the folders of a computer, for the person to pick one.
pub fn pick_folder(computer: Uuid, window: &mut Window, cx: &mut App) -> Task<Option<String>> {
    const TITLE: &str = "Select a project folder";
    if computer == here(cx) {
        return this_computer::pick_folder(TITLE, window, cx);
    }
    browse(TITLE, computer, window, cx)
}

/// Where somebody can let the AI work, as something to pick from a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Where {
    /// In a folder that is made for it on this computer.
    New(Uuid),
    /// In one that the person picks there.
    Existing(Uuid),
    /// In this one.
    Folder(Uuid, String),
    /// On a computer that the hub does not know yet, or that has to be turned on first.
    Other,
}

/// All computers that can be chosen, this one first, and the others with what is the matter with them.
pub fn computers(cx: &mut App) -> (Vec<(Uuid, SharedString)>, Vec<(SharedString, &'static str)>) {
    let here = here(cx);
    let known = Assistant::listening(cx).read(cx).computers().ready().cloned().unwrap_or_default();
    let mut ready = Vec::new();
    if this_computer::IS_FOR_THE_AI {
        ready.push((here, "This computer".into()));
    }
    let mut others = Vec::new();
    for computer in known.into_iter().filter(|computer| computer.id != here) {
        match (computer.is_on, computer.about.is_shared) {
            (true, true) => ready.push((computer.id, computer.name.into())),
            (true, false) => others.push((computer.name.into(), "Not shared with your other devices")),
            (false, _) => others.push((computer.name.into(), OFF)),
        }
    }
    (ready, others)
}

/// The one that somebody most likely means.
pub fn first(cx: &mut App) -> Uuid {
    computers(cx).0.first().map_or(here(cx), |(id, _)| *id)
}

/// The way to those that cannot be chosen right now, and to new ones.
pub fn other_computers(others: &[(SharedString, &'static str)]) -> Picked {
    let picked = match others {
        [] => Picked::from("Add another computer"),
        [(name, why)] => Picked::from(name.clone()).note(*why),
        others => Picked::from(format!("{} more computers", others.len())).note(OFF),
    };
    picked.icon(Icon::Laptop).divided()
}

/// Everything that somebody can pick. `with_new` also offers to make a folder.
pub fn places_to_work(with_new: bool, cx: &mut App) -> Vec<(Picked, Where)> {
    let (ready, others) = computers(cx);
    let mut places = Vec::new();
    for (id, name) in ready {
        let new = Picked::from("New folder").icon(Icon::Named("folder-add"));
        let existing = Picked::from("Open folder").icon(Icon::Folder);
        if with_new {
            places.extend([(new.heading(name), Where::New(id)), (existing, Where::Existing(id))]);
        } else {
            places.push((existing.heading(name), Where::Existing(id)));
        }
    }
    places.push((other_computers(&others), Where::Other));
    places
}

/// For [`Where::Other`].
pub fn show_computers(cx: &mut App) {
    go_to(COMPUTERS.id, cx);
}

/// The last part of a path, also of one from a computer with another system.
pub fn name(folder: &str) -> SharedString {
    folder.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(folder).to_owned().into()
}
