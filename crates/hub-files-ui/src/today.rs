//! The photo on Home, as everybody chose it for themselves.

use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, Corners, Entity, Pixels, Point, SharedString, Task, Window,
    black, canvas, div, linear_color_stop, linear_gradient, point, px, white,
};
use hub_app::{Account, Loaded, failure, gone, online, show};
use hub_client::protocol::{Album, HomeChanges, HomeChoice, HomePhoto, HomePhotos, HomeReason, HomeShows, PreviewSize};
use hub_ui::{ActiveStyle, Button, Choice, Icon, Kind, Picked, Scene, StyledText, menu, open_menu};
use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{pictures::Pictures, viewer::Viewer};

/// Fills Home with one photo at a time, of those that the hub finds best for whoever is signed in.
pub struct PhotoOfTheDay {
    home: Loaded<HomePhotos>,
    albums: Loaded<Vec<Album>>,
    pictures: Entity<Pictures>,
    chosen: Option<HomePhoto>,
    /// What it was chosen for. It stays until that is another one.
    turn: Option<(HomeChoice, i64)>,
    /// How far down the list it is.
    at: usize,
    /// The one that somebody took away last, and whether the list came without it since.
    away: Option<(Uuid, bool)>,
    /// When Home opened.
    opened: Timestamp,
    day: Date,
    _hours: Task<()>,
}

/// What there is to do with it.
#[derive(Clone, Copy)]
enum Deed {
    Open,
    Another,
    Never,
    Keep,
    Mix,
    Album,
    Change(HomeChanges),
}

const MIX: &str = "Best photos";
const CHANGES: [(HomeChanges, &str); 3] = [
    (HomeChanges::Daily, "New photo every day"),
    (HomeChanges::Hourly, "New photo every hour"),
    (HomeChanges::EveryTime, "New photo every time you open Home"),
];

impl PhotoOfTheDay {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["home_photos", "files"],
            |this: &mut Self| &mut this.home,
            async |session| session.home_photos().await,
        );
        Loaded::follow(cx, &["files"], |this: &mut Self| &mut this.albums, async |session| session.albums().await);
        let pictures = Pictures::of(cx);
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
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
            home: Loaded::Loading,
            albums: Loaded::Loading,
            pictures,
            chosen: None,
            turn: None,
            at: 0,
            away: None,
            opened: Timestamp::now(),
            day: ZonedDateTime::now().date(),
            _hours: hours,
        }
    }

    fn an_hour_later(&mut self, cx: &mut Context<Self>) {
        let today = ZonedDateTime::now().date();
        if std::mem::replace(&mut self.day, today) != today {
            // Another day has other memories.
            let session = Account::session(cx);
            Loaded::fetch(cx, |this: &mut Self| &mut this.home, async move { session.home_photos().await });
        }
        cx.notify();
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        let Some(home) = self.home.ready() else { return };
        let now = ZonedDateTime::now();
        let hour = now.timestamp().as_second().div_euclid(3600);
        let (turn, first) = match home.choice.changes {
            HomeChanges::Daily => (i64::from(now.date().year()) * 400 + i64::from(now.date().day_of_year()), 0),
            HomeChanges::Hourly => (hour, now.hour() as usize),
            HomeChanges::EveryTime => (0, self.opened.as_second() as usize),
        };
        let turn = Some((home.choice, turn));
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
            (self.turn, self.at) = (turn, first);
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

    /// The picture, as good as it is there by now, for a window that is this many pixels wide.
    pub fn scene(&self, pixels: f32, cx: &mut App) -> Option<Scene> {
        /// As wide as the large preview of a photo that is wider than high.
        const LARGE: f32 = 1600.;
        let HomePhoto { photo, faces, .. } = self.chosen.as_ref()?;
        let has_more = photo.width.max(photo.height).is_some_and(|side| side as f32 > LARGE);
        let picture = self.pictures.update(cx, |pictures, cx| {
            let large = pictures.get(photo.id, PreviewSize::Large, cx);
            // It takes a moment longer, so it only follows.
            let sharp = match large.is_some() && has_more && pixels > LARGE {
                true => pictures.get(photo.id, PreviewSize::Screen, cx),
                false => None,
            };
            let picture = sharp.or(large).map(|picture| picture.image);
            picture.or_else(|| pictures.glimpse(photo.id, photo.glimpse.as_ref()?.as_ref()))
        });
        Some(Scene { photo: photo.id, picture: picture?, people: *faces })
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
        if let Some(thing) = Viewer::apart(Arc::new(vec![chosen.photo.clone()]), 0, Vec::new()) {
            show(thing, cx);
        }
    }

    /// Whether there is none, which is not known at first.
    pub fn is_empty(&self) -> bool {
        self.home.ready().is_some_and(|home| home.photos.is_empty())
    }

    pub fn has_others(&self) -> bool {
        self.home.ready().is_some_and(|home| home.photos.len() > 1)
    }

    pub fn another(&mut self, cx: &mut Context<Self>) {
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
                        move |session: hub_client::Session| async move { session.never_on_home(id, false).await };
                    gone("This photo won't be shown on Home again", back, cx);
                }
                Err(error) => drop(failure(&error, cx)),
            });
        })
        .detach();
    }

    fn choice(&self) -> HomeChoice {
        self.home.ready().map(|home| home.choice).unwrap_or_default()
    }

    fn set(&mut self, choice: HomeChoice, cx: &mut Context<Self>) {
        if let Loaded::Ready(home) = &mut self.home {
            home.choice = choice;
        }
        let session = Account::session(cx);
        let answer = online(cx, async move { session.set_home_photos(&choice).await });
        cx.spawn(async move |_, cx| {
            if let Err(error) = answer.await {
                cx.update(|cx| drop(failure(&error, cx)));
            }
        })
        .detach();
        cx.notify();
    }

    fn albums(&self) -> Vec<Album> {
        self.albums
            .ready()
            .into_iter()
            .flatten()
            .filter(|album| album.count > 0 && album.home.is_none())
            .cloned()
            .collect()
    }

    /// Everything there is to do with the photo.
    fn deeds(&self) -> Vec<(Picked, Deed)> {
        let choice = self.choice();
        let stays = matches!(choice.shows, HomeShows::Photo(_));
        let mut deeds = Vec::new();
        if self.chosen.is_some() {
            deeds.push((Picked::from("Open photo").icon(Icon::Photos), Deed::Open));
            if self.has_others() {
                deeds.push((Picked::from("Next photo").icon(Icon::Refresh), Deed::Another));
            }
            if !stays {
                deeds.push((Picked::from("Always show this photo").icon(Icon::Named("pin")), Deed::Keep));
                deeds.push((Picked::from("Don't show this photo again").icon(Icon::Close), Deed::Never));
            }
        }
        deeds.push((Picked::from(MIX).chosen(choice.shows == HomeShows::Mix).divided(), Deed::Mix));
        let albums = self.albums();
        if !albums.is_empty() {
            let from = albums.iter().find(|album| choice.shows == HomeShows::Album(album.id));
            let words = from.map_or("Choose album…".to_owned(), |album| format!("From “{}”", album.name));
            deeds.push((Picked::from(words).chosen(from.is_some()), Deed::Album));
        }
        if !stays {
            for (index, (changes, words)) in CHANGES.into_iter().enumerate() {
                let option = Picked::from(words).chosen(choice.changes == changes);
                deeds.push((if index == 0 { option.divided() } else { option }, Deed::Change(changes)));
            }
        }
        deeds
    }

    fn act(this: &Entity<Self>, deed: Deed, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
        if let Deed::Album = deed {
            return Self::ask_album(this, at, window, cx);
        }
        this.update(cx, |photo, cx| {
            let now = photo.choice();
            let id = photo.chosen.as_ref().map(|chosen| chosen.photo.id);
            match (deed, id) {
                (Deed::Open, _) => photo.open_apart(cx),
                (Deed::Another, _) => photo.another(cx),
                (Deed::Never, _) => photo.never(cx),
                (Deed::Keep, Some(id)) => photo.set(HomeChoice { shows: HomeShows::Photo(id), ..now }, cx),
                (Deed::Mix, _) => photo.set(HomeChoice { shows: HomeShows::Mix, ..now }, cx),
                (Deed::Change(changes), _) => photo.set(HomeChoice { changes, ..now }, cx),
                (Deed::Keep, None) | (Deed::Album, _) => {}
            }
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
        Some(menu("home-photo-menu", trigger, Anchor::TopLeft, options, move |index, window, cx| {
            Self::act(&photo, deeds[index], window.mouse_position(), window, cx);
        }))
    }

    /// The same for a menu that has more in it: what to offer, and what each of it does. Takes where the menu is.
    pub fn offers(this: &Entity<Self>, cx: &App) -> (Vec<Picked>, impl Fn(usize, Point<Pixels>, &mut Window, &mut App) + 'static) {
        let (options, deeds): (Vec<_>, Vec<_>) = this.read(cx).deeds().into_iter().unzip();
        let photo = this.clone();
        let act = move |index: usize, at, window: &mut Window, cx: &mut App| Self::act(&photo, deeds[index], at, window, cx);
        (options, act)
    }

    /// As a picture on the page, `width` wide. A click opens it. None until there is one.
    pub fn framed(this: &Entity<Self>, width: Pixels, window: &Window, cx: &mut App) -> Option<AnyElement> {
        /// No photo is higher than this, however wide it is.
        const HIGHEST: Pixels = px(340.);
        let pixels = width.as_f32() * window.scale_factor();
        let scene = this.update(cx, |photo, cx| photo.scene(pixels, cx))?;
        let words = this.read(cx).words();
        let style = cx.style();
        let radius = style.metrics.card_radius;
        let height = (width / 1.5).min(HIGHEST).round();
        let open = {
            let photo = this.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| photo.update(cx, |photo, cx| photo.open_apart(cx))
        };
        let shade = linear_gradient(
            180.,
            linear_color_stop(black().opacity(0.), 0.),
            linear_color_stop(black().opacity(0.55), 1.),
        );
        let caption = words.map(|words| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(64.))
                .rounded_b(radius)
                .bg(shade)
                .flex()
                .items_end()
                .px(px(14.))
                .pb(px(10.))
                .text_body(&style)
                .text_color(white())
                .child(words)
        });
        let picture = canvas(|_, _, _| {}, move |bounds, (), window, _| fill(&scene, bounds, radius, window));
        Some(
            div()
                .id("framed-photo")
                .role(gpui_kit::Role::Button)
                .aria_label("Open photo")
                .relative()
                .w(width)
                .h(height)
                .on_click(open)
                .child(picture.absolute().inset_0())
                .children(caption)
                .into_any_element(),
        )
    }

    fn ask_album(this: &Entity<Self>, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let (choice, albums) = (this.read(cx).choice(), this.read(cx).albums());
        let options = albums
            .iter()
            .map(|album| {
                let count = if album.count == 1 { "1 photo".into() } else { format!("{} photos", album.count) };
                let chosen = choice.shows == HomeShows::Album(album.id);
                Picked::from(album.name.clone()).icon(Icon::Album).keys(count).chosen(chosen)
            })
            .collect();
        let photo = this.clone();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let shows = HomeShows::Album(albums[index].id);
            photo.update(cx, |photo, cx| photo.set(HomeChoice { shows, ..photo.choice() }, cx));
        };
        open_menu(at, options, pick, window, cx);
    }

    /// The same choices for the settings: what it shows, and how often that changes.
    pub fn choices(this: &Entity<Self>, cx: &App) -> Vec<gpui_kit::AnyElement> {
        let known = this.read(cx);
        let choice = known.choice();
        let mut shows = vec![(HomeShows::Mix, Picked::from(MIX))];
        shows.extend(known.albums().into_iter().enumerate().map(|(index, album)| {
            let option = Picked::from(album.name).icon(Icon::Album);
            (HomeShows::Album(album.id), if index == 0 { option.divided() } else { option })
        }));
        if let HomeShows::Photo(_) = choice.shows {
            shows.push((choice.shows, Picked::from("1 selected photo").icon(Icon::Named("pin")).divided()));
        }
        let selected = shows.iter().position(|(shows, _)| *shows == choice.shows);
        let (shows, options): (Vec<_>, Vec<_>) = shows.into_iter().unzip();
        let photo = this.clone();
        let mut choices = vec![
            Choice::new("home-shows", options, selected)
                .width(px(250.))
                .on_pick(move |index, _, cx| {
                    let shows = shows[index];
                    photo.update(cx, |photo, cx| photo.set(HomeChoice { shows, ..photo.choice() }, cx));
                })
                .into_any_element(),
        ];
        if !matches!(choice.shows, HomeShows::Photo(_)) {
            let options = CHANGES.iter().map(|(_, words)| Picked::from(*words)).collect();
            let selected = CHANGES.iter().position(|(changes, _)| *changes == choice.changes);
            let photo = this.clone();
            choices.push(
                Choice::new("home-changes", options, selected)
                    .width(px(250.))
                    .on_pick(move |index, _, cx| {
                        let changes = CHANGES[index].0;
                        photo.update(cx, |photo, cx| photo.set(HomeChoice { changes, ..photo.choice() }, cx));
                    })
                    .into_any_element(),
            );
        }
        choices
    }
}

/// Paints as much of a photo as there is room for, with the people in it.
fn fill(scene: &Scene, bounds: Bounds<Pixels>, radius: Pixels, window: &mut Window) {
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
