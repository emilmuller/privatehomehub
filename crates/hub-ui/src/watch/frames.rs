//! How long the pictures of each window take while something moves in it.

use std::{collections::BTreeMap, time::Duration};

use gpui_kit::{
    App,
    profiler::{DrawPhases, FrameEvent, FrameTiming, FrameTimingCollector, PresentTiming, set_trace_enabled},
};

use super::mark;
use crate::effects::lately;

const OFTEN: Duration = Duration::from_secs(1);
/// With fewer in that time, nothing moves.
const MOVES: usize = 12;

/// What one window drew in a second.
#[derive(Default)]
struct Drawn {
    frames: Vec<FrameTiming>,
    presents: Vec<PresentTiming>,
}

pub(super) fn watch(cx: &App) {
    set_trace_enabled(true);
    let mut collector = FrameTimingCollector::new();
    #[cfg(windows)]
    let mut compositor = super::compositor::Compositor::find();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(OFTEN).await;
            #[cfg(windows)]
            let shown = compositor.as_mut().and_then(super::compositor::Compositor::shown);
            #[cfg(not(windows))]
            let shown = None::<(u32, u32)>;
            let mut windows = BTreeMap::<u64, Drawn>::new();
            for event in collector.collect_unseen() {
                match event {
                    FrameEvent::Draw(frame) => windows.entry(frame.window_id.as_u64()).or_default().frames.push(frame),
                    FrameEvent::Present(present) => {
                        windows.entry(present.window_id.as_u64()).or_default().presents.push(present);
                    }
                }
            }
            windows.retain(|_, drawn| drawn.frames.len() >= MOVES);
            if windows.is_empty() {
                continue;
            }
            for (window, drawn) in &windows {
                mark(&format!("window {window} moves: {}", drawn.in_words()));
            }
            if let Some((took, budget)) = cx.update(|cx| lately(cx)) {
                mark(&format!("the graphics card works {} ms on each, and may {} ms", in_ms(took), in_ms(budget)));
            }
            if let Some((shown, refreshes)) = shown {
                mark(&format!("Windows put {shown} pictures on a screen that can show {refreshes}"));
            }
        }
    })
    .detach();
}

impl Drawn {
    fn in_words(&self) -> String {
        let part = |of: fn(&DrawPhases) -> Duration| spread(self.frames.iter().map(|frame| of(&frame.phases)));
        let whole = spread(self.frames.iter().map(FrameTiming::draw_duration));
        let bringing = spread(self.presents.iter().map(PresentTiming::present_duration));
        // Between one picture and the next, as somebody sees it.
        let between = self.presents.windows(2).map(|two| two[1].present_end - two[0].present_end);
        let budget = self.frames.first().map_or(Duration::ZERO, FrameTiming::budget);
        let late = self.frames.iter().filter(|frame| frame.draw_duration() > budget).count();
        format!(
            "{} pictures, {whole} ms each, {late} of them longer than {} ms (layout {}, prepaint {}, paint {}), {bringing} \
             ms to the screen, {} ms from one to the next",
            self.frames.len(),
            in_ms(budget),
            part(|phases| phases.request_layout),
            part(|phases| phases.prepaint),
            part(|phases| phases.paint),
            spread(between),
        )
    }
}

/// The one in the middle, and the longest but for one in twenty.
fn spread(all: impl Iterator<Item = Duration>) -> String {
    let mut all: Vec<_> = all.collect();
    all.sort_unstable();
    match all.len() {
        0 => "?".into(),
        count => format!("{} to {}", in_ms(all[count / 2]), in_ms(all[(count * 19 / 20).min(count - 1)])),
    }
}

fn in_ms(time: Duration) -> String {
    format!("{:.1}", time.as_secs_f64() * 1000.)
}
