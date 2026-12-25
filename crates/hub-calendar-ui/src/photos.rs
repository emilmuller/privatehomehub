//! What was photographed on a day: in the month, and above the hours in the week and the day.

use std::pin::Pin;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, FontWeight, Role, SharedString, Window, black, div, linear_color_stop, linear_gradient, px,
    transparent_black, white,
};
use hub_app::{Account, failure, online, words::length};
use hub_client::{
    Error, Session,
    protocol::{
        WallPhoto,
        calendar::{AgendaRequest, Look, Occurrence},
    },
};
use hub_files_ui::{Fill, arrange, show_photos, show_together};
use hub_ui::{ActiveStyle, Icon, Style, StyledText};
use jiff::civil::Date;
use uuid::Uuid;

use crate::{layout, page::CalendarPage, words};

const RADIUS: f32 = 6.;
const GAP: f32 = 4.;
/// Lower than this, photos could not be told from each other.
pub const LEAST: f32 = 24.;
/// Something narrower only has room for the number of the others.
const ROOM_FOR_ICON: f32 = 64.;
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

    fn all_in_words(&self) -> SharedString {
        format!("Show all {} photos", self.count).into()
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

    /// Asks for all photos of a day, in the order they were taken.
    fn all_photos(&self, day: Date) -> impl Fn(Session) -> Asking + Clone + use<> {
        let shown = self.shown();
        let calendars = self.occurrences.iter().filter(|it| of(it, self, day).is_some()).map(|it| it.calendar);
        let calendars: Vec<Uuid> = calendars.filter(|calendar| shown.contains(calendar)).collect();
        let request =
            AgendaRequest { from: day, to: words::days_after(day, 1), time_zone: hub_client::time_zone(), calendars };
        move |session| {
            let request = request.clone();
            Box::pin(async move {
                let mut photos: Vec<WallPhoto> = Vec::new();
                for occurrence in session.agenda(&request).await?.occurrences {
                    if let Look::Photos { photos: found, .. } = occurrence.look {
                        photos.extend(found);
                    }
                }
                photos.sort_by_key(|photo| (photo.taken_at, photo.id));
                photos.dedup_by_key(|photo| photo.id);
                Ok(photos)
            })
        }
    }

    /// Opens a photo of a day, with all others of that day before and after it.
    fn open_photo(&mut self, day: Date, first: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.with_photos(day, window, cx, move |this, photos, _, cx| {
            show_photos(photos, first, this.people.to_vec(), cx);
        });
    }

    /// Shows all photos of a day at once.
    fn open_photos(&mut self, day: Date, window: &mut Window, cx: &mut Context<Self>) {
        let again = self.all_photos(day);
        self.with_photos(day, window, cx, move |this, photos, window, cx| {
            let name = day.strftime("%A %-d %B %Y").to_string();
            show_together(name, photos, this.people.to_vec(), again, window, cx);
        });
    }

    fn with_photos(
        &mut self,
        day: Date,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Vec<WallPhoto>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let call = online(cx, self.all_photos(day)(Account::session(cx)));
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(photos) => then(this, photos, window, cx),
                Err(error) => {
                    this.not_moved = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }
}

type Asking = Pin<Box<dyn Future<Output = Result<Vec<WallPhoto>, Error>> + Send>>;

/// How wide a photo is compared to its height.
fn shape(photo: &WallPhoto) -> f32 {
    match (photo.width, photo.height) {
        (Some(width), Some(height)) if height > 0 => width as f32 / height as f32,
        _ => 1.,
    }
}

/// Something small on a photo that can be read on any of them. `size` is that of what it stands on.
fn sign(icon: Icon, words: String, (width, height): (f32, f32), style: &Style) -> gpui_kit::Div {
    let is_large = height >= 72.;
    let high = if is_large { 22. } else { 18. };
    div()
        .absolute()
        .bottom(px(((height - high) / 2.).clamp(0., 6.)))
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(if is_large { 8. } else { 6. }))
        .h(px(high))
        .rounded_full()
        .bg(black().opacity(0.6))
        .map(|this| if is_large { this.text_caption(style) } else { this.text_fine(style) })
        .text_color(white())
        .font_weight(FontWeight::MEDIUM)
        .when(width >= ROOM_FOR_ICON, |this| {
            this.child(icon.size(px(if is_large { 12. } else { 11. })).plain().text_color(white()))
        })
        .when(!words.is_empty(), |this| this.child(words))
}

/// How many more photos of a day there are than those in view. A click shows all of them. It goes on the last one.
fn more(
    day: Date,
    photos: &DayPhotos,
    in_view: usize,
    size: (f32, f32),
    cx: &mut Context<CalendarPage>,
) -> Option<AnyElement> {
    let more = (photos.count as usize).checked_sub(in_view).filter(|more| *more > 0)?;
    let words = photos.all_in_words();
    let tip = words.clone();
    let sign = sign(Icon::Photos, format!("+{more}"), size, &cx.style())
        .right(px(6.))
        .id(SharedString::from(format!("more-photos-{day}")))
        .role(Role::Button)
        .aria_label(words)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .hover(|this| this.bg(black().opacity(0.8)))
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open_photos(day, window, cx);
        }));
    Some(sign.into_any_element())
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
    // Beside the number of the others, there is not always room for how long it is.
    let video = (photo.video && width >= 92. && height > 44.).then(|| {
        let seconds = photo.seconds.filter(|_| width >= 124.);
        sign(Icon::Play, seconds.map(length).unwrap_or_default(), (width, height), &cx.style()).left(px(6.))
    });
    div()
        .id(SharedString::from(format!("photo-{day}-{id}")))
        .role(Role::Button)
        .aria_label(words)
        .w(px(width))
        .h(px(height))
        .rounded(px(RADIUS))
        .overflow_hidden()
        .hover(|this| this.opacity(0.92))
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open_photo(day, id, window, cx);
        }))
        .child(page.shelf.photo(photo, is_large, px(RADIUS), window, cx))
        .children(video)
}

/// The best photos of a day, filling a frame together, with how many more there are.
pub fn collage(
    page: &CalendarPage,
    day: Date,
    photos: &DayPhotos,
    (width, height): (f32, f32),
    fill: Fill,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> gpui_kit::Div {
    let shapes: Vec<f32> = photos.best.iter().map(shape).collect();
    let tiles = arrange(&shapes, width, height, fill);
    let end = tiles.iter().map(|tile| tile.left + tile.width).fold(0., f32::max);
    let more = more(day, photos, tiles.len(), (end, height), cx);
    let words = photos.words(day);
    let tiles = tiles.into_iter().map(|tile| {
        let photo = &photos.best[tile.index];
        let size = (tile.width, tile.height);
        one(page, day, photo, size, words.clone(), window, cx).absolute().left(px(tile.left)).top(px(tile.top))
    });
    let tiles: Vec<_> = tiles.collect();
    div().w(px(end)).h(px(height)).children(tiles).children(more)
}

/// How wide the number beside the small square is.
pub const NUMBER: f32 = 30.;

/// The best photo of a day as a small square beside the date, where the day is full of other things. `with_number` says
/// how many more there are. Without room for that, the photo itself leads to all of them.
pub fn beside(
    page: &CalendarPage,
    day: Date,
    photos: &DayPhotos,
    left: f32,
    with_number: bool,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let words = photos.words(day);
    let tip = words.clone();
    let photo = one(page, day, &photos.best[0], (22., 22.), words, window, cx)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
    let photo = if with_number || photos.count == 1 {
        photo
    } else {
        let all = cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open_photos(day, window, cx);
        });
        photo.child(div().id("all").absolute().inset_0().on_click(all))
    };
    let number = (with_number && photos.count > 1).then(|| {
        let words = photos.all_in_words();
        let tip = words.clone();
        div()
            .id(SharedString::from(format!("more-photos-{day}")))
            .role(Role::Button)
            .aria_label(words)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .flex()
            .items_center()
            .h(px(20.))
            .px(px(3.))
            .rounded(px(4.))
            .text_fine(&style)
            .text_color(c.text_secondary)
            .font_weight(FontWeight::MEDIUM)
            .hover(|this| this.bg(c.subtle_hover).text_color(c.text))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_photos(day, window, cx);
            }))
            .child(format!("+{}", photos.count - 1))
    });
    div()
        .absolute()
        .top(px(5.))
        .left(px(left))
        .flex()
        .items_center()
        .gap(px(1.))
        .child(photo.relative().flex_none())
        .children(number)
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

/// The best photos of one day next to each other, in the order they were taken, with how many more there are.
pub fn strip(
    page: &CalendarPage,
    day: Date,
    (width, height): (f32, f32),
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> Option<AnyElement> {
    let mut photos = page.photos(day)?;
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
    let last = photos.best.last().map_or(0., &wide);
    let more = more(day, &photos, photos.best.len(), (last, height), cx);
    let words = photos.words(day);
    let cells = photos
        .best
        .iter()
        .map(|photo| one(page, day, photo, (wide(photo), height), words.clone(), window, cx).relative().flex_none());
    let cells = div().relative().flex().flex_none().gap(px(GAP)).children(cells.collect::<Vec<_>>()).children(more);
    // As wide as the photos, so that the number is on the last of them.
    Some(div().flex().flex_none().overflow_hidden().child(cells).into_any_element())
}
