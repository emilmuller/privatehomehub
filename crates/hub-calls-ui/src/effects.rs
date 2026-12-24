//! Backgrounds and effects: how somebody looks to others in their calls. It shows them themselves while they choose.

use std::{cell::RefCell, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, Context, Div, Entity, FontWeight, Image, ImageFormat, ImageSource, ObjectFit,
    Pixels, Role, SharedString, SpringAnimation, WeakEntity, Window, div, hsla, img, px,
};
use hub_app::{PICTURES, ask_file};
use hub_calls::{Behind, Look, Scene};
use hub_ui::{ActiveStyle, Button, Icon, Notice, StyledText, Tone, motion::GLIDE, open_beside, smooth, switch};

use crate::{
    Calls,
    backgrounds::{self, Background},
    mirror::Mirror,
};

pub const EFFECTS: &str = "Backgrounds and effects";
const WIDTH: Pixels = px(480.);
const SLIGHT_BLUR: &str = "Slight blur";
const BLUR: &str = "Blur";
const LOW_LIGHT: &str = "Low-light mode";
const TOUCH_UP: &str = "Touch-up";
const AUTO_FRAMING: &str = "Auto framing";
const IN_A_ROW: u16 = 4;
const TILE_HEIGHT: Pixels = px(64.);

/// Opens the window, or does nothing if nobody can call on this device.
pub fn open_effects(window: &mut Window, cx: &mut App) {
    let Some(calls) = Calls::here(cx) else { return };
    open_beside(EFFECTS, WIDTH, move |window, cx| cx.new(|cx| Effects::new(&calls, window, cx)), window, cx);
}

/// All that is on, for a line of text.
pub fn in_words(look: &Look) -> String {
    let behind = match &look.behind {
        Behind::Room => None,
        Behind::Soft => Some(SLIGHT_BLUR),
        Behind::Blurred => Some(BLUR),
        Behind::Scene(scene) => Some(scene.name()),
        Behind::Picture(_) => Some("Your own image"),
    };
    let effects = [(look.light, LOW_LIGHT), (look.soft, TOUCH_UP), (look.middle, AUTO_FRAMING)];
    let on = effects.into_iter().filter_map(|(is_on, name)| is_on.then_some(name));
    let all: Vec<_> = behind.into_iter().chain(on).collect();
    if all.is_empty() { "None".into() } else { all.join(", ") }
}

struct Effects {
    calls: WeakEntity<Calls>,
    mirror: Entity<Mirror>,
    own: Vec<Background>,
    /// Whether the last file they chose was no picture.
    failed: bool,
    is_adding: bool,
}

impl Effects {
    fn new(calls: &Entity<Calls>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let caller = calls.read(cx).caller.clone();
        let mirror = cx.new(|cx| Mirror::new(&caller, window, cx));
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
        Self {
            calls: calls.downgrade(),
            mirror,
            own: backgrounds::folder(cx).map(|folder| backgrounds::all(&folder)).unwrap_or_default(),
            failed: false,
            is_adding: false,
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
        let Some(folder) = backgrounds::folder(cx) else { return };
        let asked = ask_file("Choose a background", Some(PICTURES), window);
        cx.spawn(async move |this, cx| {
            let Some(file) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                (this.is_adding, this.failed) = (true, false);
                cx.notify();
            });
            let added = cx.background_executor().spawn(async move { backgrounds::add(&file, &folder) }).await;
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

    fn tiles(&self, look: &Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut tiles: Vec<Tile> = [
            (Behind::Room, "None", Face::Icon("not-allowed")),
            (Behind::Soft, SLIGHT_BLUR, Face::Blur(5.)),
            (Behind::Blurred, BLUR, Face::Blur(9.)),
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
        tiles.into_iter().map(|tile| self.tile(tile, look, cx).into_any_element()).collect()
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
    let radius = px(9.);
    let name = name.into();
    let inside = match face {
        Face::Icon(icon) => div().child(Icon::Named(icon).size(px(20.))),
        Face::Blur(blur) => dots(blur, c.accent),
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
        .min_w_0()
        .cursor_pointer()
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .w_full()
                .h(TILE_HEIGHT)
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
fn dots(size: f32, color: gpui_kit::Hsla) -> Div {
    const STEP: f32 = 13.;
    let all = (0..5).flat_map(|row| (0..8).map(move |column| (row, column))).map(|(row, column)| {
        let (x, y) = ((column as f32 + 0.5) * STEP, (row as f32 + 0.5) * STEP);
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
                let words = div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(name)
                    .child(div().text_caption(&style).text_color(c.text_secondary).child(words));
                div().flex().items_center().child(words).child(switch(id, if on { "On" } else { "Off" }, on, cx, turn))
            };
        let effects = [
            effect("light", LOW_LIGHT, "Brightens your face in a dark room", look.light, |look, on| {
                look.light = on;
            }),
            effect("skin", TOUCH_UP, "Smooths your skin", look.soft, |look, on| look.soft = on),
            effect("framing", AUTO_FRAMING, "Keeps you centered when you move", look.middle, |look, on| {
                look.middle = on;
            }),
        ];
        let tiles = self.tiles(&look, cx);
        let add = Button::new("add-image", "Add image")
            .icon(Icon::Add)
            .small()
            .busy(self.is_adding)
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let failed = self
            .failed
            .then(|| Notice::new(Tone::Critical, "Couldn't add the image. Try another one.").into_any_element());
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.mirror.clone())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().flex().items_center().justify_between().child(heading("Background")).child(add))
                    .child(div().grid().grid_cols(IN_A_ROW).gap_x(px(8.)).gap_y(px(10.)).children(tiles))
                    .child(smooth("failed").children(failed)),
            )
            .child(div().flex().flex_col().gap(px(10.)).child(heading("Effects")).children(effects))
    }
}
