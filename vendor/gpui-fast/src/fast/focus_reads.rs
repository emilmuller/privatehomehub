// Added for Private Home Hub.
//! Which views asked where the focus is, and what they asked, so that only those are built again when it moves.
//!
//! Upstream builds the whole window for each change of the focus. Whatever opens takes the focus, so its first picture took
//! as long as all of the window does. A view that asks whether something has the focus depends on the answer for that alone,
//! and hardly any answers change: those for what had the focus and for what gets it, and those for what is around the two.

use std::cell::RefCell;

use crate::{FocusId, Window, fast::dependencies::StateVersion};
use gpui_util::collections::FxHashMap;
use smallvec::SmallVec;

/// The questions that the views in a window asked. Each has a version that a new answer raises.
#[derive(Default)]
pub(crate) struct FocusReads {
    /// Whether this has the focus.
    has: Versions,
    /// Whether the focus is in this.
    contains: Versions,
    /// Whether something is within what has the focus.
    within: StateVersion,
    /// What has the focus.
    which: StateVersion,
    /// The way from the root of the window to the focus, as the answers have it.
    path: RefCell<SmallVec<[FocusId; 8]>>,
}

#[derive(Default)]
struct Versions(RefCell<Asked>);

#[derive(Default)]
struct Asked {
    of: FxHashMap<FocusId, StateVersion>,
    sweep_at: usize,
}

impl Versions {
    fn of(&self, id: FocusId) -> StateVersion {
        let asked = &mut *self.0.borrow_mut();
        // Views that are gone don't ask any more.
        if asked.of.len() >= asked.sweep_at.max(256) {
            asked.of.retain(|_, version| version.is_read());
            asked.sweep_at = asked.of.len() * 2;
        }
        asked.of.entry(id).or_default().clone()
    }

    /// Returns whether anybody asked about it.
    fn changed(&self, id: FocusId) -> bool {
        let asked = self.0.borrow();
        let version = asked.of.get(&id).filter(|version| version.is_read());
        version.inspect(|version| version.bump()).is_some()
    }
}

/// A view asks whether `id` has the focus.
pub(crate) fn has(window: &Window, id: FocusId) {
    let state = &window.retained_state;
    state
        .ambient_reads
        .note_state(|| state.focus_reads.has.of(id));
}

/// A view asks whether the focus is in `id`.
pub(crate) fn contains(window: &Window, id: FocusId) {
    let state = &window.retained_state;
    state
        .ambient_reads
        .note_state(|| state.focus_reads.contains.of(id));
}

/// A view asks whether something is within what has the focus.
pub(crate) fn within(window: &Window) {
    let state = &window.retained_state;
    state
        .ambient_reads
        .note_state(|| state.focus_reads.within.clone());
}

/// A view asks what has the focus.
pub(crate) fn which(window: &Window) {
    let state = &window.retained_state;
    state
        .ambient_reads
        .note_state(|| state.focus_reads.which.clone());
}

/// Gives the focus to something else, or to nothing, and draws the views again that show it.
pub(crate) fn go(window: &mut Window, to: Option<FocusId>) {
    let from = std::mem::replace(&mut window.focus, to);
    if from == to {
        return;
    }
    let reads = &window.retained_state.focus_reads;
    for id in from.into_iter().chain(to) {
        reads.has.changed(id);
    }
    reads.which.bump();
    follow(window);
    draw(window);
}

/// Something has the focus that was drawn for the first time, or in another place, or the focus moved: raises the versions
/// of what is around it now and wasn't, and the other way round. Returns whether anybody asked about those. The answers
/// come from the frame drawn last, so this comes after each.
pub(crate) fn follow(window: &Window) -> bool {
    let now = window.focus.map(|id| {
        let mut path = window.rendered_frame.dispatch_tree.focus_path(id);
        // It may not have been drawn yet, but it contains itself.
        if path.is_empty() {
            path.push(id);
        }
        path
    });
    let now = now.unwrap_or_default();
    let reads = &window.retained_state.focus_reads;
    let before = reads.path.replace(now.clone());
    if before == now {
        return false;
    }
    let mut is_asked = reads.within.is_read();
    reads.within.bump();
    let gone = before.iter().filter(|id| !now.contains(id));
    for id in gone.chain(now.iter().filter(|id| !before.contains(id))) {
        is_asked |= reads.contains.changed(*id);
    }
    is_asked
}

/// Draws the views again that show where the focus is, on the next frame.
pub(crate) fn draw(window: &mut Window) {
    if window.retained_state.view_retention {
        crate::fast::retained::draw_next_frame(window);
    } else {
        window.refresh();
    }
}
