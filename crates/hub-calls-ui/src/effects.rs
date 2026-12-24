//! Backgrounds and effects: how somebody looks to others in their calls. It shows them themselves while they choose.

use std::{cell::RefCell, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, Context, Div, Entity, FontWeight, Image, ImageFormat, ImageSource, ObjectFit,
    Pixels, Role, SharedString, SpringAnimation, WeakEntity, Window, div, hsla, img, px,
};
use hub_app::{PICTURES, ask_file};
use hub_calls::{Behind, Look, Place, Preview, Scene, Trouble};
use hub_ui::{ActiveStyle, Icon, Notice, StyledText, Tone, motion::GLIDE, open_beside, smooth, switch};

use crate::{
    Calls, Now,
    backgrounds::{self, Background},
    picture::{Fit, Moving},
    window::trouble_in_words,
};

const TITLE: &str = "Backgrounds and effects";
const WIDTH: Pixels = px(480.);
const INSIDE: Pixels = px(436.);
const GAP: Pixels = px(8.);
const IN_A_ROW: f32 = 4.;
/// Before this, a camera that is only slow to start looks like one that does not work.
const PATIENCE: Duration = Duration::from_secs(4);

/// Opens the window, or does nothing if nobody can call on this device.
pub fn open_effects(window: &mut Window, cx: &mut App) {
    let Some(calls) = cx.try_global::<Now>().and_then(|now| now.0.upgrade()) else { return };
    open_beside(TITLE, WIDTH, move |window, cx| cx.new(|cx| Effects::new(&calls, window, cx)), window, cx);
}

struct Effects {
    calls: WeakEntity<Calls>,
    mine: Entity<Moving>,
    trouble: Option<Trouble>,
    is_slow: bool,
    own: Vec<Background>,
    /// Whether the last file they chose was no picture.
    failed: bool,
    is_adding: bool,
    _preview: Preview,
}

impl Effects {
    fn new(calls: &Entity<Calls>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let caller = calls.read(cx).caller.clone();
        let mine = Moving::new(&caller, Place::Preview, window, cx);
        cx.observe(&mine, |_, _, cx| cx.notify()).detach();
        // Whoever opened this in a call closes it with the call, and does not wonder why the camera is still on.
        let mut was_called = calls.read(cx).active().is_some();
        cx.observe_in(calls, window, move |_, calls, window, cx| {
            let is_called = calls.read(cx).active().is_some();
            if was_called && !is_called {
                window.remove_window();
            }
            was_called = is_called;
            cx.notify();
        })
        .detach();
        let mut troubles = caller.preview_trouble();
        cx.spawn(async move |this, cx| {
            while troubles.changed().await.is_ok() {
                let trouble = *troubles.borrow_and_update();
                let told = this.update(cx, |this: &mut Self, cx| {
                    this.trouble = trouble;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.is_slow = true;
                cx.notify();
            });
        })
        .detach();
        Self {
            calls: calls.downgrade(),
            mine,
            trouble: None,
            is_slow: false,
            own: backgrounds::all(),
            failed: false,
            is_adding: false,
            _preview: caller.preview(),
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Look), cx: &mut Context<Self>) {
        let _ = self.calls.update(cx, |calls, cx| calls.change_look(change, cx));
        cx.notify();
    }

    /// Asks for a picture and takes it as the background.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_adding {
            return;
        }
        let asked = ask_file("Choose a background", Some(PICTURES), window);
        cx.spawn(async move |this, cx| {
            let Some(file) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                (this.is_adding, this.failed) = (true, false);
                cx.notify();
            });
            let added = cx.background_executor().spawn(async move { backgrounds::add(file) }).await;
            let _ = this.update(cx, |this, cx| {
                this.is_adding = false;
                match added {
                    Ok(background) => {
                        this.own.push(background.clone());
                        this.change(|look| look.behind = Behind::Picture(background.picture), cx);
                    }
                    Err(error) => {
                        tracing::info!(%error, "a background could not be added");
                        this.failed = true;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn remove(&mut self, background: &Background, cx: &mut Context<Self>) {
        self.own.retain(|own| own != background);
        let gone = Behind::Picture(background.picture.clone());
        // Their room should not suddenly be there for everybody to see.
        self.change(
            |look| {
                if look.behind == gone {
                    look.behind = Behind::Blurred;
                }
            },
            cx,
        );
        backgrounds::remove(background);
    }

    fn mirror(&self, cx: &App) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let radius = px(12.);
        let picture = self.mine.read(cx).view(Fit::Fill, radius).map(IntoElement::into_any_element);
        let words = match self.trouble {
            Some(trouble) => trouble_in_words(trouble),
            None if self.is_slow => trouble_in_words(Trouble::NoCamera),
            None => "Starting camera",
        };
        let without = picture.is_none().then(|| {
            let icon = Icon::Named(if self.trouble.is_some() { "video-off" } else { "video-call" });
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .px(px(40.))
                .text_center()
                .text_color(c.text_secondary)
                .child(icon.size(px(32.)))
                .child(words)
        });
        div()
            .relative()
            .flex_none()
            .w(INSIDE)
            .h(INSIDE * (9. / 16.))
            .rounded(radius)
            .overflow_hidden()
            .bg(c.subtle_hover)
            .children(without)
            .children(picture)
    }

    fn tiles(&self, look: &Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut tiles: Vec<Tile> = [
            (Behind::Room, "None", Face::Icon("not-allowed")),
            (Behind::Soft, "Slight blur", Face::Blur(5.)),
            (Behind::Blurred, "Blur", Face::Blur(9.)),
        ]
        .into_iter()
        .chain(Scene::ALL.map(|scene| (Behind::Scene(scene), scene.name(), Face::Picture(thumbnail(scene)))))
        .map(|(behind, name, face)| Tile { name: name.into(), face, behind, own: None })
        .collect();
        tiles.extend(self.own.iter().enumerate().map(|(turn, own)| Tile {
            name: format!("Image {}", turn + 1).into(),
            face: Face::Picture(own.thumbnail.clone().into()),
            behind: Behind::Picture(own.picture.clone()),
            own: Some(own.clone()),
        }));
        let mut tiles: Vec<AnyElement> =
            tiles.into_iter().map(|tile| self.tile(tile, look, cx).into_any_element()).collect();
        let add = tile_frame("add-image", "Add image", Face::Icon("add"), false, cx)
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        tiles.push(add.into_any_element());
        tiles
    }

    fn tile(&self, tile: Tile, look: &Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Tile { name, face, behind, own } = tile;
        let is_chosen = look.behind == behind;
        let id = SharedString::from(format!("{behind:?}"));
        let remove = own.map(|own| {
            div()
                .id("remove")
                .role(Role::Button)
                .aria_label("Remove image")
                .absolute()
                .top(px(4.))
                .right(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded_full()
                .bg(hsla(0., 0., 0., 0.62))
                .opacity(0.)
                .group_hover("tile", |this| this.opacity(1.))
                .hover(|this| this.bg(hsla(0., 0., 0., 0.85)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove(&own, cx);
                }))
                .child(Icon::Close.size(px(12.)).plain().text_color(gpui_kit::white()))
        });
        tile_frame(id, name, face, is_chosen, cx)
            .children(remove)
            .on_click(cx.listener(move |this, _, _, cx| this.change(|look| look.behind = behind.clone(), cx)))
    }
}

struct Tile {
    name: SharedString,
    face: Face,
    behind: Behind,
    /// If it is a picture of their own, which they can remove.
    own: Option<Background>,
}

enum Face {
    Icon(&'static str),
    /// A person in front of dots that are out of focus by so much.
    Blur(f32),
    Picture(ImageSource),
}

fn thumbnail(scene: Scene) -> ImageSource {
    thread_local! {
        static ALL: RefCell<Vec<(Scene, Arc<Image>)>> = const { RefCell::new(Vec::new()) };
    }
    ALL.with_borrow_mut(|all| {
        if let Some((_, image)) = all.iter().find(|(it, _)| *it == scene) {
            return image.clone().into();
        }
        let image = Arc::new(Image::from_bytes(ImageFormat::Jpeg, scene.thumbnail().to_vec()));
        all.push((scene, image.clone()));
        image.into()
    })
}

fn tile_frame(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    face: Face,
    is_chosen: bool,
    cx: &App,
) -> gpui_kit::Stateful<Div> {
    let style = cx.style();
    let c = style.colors.clone();
    let wide = (INSIDE - GAP * (IN_A_ROW - 1.)) / IN_A_ROW;
    let high = wide * 0.62;
    let radius = px(9.);
    let name = name.into();
    let inside = match face {
        Face::Icon(icon) => div().child(Icon::Named(icon).size(px(20.))),
        Face::Blur(blur) => dots(blur, wide, high, c.accent),
        Face::Picture(picture) => {
            div().size_full().child(img(picture).size_full().rounded(radius).object_fit(ObjectFit::Cover))
        }
    };
    let accent = c.accent;
    div()
        .id(id.into())
        .group("tile")
        .role(Role::RadioButton)
        .aria_label(name.clone())
        .aria_toggled(if is_chosen { gpui_kit::Toggled::True } else { gpui_kit::Toggled::False })
        .relative()
        .flex()
        .flex_col()
        .gap(px(5.))
        .w(wide)
        .cursor_pointer()
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .w(wide)
                .h(high)
                .rounded(radius)
                .overflow_hidden()
                .bg(c.subtle_hover)
                .child(inside)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(radius)
                        .group_hover("tile", |this| this.bg(hsla(0., 0., 1., 0.08))),
                )
                .child(div().absolute().inset_0().rounded(radius).border_2().border_color(accent).with_spring(
                    "chosen",
                    SpringAnimation::new(GLIDE).to(if is_chosen { 1.0_f32 } else { 0. }),
                    |this, t| this.opacity(t.clamp(0., 1.)),
                )),
        )
        .child(
            div()
                .text_caption(&style)
                .text_color(if is_chosen { c.text } else { c.text_secondary })
                .when(is_chosen, |this| this.font_weight(FontWeight::SEMIBOLD))
                .text_center()
                .truncate()
                .child(name),
        )
}

/// A person in front of dots, the larger the more is blurred.
fn dots(size: f32, wide: Pixels, high: Pixels, color: gpui_kit::Hsla) -> Div {
    let step = 13.;
    let (columns, rows) = ((wide.as_f32() / step) as usize, (high.as_f32() / step) as usize + 1);
    let all = (0..rows).flat_map(|row| (0..columns).map(move |column| (row, column))).map(|(row, column)| {
        let (x, y) = ((column as f32 + 0.5) * step + 3., (row as f32 + 0.5) * step);
        div()
            .absolute()
            .left(px(x - size / 2.))
            .top(px(y - size / 2.))
            .size(px(size))
            .rounded_full()
            .bg(color.opacity(0.26))
    });
    let person = Icon::Person.size(px(32.));
    let middle = div().absolute().inset_0().flex().items_end().justify_center().child(person);
    div().relative().size_full().children(all).child(middle)
}

impl Render for Effects {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let look = self.calls.read_with(cx, |calls, _| calls.look.clone()).unwrap_or_default();
        let heading = |words: &'static str| div().text_strong(&style).child(words);
        let effect =
            |id: &'static str, name: &'static str, words: &'static str, on: bool, change: fn(&mut Look, bool)| {
                let this = cx.weak_entity();
                let turn = move |on: bool, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.change(|look| change(look, on), cx));
                };
                div()
                    .flex()
                    .flex_col()
                    .child(switch(id, name, on, cx, turn))
                    .child(div().text_caption(&style).text_color(c.text_secondary).child(words))
            };
        let effects = [
            effect("light", "Low-light mode", "Brightens your face in a dark room", look.light, |look, on| {
                look.light = on;
            }),
            effect("skin", "Touch-up", "Smooths your skin", look.soft, |look, on| look.soft = on),
            effect("framing", "Auto framing", "Keeps you centered when you move", look.middle, |look, on| {
                look.middle = on;
            }),
        ];
        let tiles = self.tiles(&look, cx);
        let failed = self
            .failed
            .then(|| Notice::new(Tone::Critical, "Couldn't add the image. Try another one.").into_any_element());
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.mirror(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(heading("Background"))
                    .child(div().flex().flex_wrap().gap_x(GAP).gap_y(px(10.)).children(tiles))
                    .child(smooth("failed").children(failed)),
            )
            .child(div().flex().flex_col().gap(px(10.)).child(heading("Effects")).children(effects))
    }
}
