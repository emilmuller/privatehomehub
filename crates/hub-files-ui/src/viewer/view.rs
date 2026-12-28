//! What the window of a photo looks like: the photo in its place, and everything that lies over it.

use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Entity, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    RenderImage, ScrollEvent, SharedString, Size, Stateful, Window, canvas, div, point, px, size,
};
use hub_app::{Print, keep_clear};
use hub_client::protocol::{PreviewSize, WallPhoto};
use hub_ui::{
    ActiveStyle, OnGlass, StyledText, glass,
    motion::{USUAL, follow, mix},
    tools_height,
};
use hub_viewer_ui::{STRIP, Screen, arrows, between, foot, room as dark_room, top_shade};

use super::{ALIKE, SHEET, Viewer};
use crate::{
    cover::sharp,
    film::{self, Film},
    slides,
};

/// Where everything is right now. All of it can be on its way from one place to another, so a share goes from 0 to 1.
struct Places {
    whole: Size<Pixels>,
    photo: Bounds<Pixels>,
    radius: Pixels,
    /// Where the photo has room, which is what it grows from.
    center: Point<Pixels>,
    /// How much of the screen belongs to the photo alone.
    full: f32,
    /// How much of the photo may be behind what lies around it.
    covered: f32,
    /// Below the toolbar.
    top: Pixels,
    /// How much of the bottom the tools of a narrow window take.
    foot: f32,
    /// How far the sheet is open.
    sheet: f32,
    /// How wide everything beside the sheet is.
    width: f32,
    /// How far the bar for photos that look alike is there.
    alike: f32,
    tools: f32,
    /// In a slideshow, the photo before this one and how far this one has come.
    fading: Option<(usize, f32)>,
}

impl Places {
    fn screen(&self) -> Bounds<Pixels> {
        Bounds::new(Point::default(), self.whole)
    }

    /// What cannot be seen should not take clicks.
    fn has_tools(&self) -> bool {
        self.tools > 0.02
    }

    /// How far the photo has come, if it comes in a slideshow.
    fn arriving(&self) -> f32 {
        self.fading.map_or(1., |(_, share)| share)
    }
}

impl Viewer {
    pub(super) fn view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        keep_clear(px(foot(window) + STRIP + 10.), window, cx);
        let places = self.places(window, cx);
        let pictures = self.pictures_in_view(&places, window, cx);
        self.load_next(cx);
        let rings = self.rings(places.photo, window, cx);
        let (full, tools) = (places.full, places.tools);
        let light = mix(0.5, if self.slides.is_some() { 0.62 } else { 1. }, full);
        let has_play_button = self.photos[self.index].video && self.film.is_none();
        // Not while something else in the window has a place there.
        let sides = (places.has_tools() && self.editor.is_none())
            .then(|| arrows(self.index, self.photos.len(), Self::turn_to, cx));
        div()
            .id("viewer")
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Print, _, cx| this.print(cx)))
            .on_key_down(cx.listener(Self::on_key))
            .cursor(self.zoom.cursor())
            .child(dark_room(self.lights(&places, cx), light))
            .child(self.surface(&places, cx).children(pictures).children(rings))
            .children(self.film_waits(&places, cx))
            .children(self.film_bar(&places, window, cx))
            .when(has_play_button, |this| {
                let button = self.play_button(places.photo.center(), cx);
                this.child(div().opacity(tools * places.arriving()).child(button))
            })
            .children((full > 0. || self.film.is_some()).then(|| Self::follows_pointer(cx)))
            .when(places.covered.max(full) > 0. && places.has_tools(), |this| {
                this.child(top_shade().opacity(places.covered.max(full) * tools))
            })
            .children(sides.map(|sides| {
                let room = div().absolute().left_0().top_0().bottom_0().w(px(places.width));
                room.opacity(tools).children(sides)
            }))
            .children(places.has_tools().then(|| self.tools(&places, window, cx)).into_iter().flatten())
            .children(self.says(&places, cx))
            .children((places.sheet > 0.01).then(|| {
                // On a phone it lies over the photo, because nothing would be left of that beside it.
                let (wide, covered) = match places.foot > 0. {
                    true => (places.whole.width - px(24.), 1.),
                    false => (px(SHEET - 20.), places.covered),
                };
                div()
                    .absolute()
                    .top(places.top + px(6.))
                    .bottom(px(places.foot + 12.))
                    .right(px(12.) - (wide + px(20.)) * (1. - places.sheet))
                    .w(wide)
                    .child(self.sheet(covered, cx))
            }))
            .children(self.face_menu(window, cx))
            .children(self.editor.clone())
            .into_any_element()
    }

    fn places(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Places {
        let whole = window.viewport_size();
        let screen = Bounds::new(Point::default(), whole);
        let full = self.screen.full(window, cx);
        let sheet = self.sheet.at(window, cx) * (1. - full);
        let top = tools_height(window, cx);
        let foot = foot(window);
        let beside = if foot > 0. { 0. } else { sheet };
        let side = px(SHEET * beside);
        let alike = follow("alike", f32::from(self.outside.is_some()), USUAL, window, cx).clamp(0., 1.);
        let room = Bounds::new(
            point(px(12.), top + px(6.)),
            size(whole.width - px(24.) - side, whole.height - top - px(foot + STRIP + 12. + ALIKE * alike)),
        );
        let room = between(room, screen, full);
        let current = &self.photos[self.index];
        let (resting, zoom) = self.zoom.place(Self::fit(current, room), room, window, cx);
        let (photo, fading) = match self.slides.as_mut().filter(|_| zoom == 1.) {
            Some(slides) => {
                let slide = slides.place(current, screen, window, cx);
                (between(resting, slide, full), slides.fade(window, cx))
            }
            None => (resting, None),
        };
        // A film has straight corners, and they are straight before it begins.
        let round = 1. - follow("film", f32::from(self.film.is_some()), USUAL, window, cx).clamp(0., 1.);
        Places {
            whole,
            photo,
            radius: px(if zoom > 1. { 0. } else { 6. * (1. - full) * round }),
            center: room.center(),
            full,
            covered: ((zoom - 1.) * 5.).clamp(0., 1.),
            top,
            foot,
            sheet,
            width: (whole.width - side).as_f32() + 20. * beside,
            alike,
            tools: self.screen.tools(window, cx),
            fading,
        }
    }

    /// The photo, with the one before it for as long as that goes, or the film.
    fn pictures_in_view(&self, places: &Places, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let at = |place: Bounds<Pixels>| {
            div().absolute().left(place.origin.x).top(place.origin.y).w(place.size.width).h(place.size.height)
        };
        let mut frame = |one: &WallPhoto, place: Bounds<Pixels>, opacity: f32| {
            let long = place.size.width.max(place.size.height);
            let picture = sharp(one, long, places.radius, &self.pictures, window, cx);
            at(place).opacity(opacity).child(picture).into_any_element()
        };
        let mut frames = Vec::new();
        if let Some((before, share)) = places.fading {
            let before = &self.photos[before];
            // The old one only goes when the new one covers most of it, so that it never gets dark in between.
            frames.push(frame(before, slides::resting(before, places.screen()), ((1. - share) * 2.).min(1.)));
        }
        frames.push(frame(&self.photos[self.index], places.photo, places.arriving()));
        let film = self.film.as_ref().and_then(|film| film.read(cx).picture());
        frames.extend(film.map(|picture| at(places.photo).child(picture).into_any_element()));
        frames
    }

    /// The next ones are there before anybody asks.
    fn load_next(&self, cx: &mut Context<Self>) {
        for next in [self.index + 1, self.index.wrapping_sub(1)] {
            if let Some(next) = self.photos.get(next).filter(|next| next.glimpse.is_some()) {
                self.pictures.update(cx, |pictures, cx| drop(pictures.get(next.id, PreviewSize::Large, cx)));
            }
        }
    }

    /// The room takes on the colours of the photo.
    fn lights(&self, places: &Places, cx: &mut Context<Self>) -> Vec<(Arc<RenderImage>, f32)> {
        let before = places.fading.map(|(before, _)| (before, 1.));
        let photos = before.into_iter().chain([(self.index, places.arriving())]);
        let lights = photos.filter_map(|(index, strength)| {
            let photo = &self.photos[index];
            let glimpse = photo.glimpse.as_ref()?;
            let glimpse = self.pictures.update(cx, |pictures, _| pictures.glimpse(photo.id, glimpse.as_ref()))?;
            Some((glimpse, strength))
        });
        lights.collect()
    }

    /// What the photo lies on. It hears everything that is done with the mouse.
    fn surface(&self, places: &Places, cx: &mut Context<Self>) -> Stateful<Div> {
        let (photo, center) = (places.photo, places.center);
        div()
            .id("photo")
            .absolute()
            .inset_0()
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                if this.zoom.follow_wheel(event, center, cx) {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, window, cx| this.pressed(photo, event, window, cx)),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let over = photo.contains(&event.position);
                if this.over != over {
                    this.over = over;
                    cx.notify();
                }
                if this.zoom.drag(event.position, event.pressed_button == Some(MouseButton::Left)) {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| this.menu(event.position, window, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.zoom.let_go();
                    cx.notify();
                }),
            )
    }

    /// `photo` is where the photo was then.
    fn pressed(&mut self, photo: Bounds<Pixels>, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // Somebody who opened it with two clicks meant nothing else with the second.
        if self.opened.elapsed() < Duration::from_millis(500) {
            return;
        }
        let is_on_photo = photo.contains(&event.position);
        match event.click_count {
            // Back to all of it, or the whole screen for it.
            2 if self.zoom.is_near() => self.zoom.leave(cx),
            2 => {
                // The first click was not meant for the film.
                if is_on_photo {
                    self.with_film(cx, Film::toggle);
                }
                window.toggle_fullscreen();
            }
            _ if self.zoom.is_near() => self.zoom.hold(event.position),
            _ if is_on_photo => self.with_film(cx, Film::toggle),
            _ => {}
        }
        cx.notify();
    }

    /// Follows the pointer also over the buttons, which keep it for themselves.
    fn follows_pointer(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity();
        let hear = move |_, (), window: &mut Window, _: &mut App| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase.capture() {
                    this.update(cx, |this, cx| {
                        this.with_film(cx, |film, cx| film.point(event.position, cx));
                        Screen::wake(this, event.position, cx);
                    });
                }
            });
        };
        canvas(|_, _, _| {}, hear).absolute().size_0()
    }

    fn film_bar(&self, places: &Places, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let film: &Entity<Film> = self.film.as_ref().filter(|_| places.has_tools())?;
        let above =
            Bounds::new(Point::default(), size(px(places.width), places.whole.height - px(places.foot + STRIP)));
        let (at, wide) = film::place_of_bar(places.photo, above);
        let bar = film.update(cx, |film, cx| film.bar(wide, window, cx));
        Some(div().absolute().left(at.x).top(at.y).opacity(places.tools).child(bar))
    }

    fn film_waits(&self, places: &Places, cx: &App) -> Option<Div> {
        const WIDTH: f32 = 400.;
        let ring = self.film.as_ref()?.read(cx).waits()?;
        let center = places.photo.center();
        let there = div().absolute().left(center.x - px(WIDTH / 2.)).top(center.y - px(19.)).w(px(WIDTH));
        Some(there.flex().justify_center().child(ring))
    }

    /// The bar at the top and what is at the bottom.
    fn tools(&mut self, places: &Places, window: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        let tools = places.tools;
        let at_bottom = |bottom: f32| div().absolute().left_0().bottom(px(bottom)).w(px(places.width));
        let mut all = vec![
            div().absolute().inset_0().opacity(tools).child(self.bar(window, cx)),
            at_bottom(places.foot).opacity(tools).child(self.strip(places.width, window, cx)),
        ];
        if places.alike > 0.01 && self.outside.is_some() {
            let bar = self.alike_bar(cx);
            all.push(
                at_bottom(places.foot + STRIP + 2.).flex().justify_center().opacity(tools * places.alike).child(bar),
            );
        }
        all
    }

    /// What went wrong, or why there is no photo. With the sheet open, that says what went wrong.
    fn says(&self, places: &Places, cx: &App) -> Option<Div> {
        let style = cx.style();
        let trouble = self.trouble.clone().filter(|_| places.sheet < 0.5);
        let absent = || -> Option<SharedString> { self.pictures.read(cx).absent(self.photos[self.index].id) };
        let words = trouble.or_else(absent)?;
        let color = if self.trouble.is_some() { style.colors.critical } else { style.colors.text };
        let words = div().px(px(14.)).py(px(8.)).rounded(px(12.)).on_glass(glass(px(12.))).child(words);
        let words = words.text_body(&style).text_color(color);
        Some(
            div()
                .absolute()
                .bottom(px(places.foot + STRIP + 14.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(words),
        )
    }
}
