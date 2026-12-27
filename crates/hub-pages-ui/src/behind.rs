//! What is behind Home, and behind the start window on a computer that has no Home: the background that somebody chose, or
//! nothing, if they hide it.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, Window};
use hub_app::{HomeBackground, connection_line, frame_on};
use hub_client::protocol::{
    background::Background,
    front::{HomePlaced, HomeSize},
};
use hub_day_ui::Front;
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{Backdrop, ground_for, over_photo};

use crate::look;

/// Puts it there as soon as it is known, and again whenever they choose something else.
pub struct Behind {
    backdrop: Entity<Backdrop>,
    front: Entity<Front>,
    photo: Entity<PhotoOfTheDay>,
    /// How many pixels wide the window was when it was put there.
    wide: f32,
    is_picture: bool,
    is_set: bool,
}

impl Behind {
    pub fn new(backdrop: Entity<Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let front = Front::of(cx);
        cx.observe_in(&front, window, |this, _, window, cx| this.set(window, cx)).detach();
        let photo = cx.new(PhotoOfTheDay::background);
        cx.observe_in(&photo, window, |this, _, window, cx| this.set(window, cx)).detach();
        cx.observe_global_in::<HomeBackground>(window, Self::set).detach();
        // A larger window can show more of it. One that somebody only moves shows the same.
        let resized = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if this.wide != wide(window) {
                this.set(window, cx);
            }
        };
        cx.observe_window_bounds(window, resized).detach();
        let mut behind = Self { backdrop, front, photo, wide: 0., is_picture: true, is_set: false };
        behind.set(window, cx);
        behind
    }

    /// A photo, a scene, or nothing. Until that is known, what is there stays.
    fn set(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        self.wide = wide(window);
        if self.front.read(cx).page().is_none() {
            return;
        }
        let is_picture = placed(&self.front, cx).is_some();
        let shows_photo = is_picture && self.has_photo(cx);
        look::set_scene_on_home(is_picture && !shows_photo, cx);
        let photo = match shows_photo {
            true => match self.photo.update(cx, |photo, cx| photo.scene(self.wide, cx)) {
                Some(photo) => Some(photo),
                // It is on its way.
                None => return self.backdrop.update(cx, |backdrop, cx| backdrop.wait_for_photo(window, cx)),
            },
            false => None,
        };
        (self.is_set, self.is_picture) = (true, is_picture);
        self.backdrop.update(cx, |backdrop, cx| match is_picture {
            true => backdrop.show(photo, window, cx),
            false => backdrop.clear(cx),
        });
    }

    /// Whether they chose a photo. It is a scene if there are no photos.
    fn has_photo(&self, cx: &App) -> bool {
        !matches!(HomeBackground::get(cx), Background::Scene(_)) && !self.photo.read(cx).is_empty()
    }

    /// The photo, if that is what is there.
    pub fn photo(&self, cx: &App) -> Option<&Entity<PhotoOfTheDay>> {
        (placed(&self.front, cx).is_some() && self.has_photo(cx)).then_some(&self.photo)
    }

    pub fn backdrop(&self) -> &Entity<Backdrop> {
        &self.backdrop
    }

    /// Whether there is a picture. It is dark, so what lies on it is white.
    pub fn is_picture(&self) -> bool {
        self.is_picture
    }

    /// Whether what belongs there is there.
    pub fn is_set(&self) -> bool {
        self.is_set
    }
}

fn wide(window: &Window) -> f32 {
    window.viewport_size().width.as_f32() * window.scale_factor()
}

/// The background among what the hub chose for them. There always is one, unless they hide it.
pub fn placed(front: &Entity<Front>, cx: &App) -> Option<HomePlaced> {
    front.read(cx).things().into_iter().find(|placed| placed.size == HomeSize::Background)
}

/// What a window has around its content if there can be a picture behind that.
pub fn framed<V>(is_picture: bool, content: impl IntoElement, window: &Window, cx: &mut Context<V>) -> Div {
    let connection = match is_picture {
        true => over_photo(cx, |cx| connection_line(cx)).into_any_element(),
        false => connection_line(cx).into_any_element(),
    };
    // The words on it are white by day as well.
    frame_on(ground_for(move |_| is_picture), content, window, cx).child(connection)
}
