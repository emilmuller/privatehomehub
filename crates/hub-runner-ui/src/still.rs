//! A picture of a program, for devices that can't run it. The hub runs it for a moment and takes the picture.

use std::sync::Arc;

use gpui_kit::RenderImage;
use hub_client::{Session, protocol::screens::ShowProgram};
use hub_sealed::Theme;

use crate::engine::{self, Browsers};

/// Whether the app for iPhone runs programs. Apple looks at each app and decides about that. This turns it off for iPhone
/// alone, so that a no to it can't hold up everything else.
const RUNS_ON_IPHONE: bool = true;

/// What people can do to use programs, if this device doesn't run them.
pub(crate) fn why() -> Option<&'static str> {
    if cfg!(target_os = "ios") && !RUNS_ON_IPHONE {
        return Some("Open it on a computer to use it.");
    }
    if cfg!(target_family = "wasm") {
        return Some("Open it in the app to use it.");
    }
    // To see here what other devices show.
    let is_tried = cfg!(debug_assertions) && std::env::var_os("HOMEHUB_PICTURES_OF_PROGRAMS").is_some();
    (is_tried || !Browsers::is_there()).then_some("Install Google Chrome or Microsoft Edge to use it.")
}

/// How a picture was wanted, to know when it takes another one.
#[derive(Clone, PartialEq)]
pub(crate) struct Kind {
    pub width: u32,
    /// None if the program decides.
    pub height: Option<u32>,
    pub scale: f32,
    pub theme: Theme,
}

/// None if the hub has none.
pub(crate) async fn picture(session: Session, wanted: ShowProgram) -> Option<Arc<RenderImage>> {
    let picture = session.picture_of_program(&wanted).await;
    let picture = picture.inspect_err(|error| tracing::warn!(%error, "there is no picture of a program")).ok()?;
    hub_tasks::spawn_blocking(move || engine::read(&picture)).await.ok().flatten()
}
