//! Finds out why something is not smooth. With `HUB_WATCH=1`, the app writes down when its windows stood still, for how
//! long, and what happened before and after that.

use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use gpui_kit::App;

/// So often it looks whether anything holds it up.
const LOOKS: Duration = Duration::from_millis(20);
/// Several pictures are missing then, and somebody sees that.
const LATE: Duration = Duration::from_millis(60);

/// When the app began, if anybody wants to know.
static BEGAN: OnceLock<Instant> = OnceLock::new();

pub(crate) fn init(cx: &App) {
    if std::env::var_os("HUB_WATCH").is_none() {
        return;
    }
    BEGAN.get_or_init(Instant::now);
    cx.spawn(async move |cx| {
        loop {
            let before = Instant::now();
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

/// Writes down that something happened, for whoever wants to know what a window was busy with.
pub fn mark(what: &str) {
    if let Some(began) = BEGAN.get() {
        tracing::warn!("{} ms: {what}", began.elapsed().as_millis());
    }
}
