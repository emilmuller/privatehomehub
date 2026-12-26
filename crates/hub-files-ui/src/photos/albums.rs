//! The page with all albums, under the year they are from. After a few years there are hundreds of them, so only those in
//! view are drawn.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, div, px};
use hub_client::protocol::Album;
use hub_ui::{ActiveStyle, StyledText, pt};
use jiff::{Timestamp, tz::TimeZone};

use super::{Card, EDGE, Photos, album_card};

/// How high an album is.
const HEIGHT: f32 = 168.;
/// And how wide, at least.
const WIDTH: f32 = 230.;
const GAP: f32 = 12.;
const HEADING: f32 = 48.;
/// So few are all in view, and need no headings.
const FEW: usize = 12;

struct Shelf<'a> {
    /// A year, or the home that shares them.
    heading: Option<SharedString>,
    albums: Vec<&'a Album>,
}

impl Photos {
    fn shelves(&self) -> Vec<Shelf<'_>> {
        let albums = self.albums_by_home();
        if albums.len() <= FEW {
            return vec![Shelf { heading: None, albums }];
        }
        let mut shelves: Vec<Shelf> = Vec::new();
        let year = |moment: Timestamp| moment.to_zoned_datetime(TimeZone::system()).year().to_string();
        for album in albums {
            let heading = match (&album.home, album.cover) {
                (Some(home), _) => Some(format!("From {}", home.name).into()),
                (None, Some(newest)) => self.photo(newest).map(|photo| year(photo.taken_at).into()),
                // Somebody has just made it.
                (None, None) => Some(year(Timestamp::now()).into()),
            };
            match shelves.last_mut() {
                Some(last) if heading.is_none() || heading == last.heading => last.albums.push(album),
                _ => shelves.push(Shelf { heading, albums: vec![album] }),
            }
        }
        shelves
    }

    pub(super) fn all_albums(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let columns = ((width - 2. * EDGE + GAP) / (WIDTH + GAP)).floor().max(1.) as usize;
        let view = self.scroll.bounds().size.height.max(px(400.)).as_f32();
        let scrolled = -self.scroll.offset().y.as_f32();
        // Half a window more on either side, so that pictures are there when they come into view.
        let is_near = |top: f32, height: f32| top + height >= scrolled - view / 2. && top <= scrolled + view * 1.5;
        let (mut elements, mut top, mut n) = (Vec::new(), 14., 0);
        for Shelf { heading, albums } in self.shelves() {
            if let Some(heading) = heading {
                if is_near(top, HEADING) {
                    let count = if albums.len() == 1 { "1 album".into() } else { format!("{} albums", albums.len()) };
                    let line = div().absolute().top(px(top)).left(px(EDGE)).right(px(EDGE)).h(px(HEADING - GAP));
                    let line = line.flex().items_end().justify_between();
                    let count = div().text_caption(&style).pb(px(6.)).child(count);
                    let name = div().text_title(&style).text_as_large_as(pt(20.)).truncate().child(heading);
                    elements.push(line.child(name).child(count));
                }
                top += HEADING;
            }
            for row in albums.chunks(columns) {
                if is_near(top, HEIGHT) {
                    let cards: Vec<Card> = row.iter().map(|album| album_card(album, cx)).collect();
                    let cards = cards.into_iter().enumerate();
                    let cards: Vec<_> = cards.map(|(at, card)| self.card(n + at, card, px(HEIGHT), cx)).collect();
                    // Those of the last row are as wide as the others.
                    let free = (row.len()..columns).map(|_| div().flex_1().min_w(px(120.)));
                    let line = div().absolute().top(px(top)).left(px(EDGE)).right(px(EDGE)).flex().gap(px(GAP));
                    elements.push(line.children(cards).children(free));
                }
                top += HEIGHT + GAP;
                n += row.len();
            }
        }
        div().relative().h(px(top + 36.)).children(elements).into_any_element()
    }
}
