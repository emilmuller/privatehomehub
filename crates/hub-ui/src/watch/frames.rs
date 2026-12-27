//! How long the pictures of each window take while something moves in it.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

use gpui_kit::{
    App, Built, SharedString,
    profiler::{
        DrawPhases, FrameTiming, PresentTiming, ViewTiming,
        journal::{DrainedEntries, ForegroundEvent, ForegroundJournalEntry, IntervalBoundary},
        set_trace_enabled,
    },
    take_built,
};

use super::{mark, name_of};
use crate::effects::lately;

const OFTEN: Duration = Duration::from_secs(1);
/// With fewer in that time, nothing moves.
const MOVES: usize = 12;
/// So many of the views are named that a window spends its time on.
const MOST: usize = 3;
/// A view that is built fewer times than this in a second is not worth a line.
const OFTEN_BUILT: usize = 6;

/// Whoever sees a picture this long after the one before notices it.
const LATE: Duration = Duration::from_millis(30);

/// Something the thread of the windows did, from when to when.
struct Done {
    what: String,
    from: Instant,
    to: Instant,
}

/// What one window drew in a second.
#[derive(Default)]
struct Drawn {
    frames: Vec<FrameTiming>,
    presents: Vec<PresentTiming>,
    /// How long it worked on each view, without those inside it, and in how many pictures. What takes less than half a
    /// millisecond isn't in there.
    views: BTreeMap<&'static str, (Duration, usize)>,
}

pub(super) fn watch(cx: &App) {
    set_trace_enabled(true);
    let mut collector = cx.foreground_journal().collector();
    #[cfg(windows)]
    let mut compositor = super::compositor::Compositor::find();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(OFTEN).await;
            #[cfg(windows)]
            let shown = compositor.as_mut().and_then(super::compositor::Compositor::shown);
            #[cfg(not(windows))]
            let shown = None::<(u32, u32)>;
            let entries = collector.collect_unseen();
            let done: Vec<_> = entries.entries.iter().filter_map(done).collect();
            let mut windows = by_window(entries);
            let built = take_built();
            windows.retain(|_, drawn| drawn.frames.len() >= MOVES);
            if windows.is_empty() {
                continue;
            }
            for (window, drawn) in &windows {
                mark(&format!("window {window} moves: {}{}", drawn.in_words(), drawn.late(&done)));
            }
            for (built, times) in &most_built(built) {
                mark(&format!("built {} {times} times: {}", built.0, built.1));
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

/// The views that were built most often instead of being taken from the last picture, each with its most frequent reasons.
/// Small ones that have a few each can be many together, so it goes by how often the view was built for any of them.
fn most_built(all: Vec<Built>) -> Vec<((&'static str, SharedString), usize)> {
    let (mut views, mut times) = (HashMap::<_, usize>::new(), HashMap::<_, usize>::new());
    for Built { view, why } in all {
        *views.entry(view).or_default() += 1;
        *times.entry((view, why)).or_default() += 1;
    }
    let mut most: Vec<_> = times.into_iter().filter(|((view, _), _)| views[view] >= OFTEN_BUILT).collect();
    most.sort_by_key(|((view, _), times)| (Reverse(views[view]), *view, Reverse(*times)));
    // The first few of each.
    let mut last = ("", 0);
    most.retain(|((view, _), _)| {
        last = (view, if last.0 == *view { last.1 + 1 } else { 1 });
        last.1 <= MOST
    });
    most.truncate(4 * MOST);
    most
}

fn done(entry: &ForegroundJournalEntry) -> Option<Done> {
    let ForegroundJournalEntry::Event(event) = entry else { return None };
    let what = match event {
        ForegroundEvent::Draw(frame) => format!("drawing window {}", frame.window_id.as_u64()),
        ForegroundEvent::SmallPolls(_) => "small things".into(),
        other => name_of(other)?,
    };
    let from = event.start_time();
    Some(Done { what, from, to: from + event.duration() })
}

fn by_window(entries: DrainedEntries) -> BTreeMap<u64, Drawn> {
    let mut windows = BTreeMap::<u64, Drawn>::new();
    // Views are written down before the picture that they are in.
    let mut views = Vec::<ViewTiming>::new();
    for entry in entries.entries {
        match entry {
            ForegroundJournalEntry::Event(ForegroundEvent::View(view)) => views.push(view),
            ForegroundJournalEntry::Event(ForegroundEvent::Draw(frame)) => {
                let drawn = windows.entry(frame.window_id.as_u64()).or_default();
                drawn.frames.push(frame);
                let mut in_this = BTreeMap::<_, Duration>::new();
                for view in views.drain(..) {
                    *in_this.entry(view.name).or_default() += view.self_duration;
                }
                for (name, took) in in_this {
                    let (whole, pictures) = drawn.views.entry(name).or_default();
                    *whole += took;
                    *pictures += 1;
                }
            }
            ForegroundJournalEntry::Boundary(IntervalBoundary::Presented(shown)) => {
                let present = shown.presentation;
                windows.entry(present.window_id.as_u64()).or_default().presents.push(present);
            }
            _ => {}
        }
    }
    windows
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
             ms to the screen, {} ms from one to the next{}",
            self.frames.len(),
            in_ms(budget),
            part(|phases| phases.request_layout),
            part(|phases| phases.prepaint),
            part(|phases| phases.paint),
            spread(between),
            self.most(),
        )
    }

    /// What the app did while somebody waited for the pictures that came late.
    fn late(&self, done: &[Done]) -> String {
        let shown = self.presents.windows(2).map(|two| (two[0].present_end, two[1].present_end));
        let late: Vec<_> = shown.filter(|(from, to)| *to - *from > LATE).collect();
        let mut did = HashMap::<&str, (Duration, usize)>::new();
        for (from, to) in &late {
            for Done { what, from: began, to: ended } in done {
                let part = (*ended).min(*to).saturating_duration_since((*began).max(*from));
                if part > Duration::ZERO {
                    let (whole, times) = did.entry(what).or_default();
                    *whole += part;
                    *times += 1;
                }
            }
        }
        if late.is_empty() {
            return String::new();
        }
        let whole: Duration = late.iter().map(|(from, to)| *to - *from).sum();
        let busy = did.values().map(|(took, _)| *took).sum();
        let mut did: Vec<_> = did.into_iter().collect();
        did.sort_by_key(|(_, (took, _))| Reverse(*took));
        let in_words = |(what, (took, times)): &(&str, (Duration, usize))| {
            format!("\n    {} ms for {what}, {times} times", in_ms(*took))
        };
        let did: String = did.iter().take(2 * MOST).map(in_words).collect();
        format!(
            "\n  {} came late, after {} ms in all, of which nothing was done in {}{did}",
            late.len(),
            in_ms(whole),
            in_ms(whole.saturating_sub(busy)),
        )
    }

    /// The views that took the longest in all.
    fn most(&self) -> String {
        let mut views: Vec<_> = self.views.iter().collect();
        views.sort_by_key(|(_, (took, _))| Reverse(*took));
        let in_words = |(name, (took, pictures)): &(&&str, &(Duration, usize))| {
            format!("\n  {} ms for {name}, in {pictures} pictures", in_ms(*took / *pictures as u32))
        };
        views.iter().take(MOST).map(in_words).collect()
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
