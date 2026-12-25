//! What was photographed on a day: in the month, and above the hours in the week and the day.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, FontWeight, Role, SharedString, Window, black, div, linear_color_stop, linear_gradient, px,
    transparent_black, white,
};
use hub_app::{Account, failure, online, words::length};
use hub_client::protocol::{
    WallPhoto,
    calendar::{AgendaRequest, Look, Occurrence},
};
use hub_files_ui::{Fill, arrange, show_photos};
use hub_ui::{ActiveStyle, Icon, Style, StyledText};
use jiff::civil::Date;
use uuid::Uuid;

use crate::{layout, page::CalendarPage, words};

const RADIUS: f32 = 6.;
const GAP: f32 = 4.;
/// Lower than this, photos could not be told from each other.
pub const LEAST: f32 = 24.;
/// The small previews are this long.
const SMALL: f32 = 560.;

/// The photos of one day, from all calendars with photos that are shown.
pub struct DayPhotos {
    /// The best ones first.
    pub best: Vec<WallPhoto>,
    pub count: u32,
}

impl DayPhotos {
    fn words(&self, day: Date) -> SharedString {
        let day = day.strftime("%-d %B %Y");
        let many = if self.count == 1 { "1 photo".into() } else { format!("{} photos", self.count) };
        format!("{many}, {day}").into()
    }
}

fn of<'a>(occurrence: &'a Occurrence, page: &CalendarPage, day: Date) -> Option<(&'a Vec<WallPhoto>, u32)> {
    let Look::Photos { photos, count } = &occurrence.look else { return None };
    (layout::days(occurrence, &page.zone).0 == day).then_some((photos, *count))
}

impl CalendarPage {
    pub fn photos(&self, day: Date) -> Option<DayPhotos> {
        let mut found: Vec<_> = self.occurrences.iter().filter_map(|it| Some((it, of(it, self, day)?))).collect();
        if found.is_empty() {
            return None;
        }
        let shown = self.shown();
        found.retain(|(it, _)| shown.contains(&it.calendar));
        // An album and all photos can have the same ones. Whoever has more has most likely all of them.
        let count = found.iter().map(|(_, (_, count))| *count).max()?;
        let mut best: Vec<WallPhoto> = Vec::new();
        for (_, (photos, _)) in found {
            for photo in photos {
                if best.iter().all(|known| known.id != photo.id) {
                    best.push(photo.clone());
                }
            }
        }
        (!best.is_empty()).then_some(DayPhotos { count: count.max(best.len() as u32), best })
    }

    /// Opens all photos of a day, in the order they were taken.
    pub fn open_photos(&mut self, day: Date, first: Uuid, cx: &mut Context<Self>) {
        let shown = self.shown();
        let calendars = self.occurrences.iter().filter(|it| of(it, self, day).is_some()).map(|it| it.calendar);
        let calendars: Vec<Uuid> = calendars.filter(|calendar| shown.contains(calendar)).collect();
        let request =
            AgendaRequest { from: day, to: words::days_after(day, 1), time_zone: hub_client::time_zone(), calendars };
        let session = Account::session(cx);
        let call = online(cx, async move { session.agenda(&request).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| match answer {
                Ok(agenda) => {
                    let mut photos: Vec<WallPhoto> = Vec::new();
                    for occurrence in agenda.occurrences {
                        if let Look::Photos { photos: found, .. } = occurrence.look {
                            photos.extend(found);
                        }
                    }
                    photos.sort_by_key(|photo| (photo.taken_at, photo.id));
                    photos.dedup_by_key(|photo| photo.id);
                    show_photos(photos, first, this.people.to_vec(), cx);
                }
                Err(error) => {
                    this.not_moved = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }
}

/// How wide a photo is compared to its height.
fn shape(photo: &WallPhoto) -> f32 {
    match (photo.width, photo.height) {
        (Some(width), Some(height)) if height > 0 => width as f32 / height as f32,
        _ => 1.,
    }
}

/// Something small on a photo that can be read on any of them.
fn sign(icon: Icon, words: String, style: &Style) -> gpui_kit::Div {
    div()
        .absolute()
        .bottom(px(5.))
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .h(px(18.))
        .rounded_full()
        .bg(black().opacity(0.55))
        .text_color(white())
        .text_fine(style)
        .font_weight(FontWeight::MEDIUM)
        .child(icon.size(px(11.)).plain().text_color(white()))
        .child(words)
}

/// A photo of a day, which opens all of them. It needs a size and a place.
fn one(
    page: &CalendarPage,
    day: Date,
    photo: &WallPhoto,
    (width, height): (f32, f32),
    words: SharedString,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let id = photo.id;
    let is_large = width.max(height) * window.scale_factor() > SMALL;
    let seconds = photo.seconds.filter(|_| photo.video && width > 84. && height > 44.);
    div()
        .id(SharedString::from(format!("photo-{day}-{id}")))
        .role(Role::Button)
        .aria_label(words)
        .w(px(width))
        .h(px(height))
        .rounded(px(RADIUS))
        .overflow_hidden()
        .hover(|this| this.opacity(0.92))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.open_photos(day, id, cx);
        }))
        .child(page.shelf.photo(photo, is_large, px(RADIUS), window, cx))
        .children(seconds.map(|seconds| sign(Icon::Play, length(seconds), &cx.style()).left(px(5.))))
}

/// The best photos of a day, filling a frame together. How many there are in all shows up under the pointer.
pub fn collage(
    page: &CalendarPage,
    day: Date,
    photos: &DayPhotos,
    (width, height): (f32, f32),
    fill: Fill,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> gpui_kit::Div {
    const PHOTOS: &str = "photos";
    let shapes: Vec<f32> = photos.best.iter().map(shape).collect();
    let tiles = arrange(&shapes, width, height, fill);
    let end = tiles.iter().map(|tile| tile.left + tile.width).fold(0., f32::max);
    let is_all = tiles.len() >= photos.count as usize;
    let words = photos.words(day);
    let tiles = tiles.into_iter().map(|tile| {
        let photo = &photos.best[tile.index];
        let size = (tile.width, tile.height);
        one(page, day, photo, size, words.clone(), window, cx).absolute().left(px(tile.left)).top(px(tile.top))
    });
    let tiles: Vec<_> = tiles.collect();
    let count = sign(Icon::Photos, photos.count.to_string(), &cx.style()).right(px(5.));
    div()
        .group(PHOTOS)
        .w(px(end))
        .h(px(height))
        .children(tiles)
        .when(!is_all, |this| this.child(count.invisible().group_hover(PHOTOS, |this| this.visible())))
}

/// The best photo of a day as a small square beside the date, where the day is full of other things.
pub fn beside(
    page: &CalendarPage,
    day: Date,
    photos: &DayPhotos,
    left: f32,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let words = photos.words(day);
    let tip = words.clone();
    one(page, day, &photos.best[0], (22., 22.), words, window, cx)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .absolute()
        .top(px(5.))
        .left(px(left))
        .into_any_element()
}

/// The best photos of a day, filling a day of this size with nothing else in it.
pub fn behind(
    page: &CalendarPage,
    day: Date,
    photos: &DayPhotos,
    (width, height): (f32, f32),
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    const EDGE: f32 = 3.;
    let dark =
        linear_gradient(180., linear_color_stop(black().opacity(0.5), 0.), linear_color_stop(transparent_black(), 1.));
    collage(page, day, photos, (width - 2. * EDGE, height - 2. * EDGE), Fill::All, window, cx)
        .absolute()
        .top(px(EDGE))
        .left(px(EDGE))
        // The date is on it, in white.
        .child(div().absolute().top_0().left_0().right_0().h(px(44.)).rounded_t(px(RADIUS)).bg(dark))
        .into_any_element()
}

/// The best photos of each of these days, side by side. None if there is none at all.
pub fn row(
    page: &CalendarPage,
    days: &[Date],
    width: f32,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> Option<AnyElement> {
    const EDGE: f32 = 3.;
    let height = share(page, 0.12, 72., 170.);
    let photos: Vec<_> = days.iter().map(|day| (*day, page.photos(*day))).collect();
    if photos.iter().all(|(_, photos)| photos.is_none()) {
        return None;
    }
    let cells = photos.into_iter().map(|(day, photos)| {
        let size = (width - 2. * EDGE, height);
        let photos = photos.map(|photos| collage(page, day, &photos, size, Fill::Height, window, cx).relative());
        div().flex_1().min_w_0().h(px(height + 5.)).px(px(EDGE)).children(photos)
    });
    Some(div().flex().flex_none().children(cells.collect::<Vec<_>>()).into_any_element())
}

/// So much of the height of the page, but neither tiny nor in the way of everything else.
pub fn share(page: &CalendarPage, part: f32, least: f32, most: f32) -> f32 {
    (page.room.get().1 * part).clamp(least, most).round()
}

/// The best photos of one day next to each other, in the order they were taken. The last one says how many more there
/// are.
pub fn strip(
    page: &CalendarPage,
    day: Date,
    (width, height): (f32, f32),
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> Option<AnyElement> {
    let mut photos = page.photos(day)?;
    let style = cx.style();
    let wide = |photo: &WallPhoto| shape(photo).clamp(0.7, 1.8) * height;
    // As many of the best as there is room for.
    let mut taken = 0.;
    let fits = photos.best.iter().take_while(|photo| {
        taken += wide(photo) + GAP;
        taken <= width
    });
    let fits = fits.count().max(1);
    photos.best.truncate(fits);
    photos.best.sort_by_key(|photo| (photo.taken_at, photo.id));
    let more = photos.count as usize - photos.best.len();
    let last = photos.best.len() - 1;
    let words = photos.words(day);
    let cells = photos.best.iter().enumerate().map(|(index, photo)| {
        let more = (more > 0 && index == last).then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS))
                .bg(black().opacity(0.45))
                .child(div().text_subtitle(&style).text_color(white()).child(format!("+{more}")))
        });
        one(page, day, photo, (wide(photo), height), words.clone(), window, cx).relative().flex_none().children(more)
    });
    Some(div().flex().flex_none().gap(px(GAP)).overflow_hidden().children(cells.collect::<Vec<_>>()).into_any_element())
}
