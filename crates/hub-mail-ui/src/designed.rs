//! An email with the formatting of its sender, right among the others. The page is drawn by [`hub_page`], and its pictures
//! come from the hub, so nothing here reaches out into the internet.

use std::{collections::BTreeMap, ops::Range, sync::Arc, time::Duration};

use data_encoding::BASE64;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, Corners, CursorStyle, EventEmitter, FocusHandle, Global, HitboxBehavior, Hsla,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, Rgba, Role,
    SharedString, Task, Window, canvas, div, point, px, size,
};
use hub_app::{Account, online, online_aside};
use hub_client::{
    Session,
    protocol::mail::{Mail, MailPage},
};
use hub_page::{Look, Over, PIECE, Page, Paper, Piece, Reading, Said};
use hub_ui::{
    ActiveStyle, Button, Coming, Icon, ReadingFont, StyledText, TEXT_FONTS, blue_first, progress_ring, small_letters,
};
use image::RgbaImage;
use tokio::sync::mpsc::unbounded_channel;
use uuid::Uuid;

use crate::links::{Sender, follow};

/// How long the pictures may take before the page is shown without them. The hub mostly has them already.
const PATIENCE: Duration = Duration::from_millis(700);
/// Nobody has to know that something loads if it is this quick.
const QUICK: Duration = Duration::from_millis(250);
const RADIUS: Pixels = px(10.);
/// How far the pointer may move while somebody clicks.
const STILL: f32 = 3.;

/// How much room the last page had, with and without a sheet, and on what screen. The next one mostly gets the same, so it
/// can be drawn before anybody sees it.
#[derive(Default)]
struct Room {
    /// The one of everything around it that this is for.
    around: (f32, f32),
    sheet: Option<(f32, f32)>,
    clear: Option<(f32, f32)>,
}

impl Global for Room {}

/// Call it before there is any page.
pub fn get_ready() {
    hub_page::add_fonts(&TEXT_FONTS);
    hub_page::get_ready();
}

/// Says how much room there will be, with and without a sheet, before there was any page in a place like this. `around` is
/// the width of all that there is for a conversation.
pub fn expect(around: Pixels, sheet: Pixels, clear: Pixels, scale: f32, cx: &mut App) {
    let (room, around) = (cx.default_global::<Room>(), (around.as_f32(), scale));
    if room.around != around {
        // A sheet has an edge.
        let (sheet, clear) = (Some((sheet.as_f32() - 2., scale)), Some((clear.as_f32(), scale)));
        *room = Room { around, sheet, clear };
    }
}

/// When a page is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    /// Before anybody opened the conversation, because somebody may do so soon. The sender learns nothing of that.
    Ahead,
    /// With the conversation, which nobody can see yet.
    Along,
    /// While somebody looks at the conversation.
    InView,
}

/// As much of a page as is drawn before it has a place.
const FIRST: Range<f32> = 0. ..1200.;

/// What somebody sees or does there.
pub enum Did {
    /// Nobody can draw it, so its words have to do.
    Failed,
    /// The pointer is over a link to there, or over none any more.
    Over(Option<SharedString>),
    /// [`Designed::needs_words`] says something else.
    Shown,
}

/// Where the hub has a page.
#[derive(Debug, Clone, Copy)]
enum Of {
    Mail(Uuid),
    /// What goes out below a draft.
    Draft(Uuid),
}

pub struct Designed {
    of: Of,
    /// What it says, for those who cannot see it.
    words: SharedString,
    /// Whether it lies there like a sheet of paper. Others go on where the mail around them stops.
    is_sheet: bool,
    pub sender: Sender,
    page: Option<Page>,
    /// The mail comes with its page, unless that takes too long.
    coming: Option<Coming>,
    /// The hub knows about it as much as this.
    about: Option<MailPage>,
    /// There is nothing to see until the pictures are here, or for too long.
    waits: bool,
    /// Nobody has opened it yet.
    is_ahead: bool,
    /// Whether to show something else until it is there.
    is_slow: bool,
    height: Option<f32>,
    pieces: BTreeMap<u32, Arc<RenderImage>>,
    look: Option<Look>,
    shown: Range<f32>,
    /// Whether the earlier mails that it repeats are there as well.
    shows_earlier: bool,
    /// Somebody wants to see its own colours also in the dark.
    pub is_bright: bool,
    over: Over,
    /// Where the pointer is on the page, if it is.
    pointed: Option<(f32, f32)>,
    selected: String,
    /// Where it is in the window.
    place: Bounds<Pixels>,
    /// Where somebody holds the button down, and whether they moved since.
    pressed: Option<(Point<Pixels>, bool)>,
    focus: FocusHandle,
}

impl EventEmitter<Did> for Designed {}

fn rgb(color: Hsla) -> [u8; 3] {
    let color = Rgba::from(color);
    [color.r, color.g, color.b].map(|part| (part * 255.).round() as u8)
}

/// What the thread of the page tells this one.
enum Heard {
    /// A piece of the page, and its number.
    Piece(u32, Arc<RenderImage>),
    Said(Said),
}

impl Heard {
    /// Makes the pictures of the pieces while the window can do something else.
    fn from(said: Said) -> Option<Self> {
        let Said::Piece(Piece { number, width, height, pixels, .. }) = said else { return Some(Self::Said(said)) };
        Some(Self::Piece(number, blue_first(RgbaImage::from_raw(width, height, pixels)?)))
    }
}

impl Designed {
    pub fn new(mail: &Mail, shows_earlier: bool, made: Made, cx: &mut Context<Self>) -> Self {
        let (of, words) = (Of::Mail(mail.id), mail.text.clone().into());
        Self::made(of, words, mail.is_designed, Sender::of(mail), shows_earlier, made, cx)
    }

    /// The mail that goes out below a draft, as whoever gets it sees it.
    pub fn below(draft: Uuid, is_sheet: bool, sender: Sender, cx: &mut Context<Self>) -> Self {
        Self::made(Of::Draft(draft), "Original email".into(), is_sheet, sender, true, Made::InView, cx)
    }

    fn made(
        of: Of,
        words: SharedString,
        is_sheet: bool,
        sender: Sender,
        shows_earlier: bool,
        made: Made,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_release(|this: &mut Self, cx| this.forget(cx)).detach();
        let this = Self {
            of,
            words,
            is_sheet,
            sender,
            page: None,
            coming: (made != Made::Ahead).then(|| Coming::new(cx)),
            about: None,
            waits: true,
            is_ahead: made == Made::Ahead,
            is_slow: made != Made::InView,
            height: None,
            pieces: BTreeMap::new(),
            look: None,
            shown: 0. ..0.,
            shows_earlier,
            is_bright: false,
            over: Over::default(),
            pointed: None,
            selected: String::new(),
            place: Bounds::default(),
            pressed: None,
            focus,
        };
        this.load(cx);
        if made == Made::InView {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(QUICK).await;
                this.update(cx, |this, cx| {
                    this.is_slow = true;
                    cx.emit(Did::Shown);
                    cx.notify();
                })
            })
            .detach();
        }
        this
    }

    /// Somebody opens the conversation that this was made ahead for.
    pub fn come(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.is_ahead) {
            return;
        }
        // Whoever opens it now waits for what is left.
        if self.pieces.is_empty() && (self.waits || self.look.is_some()) {
            self.coming = Some(Coming::new(cx));
        }
        if self.about.as_ref().is_some_and(|about| about.reaches_out) {
            self.load_pictures(cx);
        }
    }

    fn forget(&mut self, cx: &mut App) {
        std::mem::take(&mut self.pieces).into_values().for_each(|image| cx.drop_image(image, None));
    }

    /// Asks the hub for something. While nobody has opened it, nobody waits for that.
    fn ask<T: Send + 'static>(&self, cx: &App, call: impl Future<Output = T> + Send + 'static) -> Task<T> {
        if self.is_ahead { online_aside(cx, call) } else { online(cx, call) }
    }

    fn load(&self, cx: &mut Context<Self>) {
        let (session, of) = (Account::session(cx), self.of);
        let page = self.ask(cx, async move {
            match of {
                Of::Mail(mail) => session.mail_page(mail).await,
                Of::Draft(draft) => session.draft_original(draft).await,
            }
        });
        cx.spawn(async move |this, cx| {
            let page = page.await;
            this.update(cx, |this, cx| match page {
                Ok(page) => this.open(page, cx),
                Err(error) => {
                    // The words are there in any case.
                    tracing::info!("An email cannot be shown as it was designed: {error}");
                    this.fail(cx);
                }
            })
        })
        .detach();
    }

    fn open(&mut self, about: MailPage, cx: &mut Context<Self>) {
        let (say, mut said) = unbounded_channel();
        self.page =
            Some(Page::open(about.html.clone(), move |what| drop(Heard::from(what).map(|what| say.send(what)))));
        cx.spawn(async move |this, cx| {
            while let Some(what) = said.recv().await {
                if this.update(cx, |this, cx| this.hear(what, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        let waits_for_somebody = self.is_ahead && about.reaches_out;
        self.about = Some(about);
        if !waits_for_somebody {
            self.load_pictures(cx);
        }
    }

    fn load_pictures(&mut self, cx: &mut Context<Self>) {
        let count = self.about.as_ref().map_or(0, |about| about.pictures);
        self.waits = true;
        let (done, mut all) = unbounded_channel::<()>();
        for number in 0..count {
            let (session, of, done) = (Account::session(cx), self.of, done.clone());
            let picture = self.ask(cx, async move {
                match of {
                    Of::Mail(mail) => session.mail_picture(mail, number).await,
                    Of::Draft(draft) => session.draft_picture(draft, number).await,
                }
            });
            cx.spawn(async move |this, cx| {
                let picture = picture.await.ok();
                let _ = this.update(cx, |this, _| {
                    if let Some(page) = &this.page {
                        page.picture(number, picture);
                    }
                });
                drop(done);
            })
            .detach();
        }
        drop(done);
        let late = cx.background_executor().timer(PATIENCE);
        cx.spawn(async move |this, cx| {
            // It ends when the last one of them is there.
            let all = std::pin::pin!(all.recv());
            futures::future::select(all, late).await;
            this.update(cx, |this, cx| {
                this.waits = false;
                this.begin(cx);
                cx.notify();
            })
        })
        .detach();
    }

    /// The person wants to see its pictures, whoever learns of it.
    pub fn show_pictures(&mut self, cx: &mut Context<Self>) {
        let Of::Mail(mail) = self.of else { return };
        let session = Account::session(cx);
        if let Some(about) = &mut self.about {
            about.holds_back = false;
        }
        let shown = online(cx, async move { session.show_mail_pictures(mail).await });
        cx.spawn(async move |this, cx| {
            let shown = shown.await.is_ok();
            this.update(cx, |this, cx| {
                if shown {
                    this.load_pictures(cx);
                } else if let Some(about) = &mut this.about {
                    about.holds_back = true;
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    pub fn holds_back(&self) -> bool {
        self.about.as_ref().is_some_and(|about| about.holds_back)
    }

    /// Who would have liked to know that somebody reads this.
    pub fn trackers(&self) -> &[String] {
        self.about.as_ref().map_or(&[], |about| &about.trackers)
    }

    /// Whether its words should stand there until it can be seen. The hub may have to get it from the mail service first.
    pub fn needs_words(&self) -> bool {
        !self.is_sheet && self.is_slow && self.pieces.is_empty()
    }

    pub fn has_earlier(&self) -> bool {
        self.about.as_ref().is_some_and(|about| about.has_earlier)
    }

    pub fn show_earlier(&mut self, shows: bool, cx: &mut Context<Self>) {
        self.shows_earlier = shows;
        cx.notify();
    }

    /// Whether it has paper of its own now.
    pub fn is_sheet(&self, cx: &App) -> bool {
        self.is_sheet || self.is_bright && cx.style().dark
    }

    pub fn set_bright(&mut self, is_bright: bool, cx: &mut Context<Self>) {
        self.is_bright = is_bright;
        cx.notify();
    }

    fn hear(&mut self, heard: Heard, cx: &mut Context<Self>) {
        let said = match heard {
            Heard::Piece(number, image) => {
                if self.pieces.is_empty() {
                    self.coming = None;
                    cx.emit(Did::Shown);
                }
                if let Some(old) = self.pieces.insert(number, image) {
                    cx.drop_image(old, None);
                }
                return cx.notify();
            }
            Heard::Said(said) => said,
        };
        match said {
            // Made into a picture already.
            Said::Piece(_) => {}
            Said::Height(height) => {
                self.height = Some(height);
                let count = self.look.as_ref().map_or(0, |look| ((height * look.scale).ceil() as u32).div_ceil(PIECE));
                // What somebody sees stays until the new pieces are there.
                for image in self.pieces.split_off(&count).into_values() {
                    cx.drop_image(image, None);
                }
            }
            Said::Gone(number) => {
                if let Some(old) = self.pieces.remove(&number) {
                    cx.drop_image(old, None);
                }
            }
            Said::Over(over) => {
                if over.link != self.over.link {
                    let to = over.link.as_ref().map(|link| link.address.clone().into());
                    cx.emit(Did::Over(to));
                }
                self.over = over;
            }
            Said::Selected(text) => self.selected = text,
            Said::Failed => self.fail(cx),
        }
        cx.notify();
    }

    fn fail(&mut self, cx: &mut Context<Self>) {
        self.coming = None;
        cx.emit(Did::Failed);
    }

    // The pointer and keys

    fn at(&self, position: Point<Pixels>) -> (f32, f32) {
        let at = position - self.place.origin;
        (at.x.as_f32(), at.y.as_f32())
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let (x, y) = self.at(event.position);
        if let Some(page) = &self.page {
            page.press(x, y, event.click_count);
        }
        self.pressed = Some((event.position, event.click_count > 1));
        cx.stop_propagation();
    }

    /// The pointer is somewhere, or the page moved below it.
    fn moved(&mut self, pointer: Point<Pixels>, is_over: bool) {
        let Some(page) = &self.page else { return };
        let (x, y) = self.at(pointer);
        if let Some((from, has_moved)) = &mut self.pressed {
            let way = pointer - *from;
            *has_moved |= way.x.as_f32().hypot(way.y.as_f32()) > STILL;
            if *has_moved {
                return page.drag(x, y);
            }
        }
        let at = is_over.then_some((x, y));
        if at != self.pointed {
            self.pointed = at;
            let (x, y) = at.unwrap_or((-1., -1.));
            page.point(x, y);
        }
    }

    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, has_moved)) = self.pressed.take() else { return };
        if let Some(link) = self.over.link.as_ref().filter(|_| !has_moved) {
            follow(&link.words, &link.address, &self.sender, window, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if !key.modifiers.secondary(cx) {
            return;
        }
        match (key.key.as_str(), &self.page) {
            ("c", _) if !self.selected.is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.selected.clone()));
            }
            ("a", Some(page)) => page.select_all(),
            _ => return,
        }
        cx.stop_propagation();
    }

    // Drawing

    /// What it is drawn on, and what is behind that.
    fn paper(&self, cx: &App) -> (Paper, Hsla) {
        let style = cx.style();
        let c = &style.colors;
        let night = c.on_pane(c.card);
        match (self.is_sheet(cx), style.dark && !self.is_bright) {
            (true, true) => (Paper::Toned(rgb(night)), night),
            (true, false) => (Paper::White, gpui_kit::white()),
            (false, _) => (Paper::Clear(rgb(c.on_pane(c.pane))), gpui_kit::transparent_black()),
        }
    }

    /// How it should look now in a place of this width.
    fn wanted(&self, width: f32, scale: f32, cx: &App) -> Look {
        let style = cx.style();
        let metrics = &style.metrics;
        let reading = Reading {
            size: metrics.reading.size.as_f32(),
            small: small_letters(&style.reading_font, metrics.reading.size, cx).into(),
            line: metrics.measure.as_f32(),
            font: cx.global::<ReadingFont>().name.as_ref().map(|name| Arc::from(name.as_ref())),
            link: rgb(style.colors.accent_text),
        };
        let paper = self.paper(cx).0;
        Look { width, scale, text: metrics.text, reading, paper, hides_earlier: !self.shows_earlier }
    }

    fn has_look(&mut self, look: Look) {
        if let Some(page) = self.page.as_ref().filter(|_| self.look.as_ref() != Some(&look)) {
            self.look = Some(look.clone());
            page.look(look);
        }
    }

    /// Draws it for the room that the last one had, so that it is there when somebody sees the mail.
    fn begin(&mut self, cx: &mut Context<Self>) {
        let is_sheet = self.is_sheet(cx);
        let room = cx.default_global::<Room>();
        let Some((width, scale)) = (if is_sheet { room.sheet } else { room.clear }).filter(|_| self.look.is_none())
        else {
            // Then it has to have a place first.
            self.coming = None;
            return;
        };
        self.has_look(self.wanted(width, scale, cx));
        if let Some(page) = &self.page {
            page.show(FIRST);
        }
    }

    /// Tells the page how it should look now, as far as this place lets it, and what of it somebody sees.
    fn fit(&mut self, place: Bounds<Pixels>, seen: Bounds<Pixels>, scale: f32, cx: &mut App) {
        self.place = place;
        let width = place.size.width.as_f32().max(80.);
        let is_sheet = self.is_sheet(cx);
        if let Of::Mail(_) = self.of {
            let room = cx.default_global::<Room>();
            *(if is_sheet { &mut room.sheet } else { &mut room.clear }) = Some((width, scale));
        }
        if self.waits {
            return;
        }
        self.has_look(self.wanted(width, scale, cx));
        let Some(page) = &self.page else { return };
        let seen = place.intersect(&seen);
        let top = (seen.origin.y - place.origin.y).as_f32();
        let shown = top..top + seen.size.height.as_f32().max(1.);
        if self.shown != shown && seen.size.height > px(0.) || self.pieces.is_empty() {
            self.shown = shown.clone();
            page.show(shown);
        }
    }

    fn paint(&self, place: Bounds<Pixels>, scale: f32, radius: Pixels, window: &mut Window) {
        let last = self.pieces.keys().last().copied();
        let high = px(PIECE as f32 / scale);
        for (number, image) in &self.pieces {
            let all = image.size(0);
            let from = place.origin + point(px(0.), high * *number as f32);
            let all = size(px(all.width.0 as f32 / scale), px(all.height.0 as f32 / scale));
            let (first, last) = (*number == 0, Some(*number) == last);
            let round = |is_end: bool| if is_end { radius } else { px(0.) };
            let corners = Corners {
                top_left: round(first),
                top_right: round(first),
                bottom_left: round(last),
                bottom_right: round(last),
            };
            let bounds = Bounds::new(from, all);
            if let Err(error) = window.paint_image(bounds, bounds, corners, image.clone(), 0, false) {
                tracing::warn!("A piece of a page is not shown: {error}");
            }
        }
    }
}

/// The page with everything in it, for a browser. It reaches nowhere from there either.
pub async fn whole(session: &Session, mail: Uuid) -> Result<String, hub_client::Error> {
    let page = session.mail_page(mail).await?;
    let mut pictures = Vec::new();
    for number in 0..page.pictures {
        pictures.push(session.mail_picture(mail, number).await.unwrap_or_default());
    }
    Ok(with_pictures(&page.html, &pictures))
}

fn with_pictures(html: &str, pictures: &[Vec<u8>]) -> String {
    let mut whole = String::from(
        "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
         img-src data:; style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'\"><meta name=\"referrer\" \
         content=\"no-referrer\">",
    );
    let mut parts = html.split("picture:");
    whole.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let (number, rest) = part.split_at(part.find(|c: char| !c.is_ascii_digit()).unwrap_or(part.len()));
        // The words of an email can say the same.
        let is_address = whole.ends_with("=\"") || whole.ends_with("url(");
        match number.parse::<usize>().ok().and_then(|number| pictures.get(number)).filter(|_| is_address) {
            // A browser looks at the picture itself to learn what kind it is.
            Some(picture) => whole += &format!("data:image/png;base64,{}", BASE64.encode(picture)),
            None => whole += &format!("picture:{number}"),
        }
        whole.push_str(rest);
    }
    whole
}

impl Render for Designed {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let is_sheet = self.is_sheet(cx);
        let ground = self.paper(cx).1;
        let radius = if is_sheet { RADIUS } else { px(0.) };
        let hidden = self.holds_back().then(|| {
            let show = Button::new("show-pictures", "Show pictures")
                .icon(Icon::Named("image"))
                .on_click(cx.listener(|this, _, _, cx| this.show_pictures(cx)));
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .pb(px(10.))
                .child(show)
                .child(div().text_caption(&style).child("The sender may see that you opened the email."))
        });
        let waiting = (is_sheet && self.height.is_none() && self.is_slow).then(|| {
            div().absolute().inset_0().flex().items_center().justify_center().child(progress_ring(
                "designed",
                px(18.),
                cx,
            ))
        });
        let this = cx.entity();
        let page = canvas(
            |place, window, _| window.insert_hitbox(place, HitboxBehavior::Normal),
            move |place, area, window, cx| {
                let scale = window.scale_factor();
                let seen = window.content_mask().bounds;
                let (pointer, is_over) = (window.mouse_position(), area.is_hovered(window));
                this.update(cx, |this, cx| {
                    let has_moved = this.place != place;
                    this.fit(place, seen, scale, cx);
                    if has_moved {
                        this.moved(pointer, is_over);
                    }
                });
                this.read(cx).paint(place, scale, radius, window);
                let on_move = this.downgrade();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    let _ = on_move.update(cx, |this, _| {
                        if phase.bubble() {
                            this.moved(event.position, area.is_hovered(window));
                        }
                    });
                });
                let on_up = this.downgrade();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                    let _ = on_up.update(cx, |this, cx| {
                        if phase.bubble() {
                            this.let_go(window, cx);
                        }
                    });
                });
            },
        );
        let cursor = match &self.over {
            Over { link: Some(_), .. } => CursorStyle::PointingHand,
            Over { is_text: true, .. } => CursorStyle::IBeam,
            _ => CursorStyle::Arrow,
        };
        let height = match self.height {
            _ if self.needs_words() => px(0.),
            Some(height) => px(height),
            None => px(if is_sheet { 160. } else { 40. }),
        };
        let sheet = div()
            .id(SharedString::from(format!("designed-{:?}", self.of)))
            .role(Role::Document)
            .aria_label(self.words.clone())
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .h(height)
            .rounded(radius)
            .bg(ground)
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_key_down(cx.listener(Self::on_key))
            .children(waiting)
            .child(page.size_full());
        let frame = div().when(is_sheet, |this| this.rounded(RADIUS).border_1().border_color(c.edge)).child(sheet);
        div().w_full().children(hidden).child(frame)
    }
}

/// Nothing stands for a page that is not there.
pub fn trackers_said(trackers: &[String]) -> Option<SharedString> {
    let names = trackers.join(", ");
    match trackers.len() {
        0 => None,
        1 => Some(format!("Tracker blocked: {names}").into()),
        count => Some(format!("{count} trackers blocked: {names}").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::with_pictures;

    #[test]
    fn a_browser_gets_all_of_it_and_reaches_nowhere() {
        let whole = with_pictures(
            "<img src=\"picture:1\"><p style=\"background:url(picture:0)\">picture:1",
            &[vec![1], vec![2]],
        );
        assert!(whole.contains("base64,Ag==\"") && whole.contains("base64,AQ==)") && whole.ends_with(">picture:1"));
        assert!(whole.contains("default-src 'none'"));
    }
}
