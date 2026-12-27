//! The page with all albums, under the year they are from. After a few years there are hundreds of them, so only those in
//! view are drawn.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use hub_ui::{ActiveStyle, StyledText, pt};
use hub_views::photos::{Shelf, shelves};
use jiff::ZonedDateTime;

use super::{Card, EDGE, Photos, album_card};

/// How high an album is.
const HEIGHT: f32 = 168.;
/// And how wide, at least.
const WIDTH: f32 = 230.;
const GAP: f32 = 12.;
const HEADING: f32 = 48.;
impl Photos {
    pub(super) fn all_albums(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let columns = ((width - 2. * EDGE + GAP) / (WIDTH + GAP)).floor().max(1.) as usize;
        let view = self.scroll.bounds().size.height.max(px(400.)).as_f32();
        let scrolled = -self.scroll.offset().y.as_f32();
        // Half a window more on either side, so that pictures are there when they come into view.
        let is_near = |top: f32, height: f32| top + height >= scrolled - view / 2. && top <= scrolled + view * 1.5;
        let (mut elements, mut top, mut n) = (Vec::new(), 14., 0);
        let albums = self.albums.ready().map(Vec::as_slice).unwrap_or_default();
        for Shelf { heading, albums } in shelves(albums, |id| self.photo(id), &ZonedDateTime::now()) {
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
