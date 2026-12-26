//! One widget on the desktop: its window, what a click with the right button offers, and what is left of it while the hub
//! is locked.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Context, Entity, SharedString, WeakEntity, Window, div, px};
use hub_app::{desktop_frame, is_watched};
use hub_client::protocol::Audience;
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, HomeTile, Icon, Picked, RightClickMenu, StyledText, TILE_RADIUS,
    on_desktop::{Drag, OnDesktop, Spot},
    tile_name,
};
use uuid::Uuid;

use crate::{
    face::Face,
    kinds::{Extent, Kind},
    show_gallery,
    widgets::{Placed, Widgets},
};

/// A widget with its window.
pub struct Shown {
    pub window: OnDesktop,
    inside: Entity<Inside>,
}

impl Shown {
    pub fn open(placed: Placed, spot: Spot, widgets: WeakEntity<Widgets>, cx: &mut App) -> anyhow::Result<Self> {
        let inside = cx.new(|cx| Inside::new(placed, widgets.clone(), cx));
        let window = OnDesktop::open(spot, TILE_RADIUS, cx, {
            let inside = inside.clone();
            move |_, _| inside
        })?;
        let shown = Self { window, inside };
        shown.listen(placed.id, widgets, cx);
        Ok(shown)
    }

    fn listen(&self, id: Uuid, widgets: WeakEntity<Widgets>, cx: &mut App) {
        let on_drag = move |drag, cx: &mut App| match drag {
            Drag::Moving(_) => None,
            Drag::Dropped(spot) => widgets.update(cx, |widgets, cx| widgets.dropped(id, spot, cx)).ok().flatten(),
        };
        self.window.on_drag(on_drag, cx);
    }

    /// Nothing of what it showed is left, and a click runs `unlock`.
    pub fn lock(&self, unlock: fn(&mut App), cx: &mut App) {
        self.inside.update(cx, |inside, cx| {
            // Once they have left, nobody knows it any more.
            let name = inside.name(cx);
            inside.shows = Shows::Lock { name, unlock };
            cx.notify();
        });
        // Nobody can change where it is, either.
        let spot = self.window.spot(cx);
        self.window.on_drag(move |drag, _| matches!(drag, Drag::Dropped(_)).then_some(spot), cx);
    }

    /// Whoever locked it is back.
    pub fn unlock(&self, placed: Placed, widgets: WeakEntity<Widgets>, cx: &mut App) {
        self.inside.update(cx, |inside, cx| {
            *inside = Inside::new(placed, widgets.clone(), cx);
            cx.notify();
        });
        self.listen(placed.id, widgets, cx);
    }

    /// What is in it, unless it is locked.
    pub fn face<'a>(&self, cx: &'a App) -> Option<&'a Entity<Face>> {
        match &self.inside.read(cx).shows {
            Shows::Face { face, .. } => Some(face),
            Shows::Lock { .. } => None,
        }
    }
}

/// All of a window on the desktop.
struct Inside {
    kind: Kind,
    /// The title of the window, which screen readers say.
    title: SharedString,
    shows: Shows,
    /// Whether somebody wants to see it although others see the screen. Lasts for as long as those do.
    shows_others: bool,
}

enum Shows {
    Face { id: Uuid, face: Entity<Face>, widgets: WeakEntity<Widgets> },
    Lock { name: SharedString, unlock: fn(&mut App) },
}

impl Inside {
    fn new(Placed { id, kind, extent, .. }: Placed, widgets: WeakEntity<Widgets>, cx: &mut Context<Self>) -> Self {
        let face = cx.new(|cx| Face::new(kind, extent, cx));
        cx.observe(&face, |_, _, cx| cx.notify()).detach();
        Self { kind, title: "".into(), shows: Shows::Face { id, face, widgets }, shows_others: false }
    }

    fn set_title(&mut self, title: SharedString, window: &mut Window) {
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }

    /// What others see of it while somebody shares the screen. A click shows it anyway.
    fn hidden(&self, cx: &mut Context<Self>) -> Option<HomeTile> {
        if !is_watched(cx) || self.shows_others || self.kind == Kind::Weather {
            return None;
        }
        let show = cx.listener(|this, _: &ClickEvent, _, cx| {
            this.shows_others = true;
            cx.notify();
        });
        Some(covered(self.name(cx), Icon::Named("eye-off"), "Hidden while you share your screen", show, cx))
    }

    /// What others may read. What the assistant made can have a name that is only for some.
    fn name(&self, cx: &mut App) -> SharedString {
        let is_for_all = match self.kind {
            Kind::Screen(id) => {
                Screens::all(cx).read(cx).get(id).is_some_and(|screen| screen.audience == Audience::Home)
            }
            _ => true,
        };
        self.kind.name(cx).filter(|_| is_for_all).unwrap_or_else(|| "Widget".into())
    }
}

/// A widget without anything that it shows otherwise, and why.
fn covered(
    name: SharedString,
    icon: Icon,
    why: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> HomeTile {
    let style = cx.style();
    let color = style.colors.text_secondary;
    let words = div().text_caption(&style).text_center().text_color(color).child(why);
    let middle = div().flex().flex_col().flex_1().items_center().justify_center().gap(px(6.));
    let middle = middle.child(icon.size(px(22.)).text_color(color)).child(words);
    HomeTile::new("covered", format!("{name}. {why}"), on_click).child(tile_name(name, None, cx)).child(middle)
}

/// What a click with the right button offers.
fn choices(id: Uuid, widgets: &Entity<Widgets>, cx: &App) -> Option<(Vec<Picked>, Vec<Choice>)> {
    let widgets = widgets.read(cx);
    let (placed, shown) = widgets.get(id)?;
    let (offers, act) = shown.face(cx)?.read(cx).offers(cx);
    let offers = offers.into_iter().enumerate().map(|(index, option)| (option, Choice::Offer(act.clone(), index)));
    let extents = Some(placed.kind.extents()).filter(|extents| extents.len() > 1).unwrap_or_default();
    let sizes = extents.iter().map(|extent| {
        let option = Picked::from(extent.name()).chosen(*extent == placed.extent);
        (option, Choice::Resize(*extent))
    });
    let others = [
        (Picked::from("Remove widget").icon(Icon::Delete), Choice::Remove),
        (Picked::from("Edit widgets…").icon(Icon::Edit), Choice::Edit),
    ];
    let mut all: Vec<(Picked, Choice)> = Vec::new();
    for group in [offers.collect::<Vec<_>>(), sizes.collect(), others.into()] {
        let begins = all.len();
        all.extend(group);
        if begins > 0 && begins < all.len() {
            all[begins].0 = all[begins].0.clone().divided();
        }
    }
    Some(all.into_iter().unzip())
}

#[derive(Clone)]
enum Choice {
    /// Something about what it shows.
    Offer(Rc<dyn Fn(usize, &mut App)>, usize),
    Resize(Extent),
    Remove,
    Edit,
    Unlock(fn(&mut App)),
}

impl Render for Inside {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.shows_others &= is_watched(cx);
        let hidden = self.hidden(cx);
        let (there, inside) = match &self.shows {
            Shows::Face { id, face, widgets } => {
                let face = hidden.map_or_else(|| face.clone().into_any_element(), IntoElement::into_any_element);
                let there = Ok((*id, widgets.clone()));
                if let Some(name) = self.kind.name(cx) {
                    self.set_title(name, window);
                }
                (there, face)
            }
            Shows::Lock { name, unlock } => {
                let (name, unlock) = (name.clone(), *unlock);
                self.set_title(name.clone(), window);
                let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| unlock(cx);
                (Err(unlock), covered(name, Icon::Lock, "Locked", open, cx).into_any_element())
            }
        };
        let whole = div().id("widget").size_full().child(inside);
        let whole = whole.right_click_menu(move |_, cx| {
            let widgets = there.as_ref().ok().and_then(|(id, widgets)| Some((*id, widgets.upgrade()?)));
            let (options, choices) = match (&there, &widgets) {
                (Err(unlock), _) => (vec![Picked::from("Unlock").icon(Icon::Lock)], vec![Choice::Unlock(*unlock)]),
                (_, Some((id, widgets))) => choices(*id, widgets, cx).unwrap_or_default(),
                _ => Default::default(),
            };
            let run = move |index: usize, _: &mut Window, cx: &mut App| {
                if let Choice::Unlock(unlock) = &choices[index] {
                    return unlock(cx);
                }
                let Some((id, widgets)) = &widgets else { return };
                match choices[index].clone() {
                    Choice::Offer(act, index) => act(index, cx),
                    Choice::Resize(extent) => widgets.update(cx, |all, cx| all.resize(*id, extent, cx)),
                    Choice::Remove => widgets.update(cx, |all, cx| all.remove(*id, cx)),
                    Choice::Edit | Choice::Unlock(_) => show_gallery(cx),
                }
            };
            (options, run)
        });
        desktop_frame(whole, window, cx)
    }
}
