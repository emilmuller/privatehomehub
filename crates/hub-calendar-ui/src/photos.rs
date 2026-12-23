//! What was photographed on a day: in the month, and above the hours in the week and the day.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, FontWeight, Role, SharedString, Window, black, div, linear_color_stop, linear_gradient, px,
    transparent_black, white,
};
use hub_app::{Account, failure, online};
use hub_client::protocol::{
    WallPhoto,
    calendar::{AgendaRequest, Look, Occurrence},
};
use hub_files_ui::show_photos;
use hub_ui::{ActiveStyle, Icon, StyledText};
use jiff::civil::Date;
use uuid::Uuid;

use crate::{layout, page::CalendarPage, words};

const RADIUS: f32 = 6.;
const GAP: f32 = 4.;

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

/// How many there are, in a corner of a photo.
fn tally(count: u32) -> gpui_kit::Div {
    div()
        .absolute()
        .right(px(5.))
        .bottom(px(5.))
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .h(px(18.))
        .rounded_full()
        .bg(black().opacity(0.55))
        .text_color(white())
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .child(Icon::Photos.size(px(11.)).text_color(white()))
        .child(count.to_string())
}

/// The best photo of a day as a small square beside the date, where the day has other things to show.
pub fn beside(
    page: &CalendarPage,
    day: Date,
    photos: &DayPhotos,
    left: f32,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let words = photos.words(day);
    let (best, tip) = (&photos.best[0], words.clone());
    let id = best.id;
    div()
        .id(SharedString::from(format!("photo-{day}")))
        .role(Role::Button)
        .aria_label(words)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .absolute()
        .top(px(5.))
        .left(px(left))
        .size(px(22.))
        .rounded(px(5.))
        .overflow_hidden()
        .cursor_pointer()
        .hover(|this| this.opacity(0.85))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.open_photos(day, id, cx);
        }))
        .child(page.shelf.photo(best, false, px(5.), window, cx))
        .into_any_element()
}

/// The best photo of a day, filling a day with nothing else in it. `faint` is for a day of another month.
pub fn behind(
    page: &CalendarPage,
    day: Date,
    photos: &DayPhotos,
    faint: bool,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    const PHOTO: &str = "photo";
    let (best, count) = (&photos.best[0], photos.count);
    let id = best.id;
    let dark =
        linear_gradient(180., linear_color_stop(black().opacity(0.5), 0.), linear_color_stop(transparent_black(), 1.));
    div()
        .id(SharedString::from(format!("photo-{day}")))
        .role(Role::Button)
        .aria_label(photos.words(day))
        .group(PHOTO)
        .absolute()
        .inset(px(3.))
        .rounded(px(RADIUS))
        .overflow_hidden()
        .cursor_pointer()
        .when(faint, |this| this.opacity(0.5))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.open_photos(day, id, cx);
        }))
        .child(page.shelf.photo(best, false, px(RADIUS), window, cx))
        // The date is on it, in white.
        .child(div().absolute().top_0().left_0().right_0().h(px(44.)).rounded_t(px(RADIUS)).bg(dark))
        .child(tally(count).invisible().group_hover(PHOTO, |this| this.visible()))
        .into_any_element()
}

/// The best photo of each of these days, side by side. None if there is none at all.
pub fn row(
    page: &CalendarPage,
    days: &[Date],
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> Option<AnyElement> {
    const HEIGHT: f32 = 76.;
    let photos: Vec<_> = days.iter().map(|day| (*day, page.photos(*day))).collect();
    if photos.iter().all(|(_, photos)| photos.is_none()) {
        return None;
    }
    let cells = photos.into_iter().map(|(day, photos)| {
        let cell = div().relative().flex_1().min_w_0().h(px(HEIGHT)).px(px(3.)).pb(px(5.));
        let Some(photos) = photos else { return cell.into_any_element() };
        let (best, count) = (&photos.best[0], photos.count);
        let id = best.id;
        cell.child(
            div()
                .id(SharedString::from(format!("photo-{day}")))
                .role(Role::Button)
                .aria_label(photos.words(day))
                .relative()
                .size_full()
                .rounded(px(RADIUS))
                .overflow_hidden()
                .cursor_pointer()
                .hover(|this| this.opacity(0.92))
                .on_click(cx.listener(move |this, _, _, cx| this.open_photos(day, id, cx)))
                .child(page.shelf.photo(best, false, px(RADIUS), window, cx))
                .when(count > 1, |this| this.child(tally(count))),
        )
        .into_any_element()
    });
    Some(div().flex().flex_none().children(cells.collect::<Vec<_>>()).into_any_element())
}

/// The best photos of one day next to each other, in the order they were taken. The last one says how many more there
/// are.
pub fn strip(
    page: &CalendarPage,
    day: Date,
    height: f32,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> Option<AnyElement> {
    let mut photos = page.photos(day)?;
    let style = cx.style();
    let shape = |photo: &WallPhoto| match (photo.width, photo.height) {
        (Some(width), Some(height)) if height > 0 => (width as f32 / height as f32).clamp(0.7, 1.8),
        _ => 1.,
    };
    // As many of the best as there is room for.
    let room = page.room.get().0 - 160.;
    let mut taken = 0.;
    let fits = photos.best.iter().take_while(|photo| {
        taken += shape(photo) * height + GAP;
        taken <= room
    });
    let fits = fits.count().max(1);
    photos.best.truncate(fits);
    photos.best.sort_by_key(|photo| (photo.taken_at, photo.id));
    let more = photos.count as usize - photos.best.len();
    let last = photos.best.len() - 1;
    let words = photos.words(day);
    let cells = photos.best.iter().enumerate().map(|(index, photo)| {
        let id = photo.id;
        div()
            .id(SharedString::from(format!("photo-{day}-{index}")))
            .role(Role::Button)
            .aria_label(words.clone())
            .relative()
            .flex_none()
            .h(px(height))
            .w(px(shape(photo) * height))
            .rounded(px(RADIUS))
            .overflow_hidden()
            .cursor_pointer()
            .hover(|this| this.opacity(0.92))
            .on_click(cx.listener(move |this, _, _, cx| this.open_photos(day, id, cx)))
            .child(page.shelf.photo(photo, false, px(RADIUS), window, cx))
            .when(more > 0 && index == last, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS))
                        .bg(black().opacity(0.45))
                        .child(div().text_subtitle(&style).text_color(white()).child(format!("+{more}"))),
                )
            })
    });
    Some(div().flex().flex_none().gap(px(GAP)).overflow_hidden().children(cells.collect::<Vec<_>>()).into_any_element())
}
