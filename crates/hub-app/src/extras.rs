//! What the app downloads only when somebody needs it, such as the pictures of a background, see `hub-extras`. This says
//! where it comes from, and what people read about it.

use std::{
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

use futures::FutureExt;
use gpui_kit::{App, Context, Global, SharedString};
use hub_client::Hub;
use hub_extras::{Coming, Extra, Heard};
use hub_release::{Download, RELEASES, Source, version};
use hub_ui::{Notice, Tone};

use crate::{Account, Doing, HubIs, Online, done_doing, go_to, now_doing};

const DOING: &str = "extras";

/// What somebody waits for right now.
#[derive(Default)]
struct Now(Vec<Coming>);

impl Global for Now {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(Now::default());
    if !hub_extras::APART {
        return;
    }
    let hub: Arc<Mutex<Option<Hub>>> = Arc::default();
    let reached = hub.clone();
    cx.observe_global::<HubIs>(move |cx| {
        let is_there = *cx.global::<HubIs>() == HubIs::There && Account::is_in(cx);
        let hub = is_there.then(|| Account::session(cx).hub().clone());
        *reached.lock().unwrap_or_else(PoisonError::into_inner) = hub;
        if is_there {
            hub_extras::try_again();
        }
    })
    .detach();
    hub_extras::fetch_with(Online::handle(cx), move |download, file, heard| {
        let hub = hub.lock().unwrap_or_else(PoisonError::into_inner).clone();
        fetch(hub, download, file, heard).boxed()
    });
    let mut coming = hub_extras::coming();
    cx.spawn(async move |cx| {
        while coming.changed().await.is_ok() {
            let now = coming.borrow_and_update().clone();
            cx.update(|cx| show(now, cx));
        }
    })
    .detach();
}

/// The hub has it, or gets it, so that only one device in a home asks somebody on the internet. An app that can't reach
/// its hub gets it from where the releases are.
async fn fetch(hub: Option<Hub>, download: Download, file: PathBuf, mut heard: Heard) -> Result<(), String> {
    if let Some(hub) = hub {
        match hub.extra(&download, &file, &mut heard).await {
            Ok(()) => return Ok(()),
            Err(error) => tracing::info!(%error, file = download.file, "the hub doesn't have it"),
        }
    }
    let from: Source = RELEASES.parse().map_err(|error: hub_release::Error| error.to_string())?;
    from.fetch(&version(), &download, &file, heard).await.map_err(|error| error.to_string())
}

fn show(now: Vec<Coming>, cx: &mut App) {
    let downloads: Vec<&Coming> = now.iter().filter(|coming| !coming.failed).collect();
    if let Some(first) = downloads.first() {
        let all: u64 = downloads.iter().map(|coming| coming.size).sum();
        let done: f32 = downloads.iter().map(|coming| coming.done * coming.size as f32).sum();
        let place = For::of(first.extra).place();
        let doing = Doing {
            id: DOING,
            name: format!("Downloading {}", name(first.extra)).into(),
            words: format!("{} MB", megabytes(first.size)).into(),
            share: Some(done / all.max(1) as f32),
            place,
            open: Rc::new(move |cx| go_to(place, cx)),
        };
        now_doing(doing, cx);
    } else {
        done_doing(DOING, None, cx);
    }
    cx.set_global(Now(now));
}

/// What an extra is called in the middle of a sentence.
fn name(extra: Extra) -> String {
    match extra {
        Extra::NOISE_CANCELLATION => "noise cancellation".into(),
        Extra::BACKGROUND_EFFECTS | Extra::SMALL_BACKGROUND_EFFECTS => "background effects".into(),
        Extra::DIAGRAMS => "the diagram viewer".into(),
        background => {
            let theme = hub_themes::themes().iter().find(|theme| theme.id == background.name());
            theme.map_or_else(|| "a background".into(), |theme| format!("the background “{}”", theme.name))
        }
    }
}

/// What needs something that may have to be downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    /// The scene of the theme with this id.
    Background(&'static str),
    Calls,
    Diagrams,
}

impl For {
    fn of(extra: Extra) -> Self {
        match extra {
            Extra::NOISE_CANCELLATION | Extra::BACKGROUND_EFFECTS | Extra::SMALL_BACKGROUND_EFFECTS => Self::Calls,
            Extra::DIAGRAMS => Self::Diagrams,
            background => Self::Background(background.name()),
        }
    }

    /// The [`Section::id`](crate::Section::id) of where it is.
    fn place(self) -> &'static str {
        match self {
            Self::Background(_) => "appearance",
            Self::Calls => "calls",
            Self::Diagrams => "assistant",
        }
    }
}

fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

/// Something that is being downloaded, or couldn't be.
pub struct Awaited {
    pub words: SharedString,
    /// The same right below what it is for.
    pub short: SharedString,
    pub failed: bool,
}

/// What to say in the place of something that isn't on this computer yet. Nothing if nobody waits for it.
pub fn awaited(what: For, cx: &App) -> Option<Awaited> {
    let coming = cx.try_global::<Now>()?.0.iter().find(|coming| For::of(coming.extra) == what)?;
    let say = |name: &str| match coming.failed {
        true => format!("Couldn't download{name}. The app will keep trying."),
        false => {
            let percent = (coming.done * 100.).round();
            format!("Downloading{name} ({} MB)… {percent}%", megabytes(coming.size))
        }
    };
    let words = say(&format!(" {}", name(coming.extra)));
    Some(Awaited { words: words.into(), short: say("").into(), failed: coming.failed })
}

impl Awaited {
    pub fn notice(self) -> Notice {
        Notice::new(if self.failed { Tone::Caution } else { Tone::Info }, self.words)
    }
}

/// Draws a view again whenever that is something else.
pub fn on_awaited<T: 'static>(cx: &mut Context<T>) {
    cx.observe_global::<Now>(|_, cx| cx.notify()).detach();
}
