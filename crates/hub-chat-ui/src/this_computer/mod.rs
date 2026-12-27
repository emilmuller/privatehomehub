//! The computer that this app runs on, as one that the AI works on: it works there for as long as somebody is signed in,
//! wherever they are in the app. A browser is no such computer, see `this_computer_in_browser.rs`.

mod preview;
mod previews;

use std::{io, path::Path, sync::Arc};

use gpui_kit::{App, Context, Entity, SharedString, Task, Window};
use hub_app::{Account, ask_folder, folder, is_test_copy, keep, online, online_at_quit, own_folder, stay_awake};
use hub_client::protocol::ai::{Computer, Freedom, computers::Ask};
use hub_local::{Calls, Folders, History, Pages, Python, Runner};
pub use hub_local::{CodeEditor, code_editor, names};
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;
use uuid::Uuid;

pub use self::previews::Previews;
use crate::computers::Use;

/// Whether the AI can work on what the app runs on.
pub const IS_FOR_THE_AI: bool = true;

struct Hands {
    folders: Arc<Folders>,
    works: Arc<hub_local::Hands>,
    /// The work ends when this is dropped, which happens when the person signs out.
    _work: oneshot::Sender<()>,
}

impl Hands {
    fn of_the_ai(cx: &mut App) -> Entity<Self> {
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

/// The pages that the AI has open in a browser on this computer.
fn pages(cx: &mut App) -> &Pages {
    Hands::of_the_ai(cx).read(cx).works.pages()
}

/// Each [`Ask`] says what it is answered with.
pub fn ask<T: DeserializeOwned + Send + 'static>(ask: Ask, cx: &mut App) -> Task<Result<T, SharedString>> {
    let works = Hands::of_the_ai(cx).read(cx).works.clone();
    let answer = online(cx, async move { works.answer(ask).await });
    cx.spawn(async move |_| answer.await.map_err(SharedString::from))
}

/// Whether somebody lets the AI use this computer like that.
pub fn is_on(what: Use, cx: &mut App) -> bool {
    let folders = &Hands::of_the_ai(cx).read(cx).folders;
    match what {
        Use::InEveryChat => folders.is_for_every_chat(),
        Use::FromOtherDevices => folders.is_shared(),
    }
}

/// Only for somebody who sits here.
pub fn turn(what: Use, on: bool, cx: &mut App) -> io::Result<()> {
    let folders = &Hands::of_the_ai(cx).read(cx).folders;
    match what {
        Use::InEveryChat => folders.let_every_chat(on),
        Use::FromOtherDevices => folders.share(on),
    }
}

/// This computer with a folder, the way the hub knows it.
pub fn with_folder(id: Uuid, folder: String, freedom: Freedom) -> Computer {
    hub_local::this_computer(id, &hub_local::Chosen { folder: folder.into(), freedom })
}

/// Asks for a folder with the window that the system has for it.
pub fn pick_folder(title: &'static str, window: &mut Window, cx: &mut App) -> Task<Option<String>> {
    let chosen = ask_folder(title, window);
    cx.spawn(async move |_| Some(chosen.await?.to_string_lossy().into_owned()))
}

/// Shows a folder on the screen. The one of a chat isn't there while it's empty.
pub fn show_folder(computer: &Computer, cx: &App) {
    let folder = Path::new(&computer.folder);
    if computer.is_own {
        let _ = std::fs::create_dir_all(folder);
    }
    cx.open_with_system(folder);
}
