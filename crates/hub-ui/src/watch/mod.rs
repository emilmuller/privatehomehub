//! Finds out why something is not smooth. With `HUB_WATCH=1`, the app writes down when its windows stood still, for how
//! long, what it was busy with, and what happened before and after that. If it does not say what it was busy with, it was
//! the computer: another program needed it, or it had to fetch memory from the disk. On Windows it also says which functions
//! it was in the middle of. While something moves, it says how long the pictures take.

#[cfg(windows)]
mod compositor;
mod frames;
#[cfg(all(windows, target_arch = "x86_64"))]
mod stack;

use std::{
    cmp::Reverse,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gpui_kit::{
    App,
    profiler::{
        DrawPhases, ViewTiming,
        hang::{HangIncident, HangMonitorConfig},
        journal::ForegroundEvent,
    },
};

/// So often it looks whether anything holds it up.
const LOOKS: Duration = Duration::from_millis(20);
/// Several pictures are missing then, and somebody sees that.
const LATE: Duration = Duration::from_millis(60);
/// Several of these in a row are as bad as one long one.
const A_PART: Duration = Duration::from_millis(15);
/// What a page did for less than this is not worth a word.
const LITTLE: Duration = Duration::from_millis(4);
/// So many pages are named.
const MOST: usize = 6;

/// When the app began, if anybody wants to know.
static BEGAN: OnceLock<Instant> = OnceLock::new();
/// When the thread of the windows was free last, as [`now`] says it.
static FREE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn init(cx: &mut App) {
    if std::env::var_os("HUB_WATCH").is_none() {
        return;
    }
    BEGAN.get_or_init(Instant::now);
    let watches = HangMonitorConfig { threshold: LATE, frame_budget: LATE, interval: Duration::from_millis(250) };
    let told = cx.start_hang_monitor(watches, |poll| {
        for busy in poll.incidents.iter().filter_map(in_words) {
            mark(&busy);
        }
    });
    if let Err(error) = told {
        tracing::warn!(%error, "nobody can say what the app is busy with");
    }
    frames::watch(cx);
    #[cfg(all(windows, target_arch = "x86_64"))]
    stack::watch(&FREE);
    cx.spawn(async move |cx| {
        loop {
            let before = Instant::now();
            FREE.store(now(), Ordering::Relaxed);
            cx.background_executor().timer(LOOKS).await;
            let late = before.elapsed().saturating_sub(LOOKS);
            if late > LATE {
                mark(&format!("stood still for {} ms", late.as_millis()));
            }
        }
    })
    .detach();
}

/// Whether anybody wants to know.
pub(crate) fn is_watched() -> bool {
    BEGAN.get().is_some()
}

/// In milliseconds since the app began.
fn now() -> u64 {
    BEGAN.get().map_or(0, |began| began.elapsed().as_millis() as u64)
}

/// Writes down that something happened, for whoever wants to know what a window was busy with.
pub fn mark(what: &str) {
    if is_watched() {
        tracing::warn!("{} ms: {what}", now());
    }
}

/// What the thread of the windows did. Nothing for parts of a picture, and for the many small things.
fn name_of(event: &ForegroundEvent) -> Option<String> {
    Some(match event {
        ForegroundEvent::TaskPoll(task) => {
            let file = task.location.file();
            // Where the sources of a library are says nothing about it.
            let file = file.split_once("index.crates.io-").map_or(file, |(_, file)| file);
            format!("the task from {file}:{}", task.location.line())
        }
        ForegroundEvent::Action(action) => format!("the action {}", action.name),
        ForegroundEvent::Input(input) => format!("the input {}", input.kind),
        ForegroundEvent::Draw(frame) => {
            let DrawPhases { request_layout, prepaint, paint } = &frame.phases;
            let [layout, prepaint, paint] = [request_layout, prepaint, paint].map(Duration::as_millis);
            format!("a frame of {:?}: layout {layout}, prepaint {prepaint}, paint {paint}", frame.window_id)
        }
        ForegroundEvent::Present(_) => "bringing a frame to the screen".into(),
        ForegroundEvent::View(_) | ForegroundEvent::SmallPolls(_) => return None,
    })
}

/// What took so long that people see it, and the pages that had the most to do with it.
fn in_words(incident: &HangIncident) -> Option<String> {
    let began = BEGAN.get()?;
    let events = &incident.snapshot.events;
    let mut parts = Vec::new();
    for event in events.iter().filter(|event| event.duration() >= A_PART) {
        let Some(what) = name_of(event) else { continue };
        let start = event.start_time().saturating_duration_since(*began);
        parts.push(format!("{} ms from {} ms on: {what}", event.duration().as_millis(), start.as_millis()));
    }
    if parts.is_empty() {
        return None;
    }
    let mut views: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ForegroundEvent::View(view) if view.self_duration >= LITTLE => Some(view),
            _ => None,
        })
        .collect();
    views.sort_by_key(|view| Reverse(view.self_duration));
    let view = |view: &&ViewTiming| {
        format!("{} ms for {}, {}", view.self_duration.as_millis(), view.name, view.phase.as_str())
    };
    parts.extend(views.iter().take(MOST).map(view));
    Some(format!("was busy\n  {}", parts.join("\n  ")))
}
