//! The photo of the day, as a widget and as the background.

use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, Corners, Entity, Pixels, SharedString, Size, Task, Window,
    black, canvas, div, linear_color_stop, linear_gradient, point, px, white,
};
use hub_app::{
    Account, HomeBackground, Loaded, can_undo, did_not_work, failure, gone, keep, on_change, online, show,
};
use hub_client::{
    Session,
    protocol::{HomePhoto, HomePhotos, HomeReason, PreviewSize, WallPhoto, background::Background},
};
use hub_ui::{ActiveStyle, BackdropPhoto, Button, Icon, Kind, Picked, StyledText, TILE_RADIUS, menu};
use jiff::{ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{
    pictures::{PictureEvent, Pictures},
    viewer::Viewer,
};

/// One photo at a time, of those that the hub finds best for whoever is signed in. Every day it is another one, unless they
/// keep one.
pub struct PhotoOfTheDay {
    /// Whether it is the [background](HomeBackground). Then there is none while that is a scene. Otherwise it is a picture
    /// among other things, and they keep another one there.
    is_behind: bool,
    /// Asks the hub for the photos again.
    ask: Rc<dyn Fn(&mut Context<Self>)>,
    home: Loaded<HomePhotos>,
    pictures: Entity<Pictures>,
    chosen: Option<HomePhoto>,
    /// What it was chosen for. It stays until that is something else.
    turn: Option<(Option<Uuid>, Date)>,
    /// How far down the list it is.
    at: usize,
    /// The one that somebody took away last, and whether the list came without it since.
    away: Option<(Uuid, bool)>,
    day: Date,
    _hours: Task<()>,
}

/// What there is to do with it.
#[derive(Clone, Copy)]
enum Deed {
    Open,
    Another,
    Never,
    Keep(Option<Uuid>),
}

/// As wide as the large preview of a photo that is wider than high.
const LARGE: f32 = 1600.;

/// Whether there is a sharper preview than the large one.
fn has_more(photo: &WallPhoto) -> bool {
    photo.width.max(photo.height).is_some_and(|side| side as f32 > LARGE)
}

impl PhotoOfTheDay {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::of(false, cx)
    }

    /// The one that is the background, which is the same wherever that shows.
    pub fn background(cx: &mut App) -> Entity<Self> {
        struct Shared(Entity<PhotoOfTheDay>);
        keep(cx, |cx| Shared(cx.new(|cx| Self::of(true, cx)))).read(cx).0.clone()
    }

    fn of(is_behind: bool, cx: &mut Context<Self>) -> Self {
        let kept = Rc::new(Cell::new(None));
        let wants = kept.clone();
        let fetch = Loaded::fetcher(
            |this: &mut Self| &mut this.home,
            move |session: Session| {
                let kept = wants.get();
                async move { if is_behind { session.photos_of_the_day(kept).await } else { session.home_photos().await } }
            },
        );
        let ask: Rc<dyn Fn(&mut Context<Self>)> = Rc::new(move |cx| {
            match HomeBackground::mine(cx).filter(|_| is_behind) {
                // Nobody sees any.
                Some(Background::Scene(_)) => return,
                Some(Background::Photo(photo)) => kept.set(Some(photo)),
                Some(Background::PhotoOfTheDay) | None => kept.set(None),
            }
            fetch(cx);
        });
        ask(cx);
        on_change(cx, &["home_photos", "files"], |this, cx| this.ask.clone()(cx));
        if is_behind {
            cx.observe_global::<HomeBackground>(|this, cx| {
                // What was there stays until the new one has arrived.
                if !this.is_right(cx) {
                    this.home = Loaded::Loading;
                    this.ask.clone()(cx);
                    cx.notify();
                }
            })
            .detach();
        }
        let pictures = Pictures::of(cx);
        cx.subscribe(&pictures, |this, _, event, cx| {
            if let PictureEvent::Changed(id) = event
                && this.chosen.as_ref().is_some_and(|chosen| chosen.photo.id == *id)
            {
                cx.notify();
            }
        })
        .detach();
        // Whenever the list arrives. Choosing the same one again changes nothing.
        cx.observe_self(|this, cx| this.choose(cx)).detach();
        let hours = cx.spawn(async move |this, cx| {
            loop {
                let past = ZonedDateTime::now().minute() as u64 * 60 + ZonedDateTime::now().second() as u64;
                cx.background_executor().timer(Duration::from_secs(3601_u64.saturating_sub(past).max(1))).await;
                if this.update(cx, Self::an_hour_later).is_err() {
                    break;
                }
            }
        });
        Self {
            is_behind,
            ask,
            home: Loaded::Loading,
            pictures,
            chosen: None,
            turn: None,
            at: 0,
            away: None,
            day: ZonedDateTime::now().date(),
            _hours: hours,
        }
    }

    fn an_hour_later(&mut self, cx: &mut Context<Self>) {
        let today = ZonedDateTime::now().date();
        if std::mem::replace(&mut self.day, today) != today {
            // Another day has other memories.
            self.ask.clone()(cx);
        }
        cx.notify();
    }

    /// Whether the photos are those for the background that this person has now.
    fn is_right(&self, cx: &App) -> bool {
        let kept = self.home.ready().map(|home| home.kept);
        match HomeBackground::mine(cx).filter(|_| self.is_behind) {
            Some(Background::Photo(photo)) => kept == Some(Some(photo)),
            Some(Background::PhotoOfTheDay) => kept == Some(None),
            Some(Background::Scene(_)) | None => true,
        }
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        if !self.is_right(cx) {
            return;
        }
        let Some(home) = self.home.ready() else { return };
        let turn = Some((home.kept, self.day));
        if let Some((id, is_gone)) = self.away {
            match home.photos.iter().position(|photo| photo.photo.id == id) {
                None => self.away = Some((id, true)),
                // Whoever takes that back wants to see it again.
                Some(at) if is_gone => {
                    (self.away, self.turn, self.at) = (None, turn, at);
                    return self.show(cx);
                }
                Some(_) => {}
            }
        }
        if self.turn != turn {
            (self.turn, self.at) = (turn, 0);
        } else if self.chosen.as_ref().is_some_and(|is| home.photos.iter().any(|photo| photo.photo.id == is.photo.id)) {
            // As long as it is there, it stays, whatever else arrives.
            return;
        }
        self.show(cx);
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        let photos = self.home.ready().map(|home| home.photos.as_slice()).unwrap_or_default();
        let next = (!photos.is_empty()).then(|| photos[self.at % photos.len()].clone());
        if next != self.chosen {
            self.chosen = next;
            cx.notify();
        }
    }

    /// The picture at its best, as soon as that is there.
    pub fn sharp(&self, cx: &mut App) -> Option<BackdropPhoto> {
        let HomePhoto { photo, faces, .. } = self.chosen.as_ref()?;
        let best = if has_more(photo) { PreviewSize::Screen } else { PreviewSize::Large };
        let picture = self.pictures.aside(cx, |pictures, cx| pictures.get(photo.id, best, cx))?.image;
        Some(BackdropPhoto { photo: photo.id, picture, people: *faces })
    }

    /// The picture, as good as it is there by now, for a window that is this many pixels wide.
    pub fn scene(&self, pixels: f32, cx: &mut App) -> Option<BackdropPhoto> {
        let HomePhoto { photo, faces, .. } = self.chosen.as_ref()?;
        let has_more = has_more(photo);
        let picture = self.pictures.aside(cx, |pictures, cx| {
            let large = pictures.get(photo.id, PreviewSize::Large, cx);
            // It takes a moment longer, so it only follows.
            let sharp = match large.is_some() && has_more && pixels > LARGE {
                true => pictures.get(photo.id, PreviewSize::Screen, cx),
                false => None,
            };
            let picture = sharp.or(large).map(|picture| picture.image);
            picture.or_else(|| pictures.glimpse(photo.id, photo.glimpse.as_ref()?.as_ref()))
        });
        Some(BackdropPhoto { photo: photo.id, picture: picture?, people: *faces })
    }

    /// When it was taken, seen from today.
    pub fn words(&self) -> Option<SharedString> {
        let chosen = self.chosen.as_ref()?;
        let taken = chosen.photo.taken_at.to_zoned_datetime(TimeZone::system()).date();
        Some(match chosen.reason {
            Some(HomeReason::YearsAgo(1)) => "1 year ago".into(),
            Some(HomeReason::YearsAgo(years)) => format!("{years} years ago").into(),
            _ if taken == self.day => "Today".into(),
            _ => taken.strftime("%B %Y").to_string().into(),
        })
    }

    /// Opens it in a window of its own.
    fn open_apart(&self, cx: &mut App) {
        let Some(chosen) = &self.chosen else { return };
        if let Some(thing) = Viewer::apart(Arc::new(vec![chosen.photo.clone()]), 0) {
            show(thing, cx);
        }
    }

    /// Whether there is none, which is not known at first.
    pub fn is_empty(&self) -> bool {
        self.home.ready().is_some_and(|home| home.photos.is_empty())
    }

    fn another(&mut self, cx: &mut Context<Self>) {
        self.at += 1;
        self.show(cx);
    }

    /// It goes away and never comes back, unless somebody takes that back.
    fn never(&mut self, cx: &mut Context<Self>) {
        let Some(chosen) = &self.chosen else { return };
        let id = chosen.photo.id;
        let session = Account::session(cx);
        let answer = online(cx, async move { session.never_on_home(id, true).await });
        self.away = Some((id, false));
        self.another(cx);
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            cx.update(|cx| match answer {
                Ok(()) => {
                    let back =
                        move |session: Session| async move { session.never_on_home(id, false).await };
                    gone("This photo won't be shown again", back, cx);
                }
                Err(error) => drop(failure(&error, cx)),
            });
        })
        .detach();
    }

    /// Keeps a photo there, or lets the hub choose again.
    fn keep(&mut self, photo: Option<Uuid>, cx: &mut Context<Self>) {
        if self.is_behind {
            return HomeBackground::choose(photo.map_or(Background::PhotoOfTheDay, Background::Photo), cx);
        }
        let Loaded::Ready(home) = &mut self.home else { return };
        let before = std::mem::replace(&mut home.kept, photo);
        // Whoever does not want to keep it any more wants to see another one.
        self.turn = photo.map(|_| (photo, self.day));
        cx.notify();
        let session = Account::session(cx);
        let answer = online(cx, async move { session.keep_on_home(photo).await });
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            cx.update(|cx| match answer {
                Ok(()) => can_undo(move |session| async move { session.keep_on_home(before).await }, cx),
                Err(error) => did_not_work("Couldn't change the photo.", &error, cx),
            });
        })
        .detach();
    }

    /// Everything there is to do with the photo.
    fn deeds(&self) -> Vec<(Picked, Deed)> {
        let (Some(home), Some(chosen)) = (self.home.ready(), &self.chosen) else { return vec![] };
        let mut deeds = vec![(Picked::from("Open photo").icon(Icon::Photos), Deed::Open)];
        if home.kept.is_some() {
            deeds.push((Picked::from("Show other photos").icon(Icon::Refresh), Deed::Keep(None)));
            return deeds;
        }
        if home.photos.len() > 1 {
            deeds.push((Picked::from("Next photo").icon(Icon::Refresh), Deed::Another));
        }
        deeds.push((Picked::from("Keep this photo").icon(Icon::Named("pin")), Deed::Keep(Some(chosen.photo.id))));
        deeds.push((Picked::from("Don't show this photo again").icon(Icon::Close), Deed::Never));
        deeds
    }

    fn act(this: &Entity<Self>, deed: Deed, cx: &mut App) {
        this.update(cx, |photo, cx| match deed {
            Deed::Open => photo.open_apart(cx),
            Deed::Another => photo.another(cx),
            Deed::Never => photo.never(cx),
            Deed::Keep(id) => photo.keep(id, cx),
        });
    }

    /// What there is to do with the photo, behind a button that says when it is from. Without room for that it is only
    /// a button.
    pub fn menu(this: &Entity<Self>, has_room: bool, cx: &App) -> Option<impl IntoElement + use<>> {
        let words = this.read(cx).words()?;
        let trigger = match has_room {
            true => Button::new("home-photo", words).kind(Kind::Subtle).small().opens_menu(),
            false => Button::icon_only("home-photo", Icon::Photos, words),
        };
        let (options, deeds): (Vec<_>, Vec<_>) = this.read(cx).deeds().into_iter().unzip();
        let photo = this.clone();
        Some(menu("home-photo-menu", trigger, Anchor::TopLeft, options, move |index, _, cx| {
            Self::act(&photo, deeds[index], cx);
        }))
    }

    /// The same for a menu that has more in it: what to offer, and what each of it does.
    pub fn offers(this: &Entity<Self>, cx: &App) -> (Vec<Picked>, impl Fn(usize, &mut App) + 'static) {
        let (options, deeds): (Vec<_>, Vec<_>) = this.read(cx).deeds().into_iter().unzip();
        let photo = this.clone();
        (options, move |index: usize, cx: &mut App| Self::act(&photo, deeds[index], cx))
    }

    /// As a tile that is nothing but the picture. A click opens it. None until there is one.
    pub fn framed(this: &Entity<Self>, room: Size<Pixels>, window: &Window, cx: &mut App) -> Option<AnyElement> {
        let pixels = room.width.max(room.height).as_f32() * window.scale_factor();
        let scene = this.update(cx, |photo, cx| photo.scene(pixels, cx))?;
        let (words, day) = (this.read(cx).words(), this.read(cx).anniversary());
        let style = cx.style();
        let open = {
            let photo = this.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| photo.update(cx, |photo, cx| photo.open_apart(cx))
        };
        let shade = linear_gradient(
            180.,
            linear_color_stop(black().opacity(0.), 0.),
            linear_color_stop(black().opacity(0.6), 1.),
        );
        let caption = words.map(|words| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(72.).min(room.height))
                .rounded_b(TILE_RADIUS)
                .bg(shade)
                .flex()
                .flex_col()
                .justify_end()
                .px(px(16.))
                .pb(px(12.))
                .child(div().truncate().text_strong(&style).text_color(white()).child(words))
                .children(
                    day.map(|day| div().truncate().text_caption(&style).text_color(white().opacity(0.82)).child(day)),
                )
        });
        let picture = canvas(|_, _, _| {}, move |bounds, (), window, _| fill(&scene, bounds, TILE_RADIUS, window));
        Some(
            div()
                .id("framed-photo")
                .role(gpui_kit::Role::Button)
                .aria_label("Open photo")
                .relative()
                .size_full()
                .on_click(open)
                .child(picture.absolute().inset_0())
                .children(caption)
                .into_any_element(),
        )
    }

    /// The day it was taken, if it is there because that was years ago.
    fn anniversary(&self) -> Option<SharedString> {
        let chosen = self.chosen.as_ref().filter(|it| matches!(it.reason, Some(HomeReason::YearsAgo(_))))?;
        let taken = chosen.photo.taken_at.to_zoned_datetime(TimeZone::system());
        Some(taken.strftime("%-d %B %Y").to_string().into())
    }
}

/// Paints as much of a photo as there is room for, with the people in it.
fn fill(scene: &BackdropPhoto, bounds: Bounds<Pixels>, radius: Pixels, window: &mut Window) {
    let size = scene.picture.size(0);
    let (wide, high) = ((size.width.0 as f32).max(1.), (size.height.0 as f32).max(1.));
    let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let zoom = (width / wide).max(height / high);
    let (whole, tall) = (wide * zoom, high * zoom);
    let up = (scene.people.unwrap_or(0.42) * tall - height * 0.42).clamp(0., (tall - height).max(0.));
    let origin = bounds.origin - point(px((whole - width) / 2.), px(up));
    let picture = Bounds { origin, size: gpui_kit::size(px(whole), px(tall)) };
    if let Err(error) = window.paint_image(bounds, picture, Corners::all(radius), scene.picture.clone(), 0, false) {
        tracing::warn!(%error, "a photo could not be painted");
    }
}
