//! The widgets that somebody has on the desktop of this computer.

use std::{collections::HashMap, fs, path::PathBuf, time::Duration};

use gpui_kit::{App, Bounds, Context, Entity, Global, Pixels, Task, px};
use hub_app::{keep, kept, own_folder};
use hub_screens_ui::Screens;
use hub_ui::on_desktop::{Screen, Spot, has_place, on_screens, screens};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    kinds::{Extent, Kind},
    places::{At, first_free, settled},
    widget::Shown,
};

/// Screens come one by one, and the taskbar after them.
const SETTLES: Duration = Duration::from_millis(400);

/// One that is there, also while its screen is not.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub id: Uuid,
    pub kind: Kind,
    pub extent: Extent,
    at: At,
}

/// What is kept on this computer.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    widgets: Vec<serde_json::Value>,
    #[serde(default)]
    is_off: bool,
    #[serde(default)]
    is_known: bool,
}

pub struct Widgets {
    all: Vec<Placed>,
    is_off: bool,
    /// Whether somebody has done anything with them. Until then, the first ones are just there, and nobody may know that
    /// there are more.
    is_known: bool,
    windows: HashMap<Uuid, Shown>,
    file: Option<PathBuf>,
    saving: Option<Task<()>>,
    arranging: Option<Task<()>>,
}

impl Widgets {
    /// Those of whoever is signed in. They are on the desktop from the first time on, and gone when they leave.
    pub fn of(cx: &mut App) -> Entity<Self> {
        if let Some(there) = kept(cx) {
            return there;
        }
        let this = keep(cx, Self::new);
        this.update(cx, |this, cx| this.arrange(cx));
        this
    }

    /// The same if they are on the desktop already.
    pub fn kept(cx: &App) -> Option<Entity<Self>> {
        kept(cx)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let file = own_folder(cx).map(|folder| folder.join("widgets.json"));
        let kept = file.as_ref().and_then(|file| fs::read(file).ok());
        let kept = kept.and_then(|kept| {
            serde_json::from_slice::<Kept>(&kept)
                .inspect_err(|error| tracing::warn!(%error, "nobody knows which widgets there were"))
                .ok()
        });
        // What the assistant made can be removed, and its widget goes with it.
        let made = Screens::all(cx);
        cx.observe(&made, |this, made, cx| {
            let made = made.read(cx);
            let is_gone = |placed: &Placed| matches!(placed.kind, Kind::Screen(id) if made.is_gone(id));
            let gone: Vec<Uuid> = this.all.iter().filter(|placed| is_gone(placed)).map(|placed| placed.id).collect();
            if !gone.is_empty() {
                this.all.retain(|placed| !gone.contains(&placed.id));
                this.arrange(cx);
                this.save(cx);
                cx.notify();
            }
        })
        .detach();
        let this = cx.weak_entity();
        on_screens(
            move |cx| {
                let _ = this.update(cx, |this, cx| this.arrange_soon(cx));
            },
            cx,
        )
        .detach();
        cx.on_release(|this, cx| this.windows.drain().for_each(|(_, shown)| shown.window.close(cx))).detach();
        let is_off = kept.as_ref().is_some_and(|kept| kept.is_off);
        let is_known = kept.as_ref().is_some_and(|kept| kept.is_known);
        let mut this = Self {
            // What a later version of the app put there is left out.
            all: kept
                .iter()
                .flat_map(|kept| &kept.widgets)
                .filter_map(|one| serde_json::from_value(one.clone()).ok())
                .collect(),
            is_off,
            is_known,
            windows: HashMap::new(),
            file,
            saving: None,
            arranging: None,
        };
        if kept.is_none() {
            for kind in [Kind::Events, Kind::Weather, Kind::Attention, Kind::ForYou] {
                this.put(kind, Extent::Medium, cx);
            }
            this.save(cx);
        }
        this
    }

    pub fn is_on(&self) -> bool {
        !self.is_off
    }

    pub fn is_known(&self) -> bool {
        self.is_known
    }

    /// Somebody knows how to get more of them, and needs no hint any more.
    pub fn know(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.is_known, true) {
            self.save(cx);
            cx.notify();
        }
    }

    /// Takes all of them off the desktop, or puts them back where they were.
    pub fn turn(&mut self, is_on: bool, cx: &mut Context<Self>) {
        self.is_off = !is_on;
        self.changed(cx);
    }

    /// Whether what this shows is on the desktop anyway, in any size.
    pub fn shows(&self, kind: Kind) -> bool {
        self.all.iter().any(|placed| placed.kind == kind)
    }

    pub fn has(&self, kind: Kind, extent: Extent) -> Option<Uuid> {
        self.all.iter().find(|placed| placed.kind == kind && placed.extent == extent).map(|placed| placed.id)
    }

    /// Puts one on the desktop, or takes it away if it is there.
    pub fn turn_over(&mut self, kind: Kind, extent: Extent, cx: &mut Context<Self>) {
        match self.has(kind, extent) {
            Some(id) => self.remove(id, cx),
            None => self.add(kind, extent, cx),
        }
    }

    /// Puts one of this kind on the desktop if there is none, whatever its size.
    pub fn have(&mut self, kind: Kind, cx: &mut Context<Self>) {
        match self.shows(kind) {
            false => self.add(kind, kind.extents()[0], cx),
            true if self.is_off => self.turn(true, cx),
            true => {}
        }
    }

    /// Puts one on the desktop, where there is room for it.
    fn add(&mut self, kind: Kind, extent: Extent, cx: &mut Context<Self>) {
        self.is_off = false;
        self.put(kind, extent, cx);
        self.changed(cx);
    }

    fn put(&mut self, kind: Kind, extent: Extent, cx: &App) {
        let screens = screens(cx);
        let column = Extent::Medium.room().width;
        let place = |screen: &Screen| {
            let there = self.on(screen.id, None, &screens);
            first_free(extent.room(), column, &there, screen).map(|bounds| (*screen, bounds))
        };
        // When everything is full, it lies on top of another one, and can be moved.
        let place = screens.iter().find_map(place).or_else(|| {
            let screen = *screens.first()?;
            Some((screen, first_free(extent.room(), column, &[], &screen)?))
        });
        let Some((screen, bounds)) = place else { return };
        let at = At::of(Spot { screen: screen.id, bounds }, screen.free);
        self.all.push(Placed { id: Uuid::now_v7(), kind, extent, at });
    }

    pub fn remove(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.all.retain(|placed| placed.id != id);
        self.changed(cx);
    }

    /// One of them, if its window is there.
    pub fn get(&self, id: Uuid) -> Option<(Placed, &Shown)> {
        let placed = self.all.iter().find(|placed| placed.id == id)?;
        Some((*placed, self.windows.get(&id)?))
    }

    pub fn resize(&mut self, id: Uuid, extent: Extent, cx: &mut Context<Self>) {
        let screens = screens(cx);
        let Some(index) = self.all.iter().position(|placed| placed.id == id) else { return };
        let placed = self.all[index];
        if let Some(screen) = screen_of(&placed, &screens) {
            let others = self.on(screen.id, Some(id), &screens);
            let bounds = settled(placed.at.on(extent.room(), screen.free), &others, screen);
            self.all[index].at = At::of(Spot { screen: screen.id, bounds }, screen.free);
        }
        self.all[index].extent = extent;
        if let Some(face) = self.windows.get(&id).and_then(|shown| shown.face(cx).cloned()) {
            face.update(cx, |face, cx| face.set_extent(extent, cx));
        }
        self.changed(cx);
    }

    /// Somebody let go of one here. Gives back where it goes.
    pub fn dropped(&mut self, id: Uuid, spot: Spot, cx: &mut Context<Self>) -> Option<Spot> {
        let screens = screens(cx);
        let screen = screens.iter().find(|screen| screen.id == spot.screen)?;
        let bounds = settled(spot.bounds, &self.on(screen.id, Some(id), &screens), screen);
        let spot = Spot { bounds, ..spot };
        self.is_known = true;
        self.all.iter_mut().find(|placed| placed.id == id)?.at = At::of(spot, screen.free);
        self.save(cx);
        Some(spot)
    }

    /// Where those are that are on this screen.
    fn on(&self, screen: Uuid, without: Option<Uuid>, screens: &[Screen]) -> Vec<Bounds<Pixels>> {
        let all = self.all.iter().filter(|placed| Some(placed.id) != without);
        let its = all.filter_map(|placed| {
            let there = screen_of(placed, screens).filter(|there| there.id == screen)?;
            Some(placed.at.on(placed.extent.room(), there.free))
        });
        its.collect()
    }

    /// Somebody did something with them.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.is_known = true;
        self.arrange(cx);
        self.save(cx);
        cx.notify();
    }

    fn arrange_soon(&mut self, cx: &mut Context<Self>) {
        self.arranging = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLES).await;
            let _ = this.update(cx, |this, cx| this.arrange(cx));
        }));
    }

    /// Opens, moves and closes windows until they are what there should be.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        // Whatever is locked goes on for whoever locked it, and nobody else has a widget with the same id.
        if let Some(Locked(locked)) = cx.try_global::<Locked>().is_some().then(|| cx.remove_global::<Locked>()) {
            for (id, shown) in locked {
                match self.all.iter().find(|placed| placed.id == id) {
                    Some(placed) => {
                        shown.unlock(*placed, cx.weak_entity(), cx);
                        self.windows.insert(id, shown);
                    }
                    None => shown.window.fade(cx),
                }
            }
        }
        let screens = screens(cx);
        let wanted: Vec<(Placed, Spot)> = self
            .all
            .iter()
            .filter(|_| !self.is_off && has_place(cx))
            .filter_map(|placed| {
                let screen = screen_of(placed, &screens)?;
                Some((*placed, Spot { screen: screen.id, bounds: placed.at.on(placed.extent.room(), screen.free) }))
            })
            .collect();
        self.windows.retain(|id, shown| {
            let stays = wanted.iter().any(|(placed, _)| placed.id == *id);
            if !stays {
                shown.window.fade(cx);
            }
            stays
        });
        for (placed, spot) in wanted {
            match self.windows.get(&placed.id) {
                Some(shown) if !is_same(shown.window.spot(cx), spot) => shown.window.move_to(spot, cx),
                Some(_) => {}
                None => match Shown::open(placed, spot, cx.weak_entity(), cx) {
                    Ok(shown) => {
                        self.windows.insert(placed.id, shown);
                    }
                    Err(error) => tracing::warn!(%error, "a widget doesn't open"),
                },
            }
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.file.clone() else { return };
        let widgets = self.all.iter().filter_map(|placed| serde_json::to_value(placed).ok()).collect();
        let kept = Kept { widgets, is_off: self.is_off, is_known: self.is_known };
        let before = self.saving.take();
        self.saving = Some(cx.background_executor().spawn(async move {
            // The last one wins.
            if let Some(before) = before {
                before.await;
            }
            let written = serde_json::to_vec_pretty(&kept).map_err(Into::into).and_then(|kept| fs::write(&file, kept));
            if let Err(error) = written {
                tracing::warn!(%error, "where the widgets are is not kept");
            }
        }));
    }
}

/// The windows of somebody who has locked the hub. They stay where they are until that person or somebody else comes in.
struct Locked(HashMap<Uuid, Shown>);

impl Global for Locked {}

/// Hides what is in the widgets, and offers `unlock` in its place. Has to run before the account is left.
pub fn lock(unlock: fn(&mut App), cx: &mut App) {
    let Some(widgets) = Widgets::kept(cx) else { return };
    let windows = widgets.update(cx, |widgets, _| {
        widgets.arranging = None;
        std::mem::take(&mut widgets.windows)
    });
    windows.values().for_each(|shown| shown.lock(unlock, cx));
    cx.set_global(Locked(windows));
}

/// Whether nobody could see a difference. Places are kept from the nearest corner, which loses a hair on the way.
fn is_same(one: Spot, other: Spot) -> bool {
    let near = |one: Pixels, other: Pixels| (one - other).abs() < px(0.5);
    let (a, b) = (one.bounds, other.bounds);
    one.screen == other.screen
        && near(a.left(), b.left())
        && near(a.top(), b.top())
        && near(a.right(), b.right())
        && near(a.bottom(), b.bottom())
}

/// Where one belongs, or the main screen while that is not connected.
fn screen_of<'a>(placed: &Placed, screens: &'a [Screen]) -> Option<&'a Screen> {
    screens.iter().find(|screen| screen.id == placed.at.screen).or(screens.first())
}
