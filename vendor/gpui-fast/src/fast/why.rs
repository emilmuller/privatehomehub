// Added for Private Home Hub.
//! Says why views are built instead of drawn again from the last frame, for whoever looks for what makes a page slow.
//! Nothing is written down unless the profiler traces.

use crate::{
    App, EntityId, GlobalElementId, SharedString, Window, fast::splice::view_entity,
    profiler::trace_enabled,
};
use gpui_util::collections::{FxHashMap, FxHashSet};
use std::{any::TypeId, cell::RefCell, mem, panic::Location};

/// So many are kept until somebody takes them.
const MOST: usize = 20_000;

/// A view that was built.
#[derive(Clone, Debug)]
pub struct Built {
    /// The name of its type.
    pub view: &'static str,
    /// What made it necessary.
    pub why: SharedString,
}

#[derive(Default)]
struct Log {
    /// Where each entity was notified last.
    notified: FxHashMap<EntityId, &'static Location<'static>>,
    /// The type of each entity that was updated.
    types: FxHashMap<EntityId, &'static str>,
    /// Where the next update comes from.
    updating: Option<&'static Location<'static>>,
    /// Where each entity was updated last while no view was built.
    updated: FxHashMap<EntityId, &'static Location<'static>>,
    /// Where each entity was updated last while a view was built.
    written: FxHashMap<EntityId, &'static Location<'static>>,
    /// The names of the globals that were written.
    globals: FxHashMap<TypeId, &'static str>,
    /// Where a whole window was refreshed last.
    refreshed: Option<&'static Location<'static>>,
    /// Why a view wasn't drawn from the last frame around what changed in it.
    around: FxHashMap<EntityId, String>,
    /// Why what scrolls in a view is drawn again for each step, instead of only moved.
    scrolls: FxHashMap<EntityId, String>,
    /// The views of which that was only moved with the last picture.
    moved: FxHashSet<EntityId>,
    built: Vec<Built>,
}

thread_local! {
    static LOG: RefCell<Log> = RefCell::default();
}

/// The views built since this was called last. Empty unless [`crate::profiler::set_trace_enabled`] was called.
pub fn take_built() -> Vec<Built> {
    LOG.with_borrow_mut(|log| mem::take(&mut log.built))
}

#[inline(always)]
pub(crate) fn note_notified(entity: EntityId, from: &'static Location<'static>) {
    if trace_enabled() {
        LOG.with_borrow_mut(|log| log.notified.insert(entity, from));
    }
}

#[inline(always)]
pub(crate) fn note_refreshed(from: &'static Location<'static>) {
    if trace_enabled() {
        LOG.with_borrow_mut(|log| log.refreshed = Some(from));
    }
}

#[inline(always)]
pub(crate) fn note_global<G: 'static>() {
    if trace_enabled() {
        LOG.with_borrow_mut(|log| {
            log.globals
                .insert(TypeId::of::<G>(), std::any::type_name::<G>())
        });
    }
}

#[inline(always)]
pub(crate) fn note_updating(from: &'static Location<'static>) {
    if trace_enabled() {
        LOG.with_borrow_mut(|log| log.updating = Some(from));
    }
}

#[inline(always)]
pub(crate) fn note_updated(entity: EntityId, entity_type: &'static str, is_drawing: bool) {
    if trace_enabled() {
        LOG.with_borrow_mut(|log| {
            log.types.insert(entity, entity_type);
            if let Some(from) = log.updating.take() {
                let log = match is_drawing {
                    true => &mut log.written,
                    false => &mut log.updated,
                };
                log.insert(entity, from);
            }
        });
    }
}

/// Notes why the view of `id` can't be drawn from the last frame around the views in it that changed.
#[inline(always)]
pub(crate) fn note_around(id: &GlobalElementId, why: impl FnOnce() -> String) {
    if trace_enabled()
        && let Some(entity) = view_entity(id)
    {
        // It asks this log for names, so it isn't borrowed meanwhile.
        let why = why();
        LOG.with_borrow_mut(|log| log.around.insert(entity, why));
    }
}

/// Notes why a list builds the row again that `views` are in.
#[inline(always)]
pub(crate) fn note_row(views: &[EntityId], why: impl FnOnce() -> String) {
    if trace_enabled() && !views.is_empty() {
        let why = format!("its row is built again: {}", why());
        LOG.with_borrow_mut(|log| {
            for view in views {
                log.around.insert(*view, why.clone());
            }
        });
    }
}

/// Notes why what scrolls in `view` is drawn again instead of only moved. Without a reason, the one from before stays.
#[inline(always)]
pub(crate) fn note_scroll(view: Option<EntityId>, why: impl FnOnce() -> Option<String>) {
    if trace_enabled()
        && let Some(view) = view
    {
        let why = why();
        LOG.with_borrow_mut(|log| {
            log.moved.remove(&view);
            if let Some(why) = why {
                log.scrolls.insert(view, why);
            }
        });
    }
}

/// Notes that what scrolls in `view` was only moved.
#[inline(always)]
pub(crate) fn note_moved(view: Option<EntityId>) {
    if trace_enabled()
        && let Some(view) = view
    {
        LOG.with_borrow_mut(|log| log.moved.insert(view));
    }
}

/// The type of the view that an entity is.
pub(crate) fn type_of(entity: EntityId) -> &'static str {
    LOG.with_borrow(|log| log.types.get(&entity).copied().unwrap_or("something"))
}

/// Notes that `view` is about to be built.
#[inline(always)]
pub(crate) fn note_built(
    view: &'static str,
    entity: EntityId,
    id: &GlobalElementId,
    window: &Window,
    cx: &App,
) {
    if trace_enabled() {
        let why = reason(entity, id, window, cx).into();
        LOG.with_borrow_mut(|log| {
            if log.built.len() < MOST {
                log.built.push(Built { view, why });
            }
            log.notified.remove(&entity);
            log.around.remove(&entity);
        });
    }
}

fn reason(entity: EntityId, id: &GlobalElementId, window: &Window, cx: &App) -> String {
    if window.refreshing {
        return match LOG.with_borrow(|log| log.refreshed) {
            Some(from) => format!("the whole window was refreshed by {from}"),
            None => "the whole window was refreshed".into(),
        };
    }
    let around = LOG.with_borrow(|log| log.around.get(&entity).cloned());
    let retained = &window.rendered_frame.retained;
    let Some(record) = retained.find(id).map(|index| &retained.records[index]) else {
        return around.unwrap_or_else(|| "it wasn't there before".into());
    };
    let notified = |entity: &EntityId| LOG.with_borrow(|log| log.notified.get(entity).copied());
    if let Some(from) = notified(&entity) {
        let scrolls = LOG.with_borrow(|log| {
            let is_drawn = !log.moved.contains(&entity);
            log.scrolls.get(&entity).filter(|_| is_drawn).cloned()
        });
        let scrolls = scrolls.map_or(String::new(), |why| {
            format!(", and what scrolls in it is drawn again because {why}")
        });
        return format!("notified by {from}{scrolls}");
    }
    if let Some(why) = around {
        return why;
    }
    let reads = &record.dependencies;
    if let Some(changed) = cx.first_changed(reads, window.inside_notified_view()) {
        return changed;
    }
    let is_other = |(hitbox, was): &&(crate::HitboxId, bool)| hitbox.hovered_now(window) != *was;
    if let Some((hitbox, was)) = record.hover_dependencies.iter().find(is_other) {
        let hitboxes = &window.rendered_frame.hitboxes;
        let bounds = hitboxes
            .iter()
            .find(|there| there.id == *hitbox)
            .map(|there| there.bounds);
        let what = if *was { "left" } else { "came to" };
        return match bounds {
            Some(at) => format!("the pointer {what} something of {:.0?}", at.size),
            None => format!("the pointer {what} something"),
        };
    }
    if window.retained_state.dirty_subtrees.contains(id) {
        return "something in it was hovered, pressed or scrolled".into();
    }
    if crate::fast::layers::invalidate::offset_read_changed(window, reads) {
        return "a scroll offset changed".into();
    }
    "it moved, or the view around it was built".into()
}

/// What a kind of state that views read is called.
pub(crate) fn name_of(global: TypeId) -> &'static str {
    use crate::fast::dependencies::ambient::{Hovered, Keys, Place, Pointer};
    if global == TypeId::of::<Pointer>() {
        "where the pointer is"
    } else if global == TypeId::of::<Keys>() {
        "the keys that are held"
    } else if global == TypeId::of::<Hovered>() {
        "whether the pointer is in the window"
    } else if global == TypeId::of::<Place>() {
        "where the window is"
    } else {
        LOG.with_borrow(|log| log.globals.get(&global).copied())
            .unwrap_or("a global")
    }
}

/// Where `entity` was notified last, in words.
pub(crate) fn notified_from(entity: EntityId) -> String {
    LOG.with_borrow(|log| {
        let what = log.types.get(&entity).copied().unwrap_or("something");
        match (log.notified.get(&entity), log.updated.get(&entity)) {
            (Some(from), _) => format!("it read {what}, notified by {from}"),
            (None, Some(from)) => format!("it read {what}, updated by {from}"),
            (None, None) => format!("it read {what}, which was updated"),
        }
    })
}

/// Where `entity` was updated last while another view was built, in words.
pub(crate) fn written_from(entity: EntityId) -> String {
    LOG.with_borrow(|log| {
        let what = log.types.get(&entity).copied().unwrap_or("something");
        match log.written.get(&entity) {
            Some(from) => format!("it read {what}, updated while the window drew by {from}"),
            None => format!("it read {what}, which was updated while the window drew"),
        }
    })
}
