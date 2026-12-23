//! The AI's hands on this computer. They work for as long as somebody is signed in, wherever they are in the app.

use std::{path::Path, sync::Arc};

use gpui_kit::{App, Context, Entity};
use hub_app::{Account, keep, online};
use hub_client::protocol::ai::Computer;
use hub_local::{Folders, serve, this_computer};
use tokio::sync::oneshot;

pub struct Hands {
    pub folders: Arc<Folders>,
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
        let (work, end) = oneshot::channel();
        let serving = serve(session.ai(), folders.clone());
        online(cx, async move {
            tokio::select! {
                () = serving => {}
                _ = end => {}
            }
        })
        .detach();
        Self { folders, _work: work }
    }
}

pub fn start(cx: &mut App) {
    Hands::of_the_ai(cx);
}

/// Lets the AI work in a folder that the person has just picked.
pub fn choose(folder: &Path, cx: &mut App) -> Computer {
    let device = cx.global::<Account>().me.device_id;
    let hands = Hands::of_the_ai(cx);
    if let Err(error) = hands.read(cx).folders.choose(folder) {
        tracing::warn!("The folder cannot be remembered: {error}");
    }
    this_computer(device, folder)
}
