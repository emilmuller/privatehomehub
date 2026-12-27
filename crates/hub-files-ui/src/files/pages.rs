//! The pages of a PDF, one below the other. The hub draws each one when it's about to come into view.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Pixels, RenderImage, ScrollHandle, Size, Window, div, point, px};
use hub_app::{Account, AskHub};
use hub_client::protocol::{File, WallPhoto};
use hub_ui::{ActiveStyle, Scrolls, for_screen};
use hub_viewer_ui::filling;

use super::picture_of;
use crate::{cover::photo, pictures::Pictures};

const BETWEEN: f32 = 10.;
/// How far an arrow key moves.
const LINE: f32 = 60.;
/// So many around the ones in view are kept. A page takes about ten megabytes.
const AROUND: usize = 3;

pub struct Pages {
    file: File,
    /// The first page, which the hub has already.
    first: Option<WallPhoto>,
    /// How large each one is on paper. Only the first is known until the hub has looked.
    shapes: Vec<(u32, u32)>,
    drawn: HashMap<usize, Arc<RenderImage>>,
    asked: HashSet<usize>,
    pictures: Entity<Pictures>,
    scroll: ScrollHandle,
    /// Whether all shapes are known.
    is_measured: bool,
    /// Where to go as soon as it is clear where that is, counted from one.
    to: Option<u32>,
}

impl Pages {
    pub fn new(file: &File, pictures: &Entity<Pictures>, cx: &mut Context<Self>) -> Self {
        let (session, id) = (Account::session(cx), file.id);
        cx.ask(async move { session.file_pages(id).await }, |this, shapes, cx| match shapes {
            Ok(shapes) if !shapes.is_empty() => {
                (this.shapes, this.is_measured) = (shapes, true);
                cx.notify();
            }
            Ok(_) => {}
            // Its first page is there, and says more than an error would.
            Err(error) => tracing::debug!(%error, "the pages of a file did not arrive"),
        })
        .detach();
        cx.on_release(|this, cx| this.drawn.drain().for_each(|(_, page)| cx.drop_image(page, None))).detach();
        Self {
            file: file.clone(),
            first: picture_of(file),
            shapes: vec![(file.width.unwrap_or(210), file.height.unwrap_or(297))],
            drawn: HashMap::new(),
            asked: HashSet::new(),
            pictures: pictures.clone(),
            scroll: ScrollHandle::new(),
            is_measured: false,
            to: None,
        }
    }

    /// Brings a page to the top of the view, counted from one.
    pub fn go_to(&mut self, page: u32, cx: &mut Context<Self>) {
        self.to = Some(page.max(1));
        cx.notify();
    }

    /// Moves as this key does everywhere. False if it is none of those.
    pub fn on_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let page = self.scroll.bounds().size.height * 0.9;
        let by = match key {
            "down" => px(LINE),
            "up" => px(-LINE),
            "pagedown" | "space" => page,
            "pageup" => -page,
            "home" => -self.scroll.max_offset().y,
            "end" => self.scroll.max_offset().y,
            _ => return false,
        };
        let (at, lowest) = (self.scroll.offset(), (-self.scroll.max_offset().y).min(px(0.)));
        self.scroll.set_offset(point(at.x, (at.y - by).clamp(lowest, px(0.))));
        cx.notify();
        true
    }

    /// Which page is in the middle of the view, counted from one, and how many there are.
    pub fn at(&self) -> (usize, usize) {
        let view = self.scroll.bounds().size;
        let middle = view.height / 2. - self.scroll.offset().y;
        let at = self.places(view.width).iter().take_while(|(top, _)| *top <= middle).count();
        (at.max(1), self.shapes.len())
    }

    /// Where each page begins, and how high it is.
    fn places(&self, width: Pixels) -> Vec<(Pixels, Pixels)> {
        let mut top = px(0.);
        let place = |&(across, down): &(u32, u32)| {
            let height = width * (down.max(1) as f32 / across.max(1) as f32);
            let place = (top, height);
            top += height + px(BETWEEN);
            place
        };
        self.shapes.iter().map(place).collect()
    }

    fn ask_for(&mut self, page: usize, cx: &mut Context<Self>) {
        if !self.asked.insert(page) {
            return;
        }
        let (session, id) = (Account::session(cx), self.file.id);
        cx.ask(
            async move {
                let jpeg = session.file_page(id, page).await?;
                let decoded = hub_tasks::spawn_blocking(move || {
                    image::load_from_memory(&jpeg).map(|picture| for_screen(picture.into_rgba8()))
                });
                Ok::<_, hub_client::Error>(decoded.await.expect("decoding does not panic"))
            },
            move |this, answer, cx| {
                // Somebody may have gone on far from it in the meantime.
                if let Ok(Ok(image)) = answer
                    && this.asked.contains(&page)
                {
                    this.drawn.insert(page, image);
                    cx.notify();
                }
            },
        )
        .detach();
    }

    /// Fetches the pages in view and those next to them, and lets go of the others.
    fn fetch_near(&mut self, places: &[(Pixels, Pixels)], view: Size<Pixels>, cx: &mut Context<Self>) {
        let (from, to) = (-self.scroll.offset().y, view.height - self.scroll.offset().y);
        let is_seen = |(top, height): &(Pixels, Pixels)| *top < to && *top + *height > from;
        let first = places.iter().position(is_seen).unwrap_or(0);
        let last = places.iter().rposition(is_seen).unwrap_or(first);
        for page in (first..=last).chain([last + 1]).filter(|page| *page < places.len()) {
            self.ask_for(page, cx);
        }
        let near = first.saturating_sub(AROUND)..=last + AROUND;
        self.asked.retain(|page| near.contains(page));
        for (_, page) in self.drawn.extract_if(|page, _| !near.contains(page)) {
            cx.drop_image(page, None);
        }
    }
}

impl Render for Pages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.scroll.bounds().size;
        let places = self.places(view.width);
        if view.width > px(0.) {
            if let Some(page) = self.to.take_if(|_| self.is_measured) {
                if let Some((top, _)) = places.get(page as usize - 1).or(places.last()) {
                    self.scroll.set_offset(point(px(0.), -*top));
                }
                // Whoever says which page it is asks before this is drawn.
                window.on_next_frame(|window, _| window.refresh());
            }
            self.fetch_near(&places, view, cx);
        } else {
            // How wide it is shows only when it was drawn once.
            window.request_animation_frame();
        }
        let many = self.shapes.len() > 1;
        let pages = self.shapes.iter().enumerate().map(|(page, (across, down))| {
            let ready = self.drawn.get(&page).cloned();
            let under = self.first.as_ref().filter(|_| page == 0 && ready.is_none());
            let under = under.map(|first| photo(first, true, px(0.), &self.pictures, window, cx));
            let ready = ready.map(|image| filling(image, px(0.), 1.));
            div()
                .relative()
                .flex_none()
                .w_full()
                .map(|mut this| {
                    this.style().aspect_ratio = Some(*across.max(&1) as f32 / *down.max(&1) as f32);
                    this
                })
                .bg(gpui_kit::white())
                .children(under)
                .children(ready.map(|page| page.into_any_element()))
        });
        let pages: Vec<_> = pages.collect();
        let ground = cx.style().colors.divider;
        div()
            .id("pages")
            .size_full()
            .bg(ground)
            .scrolls()
            .track_scroll(&self.scroll)
            .child(div().w_full().flex().flex_col().when(many, |this| this.gap(px(BETWEEN))).children(pages))
    }
}
