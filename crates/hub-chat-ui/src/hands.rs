//! The computers that the AI works on for this person, and what people ask them for. One of them is the one that this app
//! runs on, where it works for as long as somebody is signed in, wherever they are in the app. The others are reached
//! through the hub, and everything works the same there.

use std::{path::Path, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, SharedString, Task, Window, div, px};
use hub_app::{
    Account, ask_folder, failure, folder, go_to, is_test_copy, keep, kept, online, online_at_quit, own_folder,
    stay_awake,
};
use hub_client::protocol::ai::{
    Computer, Freedom, RunsOn,
    computers::{Ask, KeepFile, KnownComputer, THE_HUB},
};
use hub_local::{Calls, Folders, History, Pages, Python, Runner, this_computer};
use hub_ui::{ActiveStyle, Icon, Picked, StyledText};
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{assistant::Assistant, browse::browse, computers::COMPUTERS};

pub struct Hands {
    pub folders: Arc<Folders>,
    pub works: Arc<hub_local::Hands>,
    /// The work ends when this is dropped, which happens when the person signs out.
    _work: oneshot::Sender<()>,
}

impl Hands {
    pub fn of_the_ai(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let Account { session, me } = cx.global::<Account>().clone();
        let place = own_folder(cx).unwrap_or_else(std::env::temp_dir);
        let folders = Folders::open(place.join("folders-for-the-ai.json"), me.user_id);
        // Trying things out leaves nothing among somebody's documents.
        let folders = Arc::new(if is_test_copy() { folders.with_documents(place.join("documents")) } else { folders });
        let history = History::open(&place.join("changes-by-the-ai.redb"));
        let history = history.inspect_err(|error| tracing::warn!("Nothing can be undone: {error}")).ok();
        let calls = Calls::open(&place.join("calls-of-the-ai.redb"));
        let calls = calls.inspect_err(|error| tracing::warn!("Calls cannot be written down: {error}")).ok();
        let pages = Pages::new(place.join("browser"));
        // Everyone who uses this computer can share it.
        let tools = folder().unwrap_or_else(std::env::temp_dir);
        let (python, runner) = (Python::new(tools.join("python")), Runner::new(tools, place.join("commands")));
        let history = history.map(Arc::new);
        let works = hub_local::Hands::new(session.worker(), folders.clone(), history, calls, pages, python, runner);
        works.take_others(session.worker(), place.join("people"));
        keep_awake(&works, cx);
        let (work, end) = oneshot::channel();
        let working = works.clone().work();
        online(cx, async move {
            tokio::select! {
                () = working => {}
                _ = end => {}
            }
        })
        .detach();
        // Browsers would go on without the app.
        cx.on_app_quit(|this: &mut Self, cx| {
            let works = this.works.clone();
            online_at_quit(cx, async move { works.stop().await })
        })
        .detach();
        Self { folders, works, _work: work }
    }
}

/// The computer does not go to sleep in the middle of something, also when somebody asked for it on their phone.
fn keep_awake(works: &hub_local::Hands, cx: &mut Context<Hands>) {
    let mut is_busy = works.is_busy();
    cx.spawn(async move |this, cx| {
        let mut _awake = None;
        loop {
            let busy = *is_busy.borrow_and_update();
            _awake = busy.then(|| cx.update(|cx| stay_awake("The assistant is working", cx)));
            if is_busy.changed().await.is_err() || this.upgrade().is_none() {
                return;
            }
        }
    })
    .detach();
}

pub fn start(cx: &mut App) {
    Hands::of_the_ai(cx);
}

/// What went wrong, in words for people.
pub type Told<T> = Result<T, SharedString>;

/// The one that this app runs on.
pub fn here(cx: &App) -> Uuid {
    cx.global::<Account>().me.device_id
}

/// Shows the folder on the screen of this computer. The one of a chat isn't there while it's empty.
pub fn show_folder(computer: &Computer, cx: &App) {
    let folder = Path::new(&computer.folder);
    if computer.is_own {
        let _ = std::fs::create_dir_all(folder);
    }
    cx.open_with_system(folder);
}

/// Whether this is the computer that a conversation works on.
pub fn is_here(computer: &Computer, cx: &App) -> bool {
    here(cx) == computer.device_id
}

/// Whether it can be asked for something right now. The hub always can, otherwise the app would show nothing.
pub fn is_on(computer: Uuid, cx: &App) -> bool {
    [here(cx), THE_HUB].contains(&computer) || known(computer, cx).is_some_and(|known| known.is_on)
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
    if computer == THE_HUB {
        return "Hub".into();
    }
    known(computer, cx).map_or("Another computer".into(), |known| known.name.clone().into())
}

/// The computer of a step, also if nobody knows it any more.
pub fn name_of_step(on: &RunsOn, cx: &App) -> SharedString {
    if known(on.device_id, cx).is_none() && on.device_id != here(cx) {
        return on.name.clone().into();
    }
    name_by_id(on.device_id, cx)
}

/// The same in the middle of a sentence.
pub fn name_in_words(on: &RunsOn, cx: &App) -> SharedString {
    match on.device_id {
        id if id == here(cx) => "this computer".into(),
        THE_HUB => "the hub".into(),
        _ => name_of_step(on, cx),
    }
}

/// Says on which computers something ran, for whoever wonders. Nothing if there is nothing to say.
pub fn where_it_ran<'a>(on: impl IntoIterator<Item = &'a RunsOn>, cx: &App) -> Option<Div> {
    let names: Vec<_> = on.into_iter().map(|on| name_in_words(on, cx)).collect();
    let style = cx.style();
    (!names.is_empty()).then(|| {
        let words = SharedString::from(format!("on {}", names.join(" and ")));
        div().max_w(px(260.)).truncate().text_caption(&style).text_color(style.colors.text_tertiary).child(words)
    })
}

/// What the others call a computer, also the one that this app runs on.
pub fn own_name(computer: Uuid, cx: &App) -> String {
    known(computer, cx).map(|known| known.name.clone()).unwrap_or_default()
}

/// Such as `on this computer`, `on the hub` or `on Emil's MacBook Air`.
pub fn on_which(computer: &Computer, cx: &App) -> SharedString {
    match computer.device_id {
        id if id == here(cx) => "on this computer".into(),
        THE_HUB => "on the hub".into(),
        _ => format!("on {}", name_of(computer, cx)).into(),
    }
}

/// In the middle of a sentence, such as `this computer` or `“Emil's MacBook Air”`.
pub fn name_in_text(computer: &Computer, cx: &App) -> String {
    if is_here(computer, cx) { "this computer".into() } else { format!("“{}”", name_of(computer, cx)) }
}

/// Said where the AI can do nothing until somebody turns the computer on.
pub const OFF: &str = "Off or not connected";

/// What somebody can do about it.
pub fn what_helps(computer: Uuid, cx: &App) -> &'static str {
    match known(computer, cx).is_some_and(|known| known.is_helper) {
        true => "Turn it on and connect it to the internet. The assistant then continues automatically.",
        false => "Turn it on and open the app there. The assistant then continues automatically.",
    }
}

/// Asks one of the person's computers for something. Each [`Ask`] says what it is answered with.
pub fn ask<T: DeserializeOwned + Send + 'static>(computer: Uuid, ask: Ask, cx: &mut App) -> Task<Told<T>> {
    if computer == here(cx) {
        let works = Hands::of_the_ai(cx).read(cx).works.clone();
        let answer = online(cx, async move { works.answer(ask).await });
        return cx.spawn(async move |_| answer.await.map_err(SharedString::from));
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
    let here = this_computer(computer, &hub_local::Chosen { folder: folder.into(), freedom });
    match known.filter(|known| known.id != self::here(cx)) {
        Some(known) => Computer { name: known.name, platform: known.platform, ..here },
        None => here,
    }
}

/// Shows the folders of a computer, for the person to pick one.
pub fn pick_folder(computer: Uuid, window: &mut Window, cx: &mut App) -> Task<Option<String>> {
    const TITLE: &str = "Select a folder";
    if computer == here(cx) {
        let chosen = ask_folder(TITLE, window);
        return cx.spawn(async move |_| Some(chosen.await?.to_string_lossy().into_owned()));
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
    let mut ready = vec![(here, "This computer".into())];
    let mut others = Vec::new();
    // This one can be there a second time, from before somebody signed in again.
    let each = KnownComputer::each_once(&known, |computer| computer == here);
    for computer in each.into_iter().filter(|computer| computer.id != here) {
        let name = SharedString::from(&computer.name);
        match (computer.is_on, computer.about.is_shared) {
            (true, true) => ready.push((computer.id, name)),
            (true, false) => others.push((name, "Not shared with your other devices")),
            (false, _) => others.push((name, OFF)),
        }
    }
    (ready, others)
}

/// The way to those that cannot be chosen right now, and to new ones.
pub fn other_computers(others: &[(SharedString, &'static str)]) -> Picked {
    let picked = match others {
        [] => Picked::from("Manage computers"),
        [(name, why)] => Picked::from("Manage computers").note(format!("{name}: {why}")),
        others => Picked::from("Manage computers").note(format!("{} can't be used right now", others.len())),
    };
    picked.icon(Icon::Laptop).divided()
}

/// Folders to pick, on each computer that is ready but `except` those. `what` says what somebody does by that, such as
/// `Work in a folder`, because most people think of files when they read `Open folder`.
pub fn folders_to_pick(what: &'static str, except: &[Uuid], cx: &mut App) -> Vec<(Picked, Where)> {
    let (ready, others) = computers(cx);
    let is_only = ready.len() + others.len() == 1;
    let left = ready.into_iter().filter(|(id, _)| !except.contains(id));
    let mut places: Vec<_> = left
        .enumerate()
        .map(|(at, (id, name))| {
            let words = match (is_only, id == here(cx)) {
                (true, _) => what.to_owned(),
                (false, true) => format!("{what} on this computer"),
                (false, false) => format!("{what} on {name}"),
            };
            let picked = Picked::from(words).icon(Icon::Folder);
            // Once is enough.
            let note = "The assistant can read and edit the files in it";
            (if at == 0 { picked.note(note) } else { picked }, Where::Existing(id))
        })
        .collect();
    if !is_only {
        places.push((other_computers(&others), Where::Other));
    }
    places
}

/// The same where it is clear what the folder is for. It can also be a new one.
pub fn places_to_work(except: &[Uuid], cx: &mut App) -> Vec<(Picked, Where)> {
    let (ready, others) = computers(cx);
    let mut places = Vec::new();
    for (id, name) in ready.into_iter().filter(|(id, _)| !except.contains(id)) {
        let new = Picked::from("Create a folder").icon(Icon::Named("folder-add")).heading(name);
        let existing = Picked::from("Choose a folder").icon(Icon::Folder);
        places.extend([(new, Where::New(id)), (existing, Where::Existing(id))]);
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
