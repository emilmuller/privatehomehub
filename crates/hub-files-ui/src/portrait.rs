//! Choosing the picture that stands for a person, a contact or a group everywhere: from this computer or from the photos in
//! the hub, and then which part of it others see. A contact can also be somebody from a connected home, who has a picture
//! already, and the assistant can look for one online.

use std::{fs, io, path::PathBuf, rc::Rc, sync::Arc, time::Instant};

use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, CursorStyle, DevicePixels, ElementId, Entity, ExternalPaths, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, Role, ScrollEvent, SharedString, Size,
    Task, Window, black, canvas, div, point, px, size, white,
};
use hub_app::{Account, HomeAssistant, Loaded, PICTURES, ask_file, failure, online, words};
use hub_client::{
    Error, Session,
    protocol::{
        Face, FileKind, Person, PreviewSize, WallPhoto,
        contacts::Contact,
        homes::{HOMES, PersonElsewhere},
    },
};
use hub_ui::{
    ActiveStyle, Avatar, Button, Faces, Icon, Notice, Scrolls, StyledText, Tone, close_dialog, dialog_buttons,
    for_screen, open_dialog, progress_ring_on, smooth,
};
use hub_views::photos::portrait::Cut;
use image::{DynamicImage, codecs::jpeg::JpegEncoder, imageops::FilterType};
use uuid::Uuid;

use crate::{
    cover::{framed, photo},
    files::as_photo,
    pictures::Pictures,
};

const WIDTH: Pixels = px(640.);
/// The square that a picture lies in, and how far the frame stays away from its edges.
const STAGE: Pixels = px(284.);
const RIM: Pixels = px(16.);
const SMALL: Pixels = px(88.);
/// The hub keeps pictures of people this large.
const KEPT: f32 = 512.;
/// Pictures from this computer are made this small before anything else, which is still enough to come close.
const LARGEST: u32 = 3200;
/// How many photos to pick from. For an older one there is a button next to the photo itself.
const OFFERED: usize = 60;

/// Asks which picture shows `person` from now on, starting with `photo` if there is one.
pub fn choose_picture(person: Person, photo: Option<WallPhoto>, window: &mut Window, cx: &mut App) {
    let title = match called(&person, cx) {
        Some(name) => format!("Picture of {name}"),
        None => "Your profile picture".into(),
    };
    let id = person.id;
    let subject = Subject {
        title: title.into(),
        person: Some(id),
        round: 0.5,
        now: Rc::new(move |size, cx| {
            if is_assistant(&person, cx) {
                return HomeAssistant::face("now", size, cx).into_any_element();
            }
            Avatar::new(person.name.clone()).of(id).size(size).into_any_element()
        }),
        done: "Save",
        take: Rc::new(move |jpeg, cx| {
            let session = Account::session(cx);
            online(cx, async move { session.choose_picture(id, jpeg).await })
        }),
        remove: Some(Rc::new(move |cx| {
            let session = Account::session(cx);
            online(cx, async move { session.remove_picture(id).await })
        })),
        contact: None,
    };
    choose(subject, photo, window, cx);
}

/// Asks which picture shows a contact from now on, to everybody who can see the contact.
pub fn choose_picture_of_contact(contact: &Contact, window: &mut Window, cx: &mut App) {
    let (id, name) = (contact.id, SharedString::from(contact.name.clone()));
    let subject = Subject {
        title: format!("Picture of {name}").into(),
        person: Some(id),
        round: 0.5,
        now: Rc::new({
            let name = name.clone();
            move |size, _| Avatar::new(name.clone()).of(id).size(size).into_any_element()
        }),
        done: "Save",
        take: Rc::new(move |jpeg, cx| {
            let session = Account::session(cx);
            online(cx, async move { session.choose_contact_picture(id, jpeg).await })
        }),
        remove: Some(Rc::new(move |cx| {
            let session = Account::session(cx);
            online(cx, async move { session.remove_contact_picture(id).await })
        })),
        contact: Some(name),
    };
    choose(subject, None, window, cx);
}

/// Asks for a photo of something else, such as a group. `take` gets the part that others will see, as a square JPEG.
/// `now` draws what stands for it until then, and `round` is how round it is, as a share of its width.
pub fn choose_photo(
    title: impl Into<SharedString>,
    round: f32,
    now: impl Fn(Pixels, &App) -> AnyElement + 'static,
    take: impl Fn(Vec<u8>, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let subject = Subject {
        title: title.into(),
        person: None,
        round,
        now: Rc::new(now),
        done: "Use photo",
        take: Rc::new(move |jpeg, cx| {
            take(jpeg, cx);
            Task::ready(Ok(()))
        }),
        remove: None,
        contact: None,
    };
    choose(subject, None, window, cx);
}

fn choose(subject: Subject, photo: Option<WallPhoto>, window: &mut Window, cx: &mut App) {
    let title = subject.title.clone();
    let make = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            let mut choosing = Choosing::new(subject, cx);
            if let Some(photo) = photo {
                choosing.open(Source::Hub(photo.id), window, cx);
            }
            choosing
        })
    };
    open_dialog(title, WIDTH, make, window, cx);
}

/// Whom or what a picture is chosen for.
struct Subject {
    /// Says so.
    title: SharedString,
    /// Photos of them come first, and a photo starts with their face.
    person: Option<Uuid>,
    /// How round the picture will be, as a share of its width. With a half it is a circle.
    round: f32,
    /// What stands for it until another picture is chosen.
    now: Rc<dyn Fn(Pixels, &App) -> AnyElement>,
    /// What the button says that takes the picture.
    done: &'static str,
    take: Rc<dyn Fn(Vec<u8>, &mut App) -> Task<Result<(), Error>>>,
    remove: Option<Rc<dyn Fn(&mut App) -> Task<Result<(), Error>>>>,
    /// The name of a contact. There are more places to find their picture.
    contact: Option<SharedString>,
}

/// Somebody in a connected home who has a picture there.
#[derive(Clone)]
struct Elsewhere {
    id: Uuid,
    name: SharedString,
    home: SharedString,
}

impl Elsewhere {
    /// Whether a contact may be called like this.
    fn is_called(&self, name: &str) -> bool {
        let own = format!("{} {}", self.name, self.home).to_lowercase();
        let own: Vec<&str> = own.split_whitespace().collect();
        name.to_lowercase().split_whitespace().any(|word| own.contains(&word))
    }
}

/// For the middle of a sentence. `None` for whoever is asked.
fn called(person: &Person, cx: &App) -> Option<SharedString> {
    let is_me = cx.global::<Account>().me.person.id == person.id;
    (!is_me).then(|| if is_assistant(person, cx) { HomeAssistant::called(cx) } else { person.name.clone().into() })
}

fn is_assistant(person: &Person, cx: &App) -> bool {
    HomeAssistant::person(cx).is_some_and(|assistant| assistant.id == person.id)
}

#[derive(Clone, PartialEq)]
enum Source {
    Computer(PathBuf),
    Hub(Uuid),
}

struct Choosing {
    subject: Subject,
    /// Photos of the person first, and then the newest ones.
    photos: Loaded<Vec<WallPhoto>>,
    /// For a contact, everybody whom it could be. Those with a similar name come first.
    elsewhere: Loaded<Vec<Elsewhere>>,
    /// The contact is this one of them.
    them: Option<Elsewhere>,
    pictures: Entity<Pictures>,
    /// On its way to the stage.
    opening: Option<Source>,
    chosen: Option<Chosen>,
    zoom: Entity<SliderState>,
    /// Where the stage is on the window, and where the pointer took hold of the picture.
    stage: Bounds<Pixels>,
    held: Option<(Point<Pixels>, Cut)>,
    saving: bool,
    trouble: Option<SharedString>,
}

struct Chosen {
    source: Source,
    picture: Arc<DynamicImage>,
    shown: Arc<RenderImage>,
    /// The same out of focus, for where the picture ends before the stage does.
    haze: Arc<RenderImage>,
    since: Instant,
    cut: Cut,
}

impl Choosing {
    fn new(subject: Subject, cx: &mut Context<Self>) -> Self {
        let person = subject.person;
        Loaded::follow(
            cx,
            &["files"],
            |this: &mut Self| &mut this.photos,
            move |session| async move {
                let of_them = async {
                    match person {
                        Some(person) => session.photos_of(person, 0).await,
                        None => Ok(Vec::new()),
                    }
                };
                let (of_them, wall) = tokio::join!(of_them, session.photos_since(None, Some(OFFERED as u32 * 3)));
                let mut photos: Vec<WallPhoto> = of_them?.iter().filter_map(as_photo).collect();
                let first: Vec<Uuid> = photos.iter().map(|photo| photo.id).collect();
                photos.extend(wall?.photos.into_iter().filter(|photo| !first.contains(&photo.id)));
                photos.retain(|photo| !photo.video && photo.glimpse.is_some());
                photos.truncate(OFFERED);
                Ok(photos)
            },
        );
        if let Some(name) = subject.contact.clone() {
            Loaded::follow(
                cx,
                &[HOMES],
                |this: &mut Self| &mut this.elsewhere,
                move |session| {
                    let name = name.clone();
                    async move {
                        let homes = session.homes().await?.homes.into_iter();
                        let mut all: Vec<Elsewhere> = homes
                            .flat_map(|home| {
                                let there = SharedString::from(home.name);
                                let has_picture = |person: &PersonElsewhere| person.picture.is_some();
                                home.people.into_iter().filter(has_picture).map(move |person| Elsewhere {
                                    id: person.id,
                                    name: person.name.into(),
                                    home: there.clone(),
                                })
                            })
                            .collect();
                        all.sort_by_key(|them| !them.is_called(&name));
                        Ok(all)
                    }
                },
            );
        }
        let zoom = cx.new(|_| SliderState::new().min(0.).max(1.).step(0.01));
        cx.subscribe(&zoom, |this, _, event: &SliderEvent, cx| {
            if let (SliderEvent::Change(value), Some(chosen)) = (event, &mut this.chosen) {
                chosen.cut =
                    chosen.cut.zoomed(Cut::zoom_at(value.end()), (0., 0.), frame(this.stage).size.width.as_f32());
                cx.notify();
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            if let Some(chosen) = this.chosen.take() {
                cx.drop_image(chosen.shown, None);
                cx.drop_image(chosen.haze, None);
            }
        })
        .detach();
        let pictures = Pictures::of(cx);
        Self {
            subject,
            photos: Loaded::Loading,
            elsewhere: Loaded::Loading,
            them: None,
            pictures,
            opening: None,
            chosen: None,
            zoom,
            stage: Bounds::default(),
            held: None,
            saving: false,
            trouble: None,
        }
    }

    fn open(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.opening = Some(source.clone());
        self.trouble = None;
        let (session, person, from) = (Account::session(cx), self.subject.person, source.clone());
        let answer = online(cx, async move {
            let (bytes, face) = match from {
                Source::Computer(file) => (read(file).await?, None),
                Source::Hub(photo) => {
                    let (preview, face) =
                        tokio::join!(session.preview(photo, PreviewSize::Large), face_of(&session, photo, person));
                    (preview?.to_vec(), face)
                }
            };
            let open = move || {
                let picture = hub_media::open(&bytes).map_err(|_| None)?;
                let too_large = picture.width().max(picture.height()) > LARGEST;
                let picture = if too_large { picture.thumbnail(LARGEST, LARGEST) } else { picture };
                let shown = for_screen(picture.thumbnail(1600, 1600).into_rgba8());
                let haze = for_screen(picture.thumbnail(48, 48).fast_blur(3.).into_rgba8());
                let cut = Cut::start(picture.width(), picture.height(), face);
                Ok((Arc::new(picture), shown, haze, cut))
            };
            tokio::task::spawn_blocking(open).await.expect("opening a picture does not panic")
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                // Somebody may have picked another one already.
                if this.opening.as_ref() != Some(&source) {
                    return;
                }
                this.opening = None;
                match answer {
                    Ok((picture, shown, haze, cut)) => {
                        this.them = None;
                        this.show(Some(Chosen { source, picture, shown, haze, since: Instant::now(), cut }), window, cx);
                        this.show_zoom(window, cx);
                    }
                    Err(Some(error)) => this.trouble = Some(failure(&error, cx)),
                    Err(None) => {
                        let words = "This image can't be used. Try a JPEG, PNG, WebP or HEIC file.";
                        this.trouble = Some(words.into());
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn show(&mut self, chosen: Option<Chosen>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = std::mem::replace(&mut self.chosen, chosen) {
            cx.drop_image(before.shown, Some(&mut *window));
            cx.drop_image(before.haze, Some(window));
        }
    }

    /// The contact would look like this one does at home.
    fn pick(&mut self, them: Elsewhere, window: &mut Window, cx: &mut Context<Self>) {
        if !self.saving {
            (self.them, self.opening, self.trouble) = (Some(them), None, None);
            self.show(None, window, cx);
            cx.notify();
        }
    }

    fn ask_for_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = ask_file(&self.subject.title, Some(PICTURES), window);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(path) = asked.await {
                let _ = this.update_in(cx, |this, window, cx| this.open(Source::Computer(path), window, cx));
            }
        })
        .detach();
    }

    /// Has the slider say how close the picture is.
    fn show_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = &self.chosen else { return };
        let share = chosen.cut.closeness();
        self.zoom.update(cx, |zoom, cx| zoom.set_value(share, window, cx));
    }

    fn change(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(Cut, f32) -> Cut) {
        let across = frame(self.stage).size.width.as_f32();
        if let Some(chosen) = self.chosen.as_mut().filter(|_| !self.saving) {
            chosen.cut = change(chosen.cut, across);
            self.show_zoom(window, cx);
            cx.notify();
        }
    }

    fn on_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let turned = event.delta.pixel_delta(px(40.)).y.as_f32();
        let around = event.position - frame(self.stage).center();
        self.change(window, cx, |cut, across| {
            cut.zoomed(cut.zoom * (turned / 700.).exp(), (around.x.as_f32(), around.y.as_f32()), across)
        });
        cx.stop_propagation();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        const STEP: f32 = 8.;
        let by = match event.keystroke.key.as_str() {
            "left" => (STEP, 0.),
            "right" => (-STEP, 0.),
            "up" => (0., STEP),
            "down" => (0., -STEP),
            "+" | "=" => return self.change(window, cx, |cut, across| cut.zoomed(cut.zoom * 1.1, (0., 0.), across)),
            "-" => return self.change(window, cx, |cut, across| cut.zoomed(cut.zoom / 1.1, (0., 0.), across)),
            _ => return,
        };
        self.change(window, cx, |cut, across| cut.moved(by, across));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(them), Some(contact), false) = (&self.them, self.subject.person, self.saving) {
            let (session, person) = (Account::session(cx), them.id);
            let call = online(cx, async move { session.contact_is_person(contact, person).await });
            return self.close_after(call, window, cx);
        }
        let Some(Chosen { source, picture, cut, .. }) = self.chosen.as_ref().filter(|_| !self.saving) else { return };
        let (session, take) = (Account::session(cx), self.subject.take.clone());
        let (source, mut picture, cut) = (source.clone(), picture.clone(), *cut);
        let jpeg = online(cx, async move {
            // Somebody small in a photo needs all the pixels there are.
            let is_coarse = (cut.of(picture.width(), picture.height()).2 as f32) < KEPT;
            if let (Source::Hub(photo), true) = (source, is_coarse)
                && let Some(original) = original(&session, photo).await
            {
                picture = Arc::new(original);
            }
            let jpeg = tokio::task::spawn_blocking(move || out_of(cut, &picture)).await;
            Ok::<_, Error>(jpeg.expect("cutting a picture does not panic").map_err(io::Error::other)?)
        });
        let call = cx.spawn(async move |_, cx| {
            let jpeg = jpeg.await?;
            cx.update(|cx| take(jpeg, cx)).await
        });
        self.close_after(call, window, cx);
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(remove) = self.subject.remove.clone() {
            let call = remove(cx);
            self.close_after(call, window, cx);
        }
    }

    fn close_after(&mut self, call: Task<Result<(), Error>>, window: &mut Window, cx: &mut Context<Self>) {
        self.saving = true;
        self.trouble = None;
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(()) => close_dialog(window, cx),
                Err(error) => {
                    this.saving = false;
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
        cx.notify();
    }

    /// The picture with the frame on it.
    fn stage(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.card_radius;
        let stage = div()
            .id("stage")
            .relative()
            .flex_none()
            .size(STAGE)
            .rounded(radius)
            .drag_over::<ExternalPaths>({
                let glow = c.selected;
                move |this, _, _, _| this.bg(glow)
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(path) = paths.paths().first() {
                    this.open(Source::Computer(path.clone()), window, cx);
                }
            }));
        let busy = self.opening.as_ref().map(|_| {
            let ring = progress_ring_on("opening", px(30.), white());
            div().absolute().inset_0().flex().items_center().justify_center().child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(54.))
                    .rounded_full()
                    .bg(black().opacity(0.5))
                    .child(ring),
            )
        });
        let Some(chosen) = &self.chosen else {
            let (now, words) = match &self.them {
                Some(Elsewhere { id, name, home }) => {
                    let avatar = Avatar::new(name.clone()).of(*id).size(px(168.));
                    (avatar.into_any_element(), format!("The picture of {name} in {home}, also when it changes there"))
                }
                None => ((self.subject.now)(px(168.), cx), "Choose a photo, or drop one here".to_owned()),
            };
            return stage
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(18.))
                .border_1()
                .border_dashed()
                .border_color(c.text_secondary.opacity(0.35))
                .child(now)
                .child(div().px(px(16.)).text_center().text_caption(&style).child(words))
                .children(busy)
                .into_any_element();
        };
        let share = if cx.reduce_motion() { 1. } else { (chosen.since.elapsed().as_secs_f32() / 0.18).min(1.) };
        if share < 1. {
            window.request_animation_frame();
        }
        let cut = chosen.cut;
        let around = move |stage: Bounds<Pixels>, _: Size<DevicePixels>| place(cut.whole(), stage);
        let behind = move |stage: Bounds<Pixels>, _: Size<DevicePixels>| place(cut, frame(stage));
        let inside = move |frame: Bounds<Pixels>, _: Size<DevicePixels>| place(cut, frame);
        let round = (STAGE - RIM * 2.) * self.subject.round;
        let this = cx.entity();
        let follow = canvas(
            {
                let this = this.clone();
                move |bounds, _, cx| this.update(cx, |this, _| this.stage = bounds)
            },
            move |_, (), window, _| {
                // Also when the pointer leaves the stage with the picture.
                let moves = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                    moves.update(cx, |this, cx| {
                        let Some((from, cut)) = this.held else { return };
                        if !event.dragging() {
                            this.held = None;
                            return;
                        }
                        let by = event.position - from;
                        this.change(window, cx, |_, across| cut.moved((by.x.as_f32(), by.y.as_f32()), across));
                    });
                });
                let lets_go = this.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                    lets_go.update(cx, |this, cx| {
                        if this.held.take().is_some() {
                            cx.notify();
                        }
                    });
                });
            },
        );
        stage
            .role(Role::Image)
            .aria_label("Move with the arrow keys. Zoom with plus and minus.")
            .tab_index(0)
            .bg(black().opacity(0.85))
            .cursor(if self.held.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.held = this.chosen.as_ref().map(|chosen| (event.position, chosen.cut));
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(Self::on_wheel))
            .on_key_down(cx.listener(Self::on_key))
            .child(framed(chosen.haze.clone(), radius, around).opacity(share))
            .child(framed(chosen.shown.clone(), radius, behind).opacity(share))
            .child(div().absolute().inset_0().rounded(radius).bg(black().opacity(0.58)))
            .child(
                div()
                    .absolute()
                    .inset(RIM)
                    .child(framed(chosen.shown.clone(), round, inside).opacity(share))
                    .child(div().absolute().inset_0().rounded(round).border_2().border_color(white().opacity(0.92))),
            )
            .child(follow.absolute().inset_0())
            .children(busy)
            .into_any_element()
    }

    /// What there is to pick from.
    fn offer(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = px(10.);
        let tile = |id: ElementId, label: SharedString| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .relative()
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .size(SMALL)
                .rounded(radius)
                .bg(c.control)
                .hover(|this| this.bg(c.control_hover))
        };
        let ring = || div().absolute().inset(px(-3.)).rounded(radius + px(3.)).border_2().border_color(c.accent);
        let from_here = tile("computer".into(), "Choose file".into())
            .on_click(cx.listener(|this, _, window, cx| this.ask_for_file(window, cx)))
            .child(Icon::Laptop.size(px(22.)))
            .child(div().text_caption(&style).child("From a file"));
        let find = self.subject.contact.clone().map(|name| {
            tile("online".into(), "Ask your assistant to find a picture online".into())
                .on_click(move |_, window, cx| {
                    close_dialog(window, cx);
                    hub_elements_ui::ask(format!("Find a profile picture for my contact {name}"), cx);
                })
                .child(Icon::Globe.size(px(22.)))
                .child(div().text_caption(&style).child("Find online"))
        });
        let elsewhere = self.elsewhere.ready().map(Vec::as_slice).unwrap_or_default();
        let name = self.subject.contact.clone().unwrap_or_default();
        let (likely, others): (Vec<&Elsewhere>, Vec<&Elsewhere>) =
            elsewhere.iter().partition(|them| them.is_called(&name));
        let mut tile_of = |them: &Elsewhere| {
            let is_current = self.them.as_ref().is_some_and(|picked| picked.id == them.id);
            let picked = them.clone();
            let called = format!("{} in {}", them.name, them.home);
            tile(them.id.into(), called.into())
                .on_click(cx.listener(move |this, _, window, cx| this.pick(picked.clone(), window, cx)))
                .child(Avatar::new(them.name.clone()).of(them.id).size(px(46.)))
                .child(div().max_w_full().px(px(4.)).text_caption(&style).truncate().child(them.name.clone()))
                .when(is_current, |this| this.child(ring()))
        };
        let likely: Vec<_> = likely.into_iter().map(&mut tile_of).collect();
        let others: Vec<_> = others.into_iter().map(&mut tile_of).collect();
        let photos = self.photos.ready().map(Vec::as_slice).unwrap_or_default();
        let current = self.opening.as_ref().or(self.chosen.as_ref().map(|chosen| &chosen.source));
        let tiles: Vec<AnyElement> = photos
            .iter()
            .map(|it| {
                let source = Source::Hub(it.id);
                let is_current = current == Some(&source);
                div()
                    .id(it.id)
                    .role(Role::Button)
                    .aria_label(format!("Photo of {}", words::ago(it.taken_at)))
                    .relative()
                    .flex_none()
                    .size(SMALL)
                    .rounded(radius)
                    .hover(|this| this.opacity(0.88))
                    .on_click(cx.listener(move |this, _, window, cx| this.open(source.clone(), window, cx)))
                    .child(photo(it, false, radius, &self.pictures, window, cx))
                    .when(is_current, |this| this.child(ring()))
                    .into_any_element()
            })
            .collect();
        let nothing = (self.photos.ready().is_some() && photos.is_empty())
            .then(|| div().w_full().pt(px(8.)).text_caption(&style).child("Photos you upload will show up here."));
        div()
            .id("photos")
            .flex()
            .flex_wrap()
            .content_start()
            .gap(px(10.))
            .p(px(4.))
            .m(px(-4.))
            .h(STAGE + px(44.))
            .flex_1()
            .scrolls()
            .child(from_here)
            .children(find)
            .children(likely)
            .children(tiles)
            .children(others)
            .children(nothing)
            .into_any_element()
    }
}

impl Render for Choosing {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stage = self.stage(window, cx);
        let offer = self.offer(window, cx);
        let zoom = self.chosen.is_some().then(|| {
            Slider::new(&self.zoom)
                .bg(cx.style().colors.accent)
                .text_color(white())
                .disabled(self.saving)
                .accessibility_label("Zoom")
        });
        let save = Button::new("save", self.subject.done)
            .primary()
            .busy(self.saving)
            .disabled(self.chosen.is_none() && self.them.is_none() || self.opening.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let has_picture = self.subject.person.is_some_and(|person| Faces::knows(person, cx));
        let can_remove = self.subject.remove.is_some() && self.chosen.is_none() && self.them.is_none();
        let remove = (has_picture && can_remove).then(|| {
            Button::new("remove", "Remove picture")
                .disabled(self.saving)
                .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx)))
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                smooth("trouble")
                    .in_gap(px(14.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(20.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .gap(px(14.))
                            .child(stage)
                            .child(div().h(px(30.)).px(px(12.)).flex().items_center().children(zoom)),
                    )
                    .child(offer),
            )
            .child(dialog_buttons(save, cancel, remove, cx))
    }
}

/// Where the frame is on the stage.
fn frame(stage: Bounds<Pixels>) -> Bounds<Pixels> {
    // Before the stage was drawn for the first time.
    let across = if stage.size.width > px(0.) { stage.size.width } else { STAGE };
    Bounds::new(stage.origin + point(RIM, RIM), size(across - RIM * 2., across - RIM * 2.))
}

/// Where the whole picture lies when the frame is `frame`.
fn place(cut: Cut, frame: Bounds<Pixels>) -> Bounds<Pixels> {
    let (width, height) = cut.spread(frame.size.width.as_f32());
    let origin = frame.center() - point(px(cut.middle.0 * width), px(cut.middle.1 * height));
    Bounds::new(origin, size(px(width), px(height)))
}

/// Cuts it out, as a JPEG that is no larger than needed.
fn out_of(cut: Cut, picture: &DynamicImage) -> Result<Vec<u8>, image::ImageError> {
    let (left, top, side) = cut.of(picture.width(), picture.height());
    let part = picture.crop_imm(left, top, side, side);
    let part =
        if side as f32 > KEPT { part.resize_exact(KEPT as u32, KEPT as u32, FilterType::Lanczos3) } else { part };
    // What was see-through becomes white, and not black.
    let mut flat = part.to_rgba8();
    for pixel in flat.pixels_mut() {
        let share = u32::from(pixel[3]);
        for channel in 0..3 {
            pixel[channel] = ((u32::from(pixel[channel]) * share + 255 * (255 - share)) / 255) as u8;
        }
    }
    let mut jpeg = Vec::new();
    DynamicImage::from(flat).to_rgb8().write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, 94))?;
    Ok(jpeg)
}

async fn read(file: PathBuf) -> Result<Vec<u8>, Option<Error>> {
    let read = move || {
        if fs::metadata(&file)?.len() > hub_media::MAX_PICTURE {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        fs::read(file)
    };
    tokio::task::spawn_blocking(read).await.expect("reading a file does not panic").map_err(|_| None)
}

/// Where this person is in a photo, or the only one who is in it. A photo of something else starts whole.
async fn face_of(session: &Session, photo: Uuid, person: Option<Uuid>) -> Option<Face> {
    let person = person?;
    let (tags, faces) = tokio::join!(session.tags(photo), session.faces(photo));
    let theirs = tags.ok()?.into_iter().find(|tag| tag.tag.who.id() == person);
    theirs.and_then(|tag| tag.tag.face).or_else(|| match faces.unwrap_or_default().as_slice() {
        [only] => Some(*only),
        _ => None,
    })
}

/// The photo with all its pixels.
async fn original(session: &Session, photo: Uuid) -> Option<DynamicImage> {
    let file = session.file(photo).await.ok()?;
    if file.kind != FileKind::Photo || file.size > hub_media::MAX_PICTURE {
        return None;
    }
    let content = session.content(photo, 0..file.size).await.ok()?;
    tokio::task::spawn_blocking(move || hub_media::open(&content).ok()).await.ok()?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_see_through_becomes_white() {
        let clear = DynamicImage::from(image::RgbaImage::new(800, 600));
        let jpeg = out_of(Cut::start(800, 600, None), &clear).unwrap();
        let cut = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((cut.width(), cut.height()), (512, 512));
        assert!(cut.to_rgb8().pixels().all(|pixel| pixel.0.iter().all(|c| *c > 250)));
    }
}
