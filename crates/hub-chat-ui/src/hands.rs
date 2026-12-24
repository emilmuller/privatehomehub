//! The AI's hands on this computer. They work for as long as somebody is signed in, wherever they are in the app.

use std::{path::Path, sync::Arc};

use gpui_kit::{App, Context, Entity, SharedString};
use hub_app::{Account, keep, online};
use hub_client::protocol::ai::{Computer, Freedom};
use hub_local::{Chosen, Folders, History, Pages, this_computer};
use tokio::sync::oneshot;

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
        let place = hub_app::folder().unwrap_or_else(std::env::temp_dir);
        let folders = Arc::new(Folders::open(place.join("folders-for-the-ai.json"), me.user_id));
        let history = History::open(&place.join(format!("changes-by-the-ai-{}.redb", me.user_id)));
        let history = history.inspect_err(|error| tracing::warn!("Nothing can be undone: {error}")).ok();
        let pages = Pages::new(place.join(format!("browser-{}", me.user_id)));
        let works = hub_local::Hands::new(session.ai(), me.device_id, folders.clone(), history.map(Arc::new), pages);
        let (work, end) = oneshot::channel();
        let working = works.clone().work();
        online(cx, async move {
            tokio::select! {
                () = working => {}
                _ = end => {}
            }
        })
        .detach();
        // The browser would go on without the app.
        cx.on_app_quit(|this: &mut Self, cx| {
            let works = this.works.clone();
            let stopped = online(cx, async move { works.pages().stop().await });
            async move { stopped.await }
        })
        .detach();
        Self { folders, works, _work: work }
    }
}

pub fn start(cx: &mut App) {
    Hands::of_the_ai(cx);
}

/// Whether this is the computer that a conversation works on.
pub fn is_here(computer: &Computer, cx: &App) -> bool {
    cx.global::<Account>().me.device_id == computer.device_id
}

/// A folder on this one.
pub fn computer(chosen: &Chosen, cx: &App) -> Computer {
    this_computer(cx.global::<Account>().me.device_id, chosen)
}

/// Lets the AI work in a folder that the person has just picked, as freely as the last time.
pub fn choose(folder: &Path, cx: &mut App) -> Option<Computer> {
    let chosen = Hands::of_the_ai(cx).read(cx).folders.choose(folder);
    Some(computer(&chosen.inspect_err(cannot_remember).ok()?, cx))
}

/// Says how much the AI may do in a folder without a question.
pub fn set_freedom(folder: &Path, freedom: Freedom, cx: &mut App) -> Option<Computer> {
    let chosen = Hands::of_the_ai(cx).read(cx).folders.set_freedom(folder, freedom);
    Some(computer(&chosen.inspect_err(cannot_remember).ok()?, cx))
}

fn cannot_remember(error: &std::io::Error) {
    tracing::warn!("The folder cannot be remembered: {error}");
}

/// The last part of a path, also of one from a computer with another system.
pub fn name(folder: &str) -> SharedString {
    folder.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(folder).to_owned().into()
}
