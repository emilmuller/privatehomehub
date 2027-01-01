//! Something small that floats beside the button that opened it, and points at it. A popover, as macOS calls it.

use std::{any::Any, cell::Cell, rc::Rc};

use gpui_kit::component::{Selectable, popover::Popover};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Bounds, Div, ElementId, FocusHandle, Pixels, Window, canvas, div, point, px};

use crate::{
    OnGlass,
    button::Button,
    glass::glass,
    motion::{Appears, Opener},
    on_photo::on_glass,
    tools::Look,
};

/// All of this is measured on macOS 27.
const RADIUS: Pixels = px(20.);
/// How far what is on it is from its edge.
const INSET: Pixels = px(16.);
/// How far it is from the button. The arrow is there.
pub(crate) const APART: Pixels = px(12.);

/// What such a small window is drawn on, with its arrow to `button`.
pub(crate) fn sheet(button: Option<Bounds<Pixels>>) -> Div {
    div().rounded(RADIUS).on_glass(glass(RADIUS).thick(0.6).points_at(button))
}

/// Where the button is in the window, since it was drawn first.
type Place = Rc<Cell<Option<Bounds<Pixels>>>>;
type OnOpenChange = Box<dyn Fn(&bool, &mut Window, &mut App)>;

/// What [`flyout`] makes.
#[derive(IntoElement)]
pub struct Flyout {
    id: ElementId,
    make: Box<dyn FnOnce(Place, Option<Look>) -> Popover>,
    /// The same as what opens it, for a toolbar to know how wide that is.
    button: Option<Button>,
    in_toolbar: Option<Look>,
    open: Option<bool>,
    focus: Option<FocusHandle>,
    on_open_change: Option<OnOpenChange>,
}

/// Something small that floats next to what opened it and goes away with a click elsewhere or with Escape.
///
/// `anchor` is [`Anchor::TopCenter`], or [`Anchor::BottomCenter`] for one above its button. Where the window has no room it
/// moves aside, and its arrow stays at the button. `trigger` is usually a [`Button`](crate::Button). `content` is drawn
/// again every time, so it should not create entities.
pub fn flyout<E: IntoElement>(
    id: impl Into<ElementId>,
    trigger: impl Selectable + IntoElement + 'static,
    anchor: Anchor,
    content: impl Fn(&mut Window, &mut App) -> E + 'static,
) -> Flyout {
    let id = id.into();
    let button = (&trigger as &dyn Any).downcast_ref::<Button>().cloned();
    let make = {
        let id = id.clone();
        let mut trigger = trigger;
        move |place: Place, in_toolbar: Option<Look>| {
            if let Some(look) = in_toolbar
                && let Some(button) = (&mut trigger as &mut dyn Any).downcast_mut::<Button>()
            {
                button.put_in_toolbar(look);
            }
            let trigger = Trigger { place: place.clone(), trigger, is_open: false };
            Popover::new(id).trigger(trigger).anchor(anchor).offset(APART).appearance(false).content(
                move |_, window, cx| {
                    let button = place.get();
                    let sheet = sheet(button).p(INSET);
                    let opener = button.map_or(Opener::beside(point(0.5, 0.)), Opener::at);
                    on_glass(cx, |cx| sheet.child(content(window, cx)).pops_out_of(opener, "popover"))
                },
            )
        }
    };
    Flyout { id, make: Box::new(make), button, in_toolbar: None, open: None, focus: None, on_open_change: None }
}

impl Flyout {
    pub(crate) fn button(&self) -> Option<&Button> {
        self.button.as_ref()
    }

    /// The same as [`Button::put_in_toolbar`] for what opens it.
    pub(crate) fn put_in_toolbar(&mut self, look: Look) {
        self.in_toolbar = Some(look);
    }

    /// Without this it remembers by itself whether it is open.
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn on_open_change(mut self, change: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_open_change = Some(Box::new(change));
        self
    }

    /// What gets the keys when it opens.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
}

impl RenderOnce for Flyout {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let place = window.use_keyed_state((self.id, "place"), cx, |_, _| Place::default()).read(cx).clone();
        (self.make)(place, self.in_toolbar)
            .when_some(self.open, Popover::open)
            .when_some(self.focus, |this, focus| this.track_focus(&focus))
            .when_some(self.on_open_change, Popover::on_open_change)
    }
}

/// The button, which notes where it is.
#[derive(IntoElement)]
struct Trigger<T: Selectable + IntoElement + 'static> {
    place: Place,
    trigger: T,
    is_open: bool,
}

impl<T: Selectable + IntoElement + 'static> Selectable for Trigger<T> {
    fn selected(self, is_selected: bool) -> Self {
        Self { trigger: self.trigger.selected(is_selected), ..self }
    }

    fn is_selected(&self) -> bool {
        self.trigger.is_selected()
    }

    fn open(self, is_open: bool) -> Self {
        Self { trigger: self.trigger.open(is_open), is_open, ..self }
    }

    fn is_open(&self) -> bool {
        self.trigger.is_open()
    }
}

impl<T: Selectable + IntoElement + 'static> RenderOnce for Trigger<T> {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (place, is_open) = (self.place, self.is_open);
        let measure = canvas(
            move |bounds, window, _| {
                let is_elsewhere = place.replace(Some(bounds)).is_some_and(|before| before != bounds);
                // What points at it has to follow. While nothing does, a page that scrolls isn't built again for it.
                if is_elsewhere && is_open {
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        );
        div().relative().child(self.trigger).child(measure.absolute().inset_0())
    }
}
