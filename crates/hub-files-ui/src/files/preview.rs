//! What is in a file, large above the others, with Space, as on a Mac. It grows out of the file and goes back there, and
//! follows the arrow keys and clicks to other files as long as it's open.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, Corners, Entity, Pixels, Role, SharedString, Window, div, point, px, size,
};
use hub_app::words;
use hub_client::protocol::{File, FileKind};
use hub_ui::{
    ActiveStyle, Button, FileIcon, Icon, Kind, Platform, StyledText, floats,
    motion::{Moving, PHOTO_CLOSES, PHOTO_OPENS, USUAL, follow, mix},
    over_photo, page_bounds,
};
use hub_viewer_ui::between;
use hub_views::files::{deeds::Deed, order, places::Where, things};
use uuid::Uuid;

use super::{Explorer, as_photo, habits::View, pages::Pages};
use crate::{cover::whole, text::Reader};

/// The row with the name.
const HEAD: f32 = 46.;
/// Around it, as long as the window has room.
const EDGE: f32 = 36.;
const RADIUS: f32 = 14.;
/// Nothing is narrower, so that the name and the buttons have room.
const LEAST: f32 = 380.;
/// A text, as wide as it's easy to read.
const TEXT: (f32, f32) = (720., 900.);
/// What has nothing to look at says what it is.
const FACTS: (f32, f32) = (520., 200.);

pub struct Preview {
    /// What it shows, also while it goes away.
    file: File,
    /// 0 where the file is in the list, 1 when it's open.
    open: Moving,
    text: Option<Entity<Reader>>,
    pages: Option<Entity<Pages>>,
}

impl Explorer {
    pub fn turn_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_previewing() {
            return self.end_preview(cx);
        }
        // Without anything chosen, it's the first one, so that Space always shows something.
        if self.chosen.is_empty()
            && let Some(first) = self.files().first().map(|file| file.id)
        {
            self.chosen.only(first);
            self.look_aside(cx);
        }
        let Some(file) = self.to_preview() else { return };
        let open = Moving::begins(PHOTO_OPENS);
        let (text, pages) = (self.text_of(&file, cx), self.pages_of(&file, cx));
        self.preview = Some(Preview { file, open, text, pages });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn is_previewing(&self) -> bool {
        self.preview.as_ref().is_some_and(|preview| preview.open.target() > 0.)
    }

    pub fn end_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = &mut self.preview {
            preview.open.send(0., PHOTO_CLOSES, cx);
            cx.notify();
        }
    }

    /// The one that was chosen last.
    fn to_preview(&self) -> Option<File> {
        let last = self.chosen.last()?;
        self.files().iter().find(|file| file.id == last).cloned()
    }

    fn text_of(&self, file: &File, cx: &mut Context<Self>) -> Option<Entity<Reader>> {
        let is_shown = order::is_text(file) && file.trashed_at.is_none();
        is_shown.then(|| cx.new(|cx| Reader::glance(file, cx)))
    }

    fn pages_of(&self, file: &File, cx: &mut Context<Self>) -> Option<Entity<Pages>> {
        let is_shown = file.has_preview && as_photo(file).is_none();
        is_shown.then(|| cx.new(|cx| Pages::new(file, &self.pictures, cx)))
    }

    /// Follows what is chosen.
    fn follow_chosen(&mut self, cx: &mut Context<Self>) {
        if !self.is_previewing() {
            return;
        }
        let Some(file) = self.to_preview() else { return self.end_preview(cx) };
        let Some(before) = self.preview.as_ref().map(|preview| preview.file.id) else { return };
        let new = (before != file.id).then(|| (self.text_of(&file, cx), self.pages_of(&file, cx)));
        if let Some(preview) = &mut self.preview {
            preview.file = file;
            if let Some((text, pages)) = new {
                (preview.text, preview.pages) = (text, pages);
            }
        }
    }

    /// Where the picture of a file is on the page, if it's in view.
    fn place_of(&self, file: Uuid, window: &Window, cx: &Context<Self>) -> Option<Bounds<Pixels>> {
        let index = self.files().iter().position(|other| other.id == file)?;
        let grid = self.grid(window, cx);
        let (list, moved) = {
            let scroll = self.scroll.0.borrow();
            (scroll.base_handle.bounds(), scroll.base_handle.offset())
        };
        let (row, column) = ((index / grid.columns) as f32, (index % grid.columns) as f32);
        let corner = point(px(grid.edge + column * (grid.width + grid.gap)), px(row * grid.row_height()));
        // Where a line or a card draws the picture of its file.
        let (within, side) = match self.look(cx).view {
            View::Huge => (((grid.width - 192.) / 2., 9.), 192.),
            View::Large => (((grid.width - 86.) / 2., 9.), 86.),
            View::Small => ((8., 8.), 36.),
            View::Details => ((8., 5.), 20.),
        };
        let place = list.origin + moved + corner + point(px(within.0), px(within.1));
        let place = Bounds::new(place, size(px(side), px(side)));
        if !list.contains(&place.center()) {
            return None;
        }
        let file = &self.files()[index];
        let (width, height) = shape(file);
        let fits = side / width.max(height);
        let drawn = size(px((width * fits).max(side * 0.4)), px((height * fits).max(side * 0.4)));
        let drawn = if file.has_preview { drawn } else { place.size };
        Some(Bounds::centered_at(place.center(), drawn) - page_bounds(window, cx).origin)
    }

    pub fn preview_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.follow_chosen(cx);
        let preview = self.preview.as_ref()?;
        let (file, open) = (preview.file.clone(), preview.open.at(window, cx));
        if open <= 0. && preview.open.target() <= 0. {
            self.preview = None;
            return None;
        }
        let (text, pages) = (preview.text.clone(), preview.pages.clone());
        let picture = as_photo(&file).filter(|_| file.has_preview);
        let page = page_bounds(window, cx).size;
        let most = ((page.width.as_f32() - 2. * EDGE).max(LEAST), page.height.as_f32() - 2. * EDGE);
        let (shape, room) = (shape(&file), (most.0, most.1 - HEAD));
        let (width, height) = match (&picture, &text) {
            // Paper is measured in points, and nobody reads from it at arm's length.
            _ if pages.is_some() => fitted((shape.0 * 2., shape.1 * 2.), room),
            (Some(_), _) => fitted(shape, room),
            (None, Some(_)) => (TEXT.0.min(most.0), (TEXT.1.min(most.1) - HEAD).max(120.)),
            (None, None) => (FACTS.0.min(most.0), FACTS.1),
        };
        // It takes the shape of the next file while somebody goes through them.
        let width = follow("preview-width", width, USUAL, window, cx);
        let height = follow("preview-height", height + HEAD, USUAL, window, cx);
        let middle = point(page.width / 2., page.height / 2.);
        let there = Bounds::centered_at(middle, size(px(width), px(height)));
        let place = match self.place_of(file.id, window, cx) {
            Some(from) => between(from, there, open),
            None => between(Bounds::centered_at(middle, there.size.map(|side| side * 0.9)), there, open),
        };
        // The words come when there is room for them.
        let shown = ((open - 0.55) / 0.45).clamp(0., 1.);
        let radius = px(mix(6., RADIUS, open));
        let count = pages.as_ref().map(|pages| pages.read(cx).at());
        let body = match (picture, text) {
            _ if pages.is_some() => div().size_full().children(pages).into_any_element(),
            (Some(it), _) => {
                let corners = Corners { bottom_left: radius, bottom_right: radius, ..Default::default() };
                let long = Some(px(width.max(height)));
                let picture = whole(&it, long, corners, &self.pictures, window, cx);
                let play = it.video.then(|| self.play_button(&file, cx));
                div().relative().size_full().child(picture).children(play).into_any_element()
            }
            (None, Some(text)) => {
                text.update(cx, |text, _| text.fit(place.size.width));
                div().size_full().opacity(shown).child(text).into_any_element()
            }
            (None, None) => div().size_full().opacity(shown).child(self.facts(&file, cx)).into_any_element(),
        };
        let head = div().flex_none().overflow_hidden().h(px(HEAD * open)).child(self.head_of_preview(&file, count, cx));
        let card = floats()
            .id("preview")
            .role(Role::Dialog)
            .aria_label(file.title().to_owned())
            .occlude()
            .absolute()
            .left(place.origin.x)
            .top(place.origin.y)
            .w(place.size.width)
            .h(place.size.height)
            .rounded(radius)
            .shadow_2xl()
            .overflow_hidden()
            .flex()
            .flex_col()
            .opacity((open * 4.).min(1.))
            .child(head.opacity(shown))
            .child(div().flex_1().min_h_0().child(body));
        Some(card.into_any_element())
    }

    fn head_of_preview(&self, file: &File, page: Option<(usize, usize)>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let close = Button::icon_only("close-preview", Icon::Close, "Close (Space)")
            .kind(Kind::Subtle)
            .on_click(cx.listener(|this, _, _, cx| this.end_preview(cx)));
        let to_open = file.clone();
        let open = Button::new("open-preview", "Open").on_click(cx.listener(move |this, _, window, cx| {
            this.preview = None;
            this.act(Deed::Open, std::slice::from_ref(&to_open), window, cx);
        }));
        let open = (self.here != Where::Trash).then_some(open);
        let row = div().flex().items_center().gap(px(8.)).h(px(HEAD)).px(px(8.));
        let page = page.filter(|(_, count)| *count > 1).map(|(page, count)| format!("Page {page} of {count}"));
        let name = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_baseline()
            .gap(px(8.))
            .px(px(8.))
            .child(div().min_w_0().text_strong(&style).truncate().child(file.title().to_owned()))
            .children(page.map(|page| div().flex_none().text_caption(&style).child(page)));
        match style.platform {
            // Where the buttons of windows are, so that nobody has to look for it.
            Platform::MacOs => row.child(close).child(name).children(open),
            _ => row.child(name).children(open).child(close),
        }
        .into_any_element()
    }

    fn play_button(&self, file: &File, cx: &mut Context<Self>) -> AnyElement {
        let file = file.clone();
        let play =
            Button::icon_only("play-preview", Icon::Play, "Play").on_click(cx.listener(move |this, _, window, cx| {
                this.preview = None;
                this.act(Deed::Open, std::slice::from_ref(&file), window, cx);
            }));
        let middle = div().absolute().inset_0().flex().items_center().justify_center();
        middle.child(over_photo(cx, |_| play)).into_any_element()
    }

    fn facts(&self, file: &File, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let icon = if file.kind == FileKind::Folder { FileIcon::folder() } else { FileIcon::of(&file.name) };
        let much: SharedString = match file.kind {
            FileKind::Folder => things(file.inside.unwrap_or_default() as usize).into(),
            _ => format!("{}, {}", order::kind(file), words::size(file.size as i64)).into(),
        };
        let when = format!("Edited {}", words::ago(file.taken_at));
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(24.))
            .px(px(32.))
            .pb(px(12.))
            .child(icon.size(px(112.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_title(&style).line_clamp(2).text_ellipsis().child(file.title().to_owned()))
                    .child(div().text_body(&style).text_color(c.text_secondary).child(much))
                    .child(div().text_caption(&style).child(when)),
            )
            .into_any_element()
    }
}

fn shape(file: &File) -> (f32, f32) {
    (file.width.unwrap_or(4).max(1) as f32, file.height.unwrap_or(3).max(1) as f32)
}

/// As large as there is room, in the shape of the picture. A small one isn't blown up.
fn fitted((width, height): (f32, f32), room: (f32, f32)) -> (f32, f32) {
    let scale = (room.0 / width).min(room.1 / height).min((LEAST / width).max(1.));
    ((width * scale).max(LEAST), (height * scale).max(160.).min(room.1))
}
