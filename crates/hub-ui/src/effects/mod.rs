//! How much this computer can draw beside everything else that it does, and what the app leaves out if that isn't enough.
//!
//! Nobody has to know what their graphics card can do. The app starts with everything, looks how long the graphics card
//! works on each frame, and takes a step back when that is too long for the screen. After a while it tries again, because
//! another program may have needed the graphics card. What costs a lot to draw asks [`effects`] first.
//!
//! The settings say what the app has found out, and people can choose for themselves.

mod learned;

use std::{fs, path::PathBuf, sync::OnceLock, time::Duration};

use gpui_kit::{App, BorrowAppContext, Context, Global, SharedString, Subscription, Window};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use learned::{Learned, Second};

use crate::system::wants_motion;

/// What there is to see, from little to everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Effects {
    /// Nothing is transparent or blurred, and backgrounds are still pictures.
    Off,
    /// Glass is only frosted, and backgrounds move with fewer pictures and details.
    Reduced,
    #[default]
    All,
}

/// What somebody has chosen in the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EffectsChoice {
    #[default]
    Automatic,
    Always(Effects),
}

/// What the settings can say about [`EffectsChoice::Automatic`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutEffects {
    pub now: Effects,
    /// The graphics card that draws the windows, if there is one.
    pub card: Option<SharedString>,
    /// How long it worked on a frame, and how long it may, if it has drawn enough to tell. Without all effects, it is from
    /// when it was too long.
    pub took: Option<(Duration, Duration)>,
}

/// What was chosen and found out. Windows ask again when it changes.
#[derive(Default)]
struct Now {
    choice: EffectsChoice,
    learned: Learned,
}

impl Global for Now {}

/// How long the last frames took, and how long they may.
struct Lately(Second);

impl Global for Lately {}

/// What draws the windows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Card {
    /// No window has been opened yet.
    #[default]
    Unknown,
    Real(SharedString),
    /// The processor does it, and has better things to do.
    Processor,
}

/// How often it looks how long the frames took.
const OFTEN: Duration = Duration::from_secs(1);
/// With fewer frames in that time nothing moves, and nobody sees whether they were slow.
const FEWEST: usize = 10;

/// `file` is where it notes what it has found out, so that the next start is smooth from the first moment.
pub fn init_effects(choice: EffectsChoice, file: Option<PathBuf>, cx: &mut App) {
    let read = |file: &PathBuf| serde_json::from_slice(&fs::read(file).ok()?).ok();
    let mut learned: Learned = file.as_ref().and_then(read).unwrap_or_default();
    cx.set_global(Now { choice, learned: learned.clone() });
    // From now on, frames are timed.
    let _ = frame_times();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(OFTEN).await;
            let times = frame_times();
            if times.len() < FEWEST || !cx.update(|cx| learn(times, &mut learned, cx)) {
                continue;
            }
            let Some(file) = file.clone() else { continue };
            let learned = learned.clone();
            let write = move || fs::write(file, serde_json::to_vec(&learned)?);
            if let Err(error) = cx.background_executor().spawn(async move { write() }).await {
                tracing::warn!(%error, "what the graphics card can draw could not be saved");
            }
        }
    })
    .detach();
}

/// Learns from the frames of the last second. Says whether there is something else to see from now on.
fn learn(mut times: Vec<Duration>, learned: &mut Learned, cx: &mut App) -> bool {
    let Some(window) = cx.windows().first().copied() else { return false };
    let asked = window.update(cx, |_, window, cx| (card_of(window), window.refresh_interval(cx)));
    let Ok((card, interval)) = asked else { return false };
    times.sort_unstable();
    let second = Second::new(times[times.len() / 2], interval);
    cx.set_global(Lately(second));
    // What somebody has chosen says nothing about what would be too much.
    if effects_choice(cx) != EffectsChoice::Automatic || !learned.hear(&card, second, Timestamp::now()) {
        return false;
    }
    tracing::info!(?second, effects = ?learned.effects(&card), "the graphics card can draw this much");
    let learned = learned.clone();
    change(cx, |now| now.learned = learned);
    true
}

/// Every window is drawn again after this, and whatever is in it asks again.
fn change(cx: &mut App, how: impl FnOnce(&mut Now)) {
    cx.default_global::<Now>();
    cx.update_global::<Now, _>(|now, _| how(now));
    cx.refresh_windows();
}

/// What draws the windows, once there has been one.
static CARD: OnceLock<Card> = OnceLock::new();

/// What there is to see in this window now. Whatever depends on it is drawn again when it changes.
pub fn effects(window: &Window, cx: &App) -> Effects {
    CARD.get_or_init(|| card_of(window));
    effects_anywhere(cx)
}

/// The same for what is not in a window of the app.
pub fn effects_anywhere(cx: &App) -> Effects {
    let card = CARD.get().unwrap_or(&Card::Unknown);
    cx.try_global::<Now>().map_or(Effects::All, |now| now.effects(card))
}

/// Calls this whenever there may be something else to see outside of the windows.
pub fn when_effects_change(then: impl FnMut(&mut App) + 'static, cx: &mut App) -> Subscription {
    cx.observe_global::<Now>(then)
}

pub fn effects_choice(cx: &App) -> EffectsChoice {
    cx.try_global::<Now>().map_or(EffectsChoice::Automatic, |now| now.choice)
}

pub fn choose_effects(choice: EffectsChoice, cx: &mut App) {
    change(cx, |now| now.choice = choice);
}

/// Calls this whenever there may be something else to see, for what isn't drawn with the window.
pub(crate) fn observe_effects<T: 'static>(
    cx: &mut Context<T>,
    then: impl FnMut(&mut T, &mut Context<T>) + 'static,
) -> Subscription {
    cx.observe_global::<Now>(then)
}

/// Whether anything may move at all.
pub(crate) fn may_move(cx: &App) -> bool {
    wants_motion() && effects_choice(cx) != EffectsChoice::Always(Effects::Off)
}

/// How long the graphics card worked on a frame when something moved last, and how long it may.
pub(crate) fn lately(cx: &App) -> Option<(Duration, Duration)> {
    cx.try_global::<Lately>().map(|Lately(second)| (second.took, second.budget))
}

/// For the settings.
pub fn about_effects(window: &Window, cx: &App) -> AboutEffects {
    let card = card_of(window);
    let nothing = Now::default();
    let now = cx.try_global::<Now>().unwrap_or(&nothing);
    let took = now.learned.too_slow(&card).map(|second| (second.took, second.budget)).or_else(|| lately(cx));
    AboutEffects { now: now.effects(&card), card: card.name(), took }
}

impl Now {
    fn effects(&self, card: &Card) -> Effects {
        match (self.choice, card) {
            // Without a graphics card, blur alone takes half of the processor, and whoever wants fewer effects wants less of
            // that.
            (EffectsChoice::Automatic | EffectsChoice::Always(Effects::Reduced), Card::Processor) => Effects::Off,
            (EffectsChoice::Always(effects), _) => effects,
            (EffectsChoice::Automatic, _) => self.learned.effects(card),
        }
    }
}

impl Card {
    fn name(&self) -> Option<SharedString> {
        match self {
            Self::Real(name) => Some(name.clone()),
            Self::Unknown | Self::Processor => None,
        }
    }
}

fn card_of(window: &Window) -> Card {
    match window.gpu_specs() {
        Some(card) if card.is_software_emulated => Card::Processor,
        Some(card) => Card::Real(card.device_name.into()),
        None => Card::Unknown,
    }
}

/// How long the graphics card has worked on each frame since the last call. A Mac doesn't tell so far, and neither does a
/// browser without WebGPU.
fn frame_times() -> Vec<Duration> {
    #[cfg(windows)]
    return gpui_renderer_d3d11::fast::gpu_time::take();
    #[cfg(target_os = "macos")]
    return Vec::new();
    #[cfg(not(any(windows, target_os = "macos")))]
    gpui_renderer_wgpu::gpu_time::take()
}
