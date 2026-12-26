//! One program and its view.

use std::{
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyEntity, AnyWeakEntity, AnyWindowHandle, App, Bounds, ClickEvent, Context, EventEmitter, FocusHandle,
    Hitbox, HitboxBehavior, KeyDownEvent, KeyUpEvent, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent,
    MouseExitEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, RenderImage, ScrollDelta, ScrollEvent,
    SharedString, Subscription, Task, WeakEntity, Window, canvas, div, img, point, px,
};
use hub_app::{Account, online, own_folder};
use hub_browser::{BrowserError, Held, MouseButton as Pressed, Press, Sealed, Size, in_browsers};
use hub_client::protocol::screens::{Act, OnDevice, ShowProgram};
use hub_sealed::{Begin, Said, Tell, Theme, Under, addresses};
use hub_tasks::Instant;
use hub_ui::{ActiveStyle, Button, Icon, OnGlass, Style, StyledText, glass, motion::Appears, progress_ring};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{
    engine::{self, Bring, Started, Wanted},
    large,
    pointer::{cursor, takes_wheel},
    running::Running,
    still,
};

/// How often it is asked whether it still runs, and whether anybody can see it.
const BEAT: Duration = Duration::from_secs(1);
/// Nobody has seen it for this long, so it stops until somebody does.
const UNSEEN: Duration = Duration::from_secs(3);
/// A program that says nothing for this long hangs. A slow computer can take a few seconds to begin.
const HANGS: Duration = Duration::from_secs(9);
/// What a program does so shortly after somebody has pressed something in it is what they wanted.
const BY_HAND: Duration = Duration::from_secs(3);
/// The page is laid out anew once its place keeps its size for so long, and not at every step while a window grows.
const SETTLED: Duration = Duration::from_millis(120);
/// While somebody scrolls past, they are not stopped by what gets under the pointer.
const SCROLLS_PAST: Duration = Duration::from_millis(280);
/// So many times it can do something at once, and then once in this time.
const AT_ONCE: f32 = 12.;
const THEN: Duration = Duration::from_millis(700);

/// How far its tools stand out at the top.
const TOOLS: Pixels = px(15.);

/// How tall it is until it has said so.
const USUAL_HEIGHT: f32 = 180.;
const LEAST_HEIGHT: f32 = 40.;
const MOST_HEIGHT: f32 = 2400.;

/// Something a program wants from whatever it is part of.
pub enum Event {
    /// It starts from the beginning.
    Began,
    /// It needs another height.
    Grown,
    /// To do one of the acts that it was given. Say what came of it with [`Runner::done`].
    Act {
        number: u64,
        act: Act,
        values: Map<String, Value>,
        /// Somebody has just pressed something in it. Without that, it asks nobody for anything.
        by_hand: bool,
        /// Where somebody uses it.
        window: AnyWindowHandle,
    },
    /// To find this again the next time, as JSON.
    Keep(String),
    /// Something in it doesn't work, in words for the AI.
    Broke(String),
}

impl EventEmitter<Event> for Runner {}

enum Stage {
    /// It begins as soon as somebody can see it.
    New,
    /// It begins once somebody says so.
    Waits,
    Begins,
    Runs,
    /// This device can't run it, and shows a picture. `why` says what helps.
    Still {
        why: &'static str,
        has_none: bool,
    },
    Failed(SharedString),
}

/// Where it is on the screen, since it was drawn the last time.
#[derive(Clone, Copy)]
struct Place {
    bounds: Bounds<Pixels>,
    scale: f32,
    window: AnyWindowHandle,
}

pub struct Runner {
    piece: OnDevice,
    /// The colors and the text size of the app.
    theme: fn(&App) -> Theme,
    /// What it belongs to, which also has to be there while it is in a window of its own.
    owner: Option<AnyWeakEntity>,
    stage: Stage,
    sealed: Option<Sealed>,
    picture: Option<Arc<RenderImage>>,
    place: Option<Place>,
    /// When somebody could see it last.
    seen: Instant,
    rests: bool,
    is_large: bool,
    told: Theme,
    /// How tall what is in it is.
    tall: Option<f32>,
    under: Under,
    /// Where the pointer was pressed down, until it is let go.
    held: Option<Pressed>,
    /// The pointer is over it or over its tools, which stand out at the top.
    is_near: bool,
    focus: FocusHandle,
    modifiers: Modifiers,
    /// When somebody has pressed something in it.
    used: Option<Instant>,
    scrolled_past: Option<Instant>,
    /// How often it can still do something, and since when.
    may_do: (f32, Instant),
    /// When it was asked whether it is there, if it hasn't answered.
    asked: Option<Instant>,
    is_stuck: bool,
    fits: Option<(Size, Task<()>)>,
    works: Option<Task<()>>,
    /// The photos and files that it may load.
    files: Arc<RwLock<Vec<Uuid>>>,
    /// The picture that it shows instead, or that is on its way.
    still: Option<(still::Kind, Task<()>)>,
    _blurs: Option<Subscription>,
}

impl Runner {
    pub fn new(piece: OnDevice, theme: fn(&App) -> Theme, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let Some(picture) = this.picture.take() {
                cx.drop_image(picture, None);
            }
        })
        .detach();
        Self {
            stage: if piece.waits { Stage::Waits } else { Stage::New },
            files: Arc::new(RwLock::new(piece.files.clone())),
            piece,
            theme,
            owner: None,
            sealed: None,
            picture: None,
            place: None,
            seen: Instant::now(),
            rests: false,
            is_large: false,
            told: Theme::default(),
            tall: None,
            under: Under::default(),
            held: None,
            is_near: false,
            focus: cx.focus_handle(),
            modifiers: Modifiers::default(),
            used: None,
            scrolled_past: None,
            may_do: (AT_ONCE, Instant::now()),
            asked: None,
            is_stuck: false,
            fits: None,
            works: None,
            still: None,
            _blurs: None,
        }
    }

    /// Keeps this while the program is in a window of its own.
    pub fn belongs_to<T: 'static>(&mut self, owner: &WeakEntity<T>) {
        self.owner = Some(owner.clone().into());
    }

    pub(crate) fn owner(&self) -> Option<AnyEntity> {
        self.owner.as_ref()?.upgrade()
    }

    pub fn id(&self) -> &str {
        &self.piece.id
    }

    pub fn has_files(&self) -> bool {
        !self.piece.files.is_empty()
    }

    /// Short enough for a window.
    pub fn title(&self) -> String {
        const LONGEST: usize = 48;
        let about = self.piece.about.lines().next().unwrap_or_default();
        let first = about.split(['.', ':']).next().unwrap_or_default().trim();
        match first.char_indices().nth(LONGEST) {
            Some((end, _)) => format!("{}…", first[..end].trim_end()),
            None if first.is_empty() => "Program".into(),
            None => first.into(),
        }
    }

    /// The program as the hub has it now. It goes on, unless it is another one.
    pub fn update(&mut self, piece: &OnDevice, cx: &mut Context<Self>) {
        if self.piece == *piece {
            return;
        }
        let names = |piece: &OnDevice| piece.acts.iter().map(|act| act.name.clone()).collect::<Vec<_>>();
        let is_other = self.piece.page != piece.page
            || self.piece.libraries != piece.libraries
            || names(&self.piece) != names(piece);
        let has_other_data = self.piece.data != piece.data || self.piece.files != piece.files;
        self.piece = piece.clone();
        self.files.write().unwrap_or_else(PoisonError::into_inner).clone_from(&piece.files);
        if is_other {
            self.begin_again(cx);
        } else if has_other_data && let Some(sealed) = &self.sealed {
            sealed.tell(&Tell::Data { data: read(&piece.data), files: addresses(&piece.files) });
        } else if has_other_data {
            self.still = None;
        }
        cx.notify();
    }

    /// What came of something that it asked for.
    pub fn done(&self, number: u64, ok: bool, said: Option<String>) {
        if let Some(sealed) = &self.sealed {
            sealed.tell(&Tell::Done { number, ok, said });
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.works.is_some()
    }

    pub(crate) fn rests(&self) -> bool {
        self.rests
    }

    /// Enough to see all of it, in the shape that it is made for.
    pub(crate) fn size_of_window(&self) -> (f32, f32) {
        const WIDTH: f32 = 960.;
        let height = match (self.piece.ratio, self.tall) {
            (Some(ratio), _) => WIDTH / ratio.max(0.01),
            (None, Some(tall)) => tall,
            (None, None) => 700.,
        };
        (WIDTH, height.clamp(320., 760.))
    }

    pub(crate) fn set_large(&mut self, is_large: bool, cx: &mut Context<Self>) {
        self.is_large = is_large;
        self.place = None;
        cx.notify();
    }

    /// Ends it, but what it showed stays. It begins anew when somebody can see it.
    fn end(&mut self, cx: &mut Context<Self>) {
        (self.sealed, self.works, self.fits, self.still) = (None, None, None, None);
        (self.rests, self.is_stuck, self.asked, self.held) = (false, false, None, None);
        self.under = Under::default();
        self.stage = Stage::New;
        cx.notify();
    }

    fn begin_again(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.stage, Stage::Waits) {
            self.end(cx);
        }
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        let Some(place) = self.place else { return };
        if let Some(why) = still::why() {
            self.stage = Stage::Still { why, has_none: false };
            return self.show_still(cx);
        }
        self.stage = Stage::Begins;
        cx.emit(Event::Began);
        let all = Running::all(cx);
        for other in all.read(cx).too_many(&cx.weak_entity(), cx) {
            other.update(cx, |other, cx| other.end(cx));
        }
        self.told = (self.theme)(cx);
        let begin = Begin {
            page: self.piece.page.clone(),
            data: read(&self.piece.data),
            kept: read(&self.piece.kept),
            acts: self.piece.acts.iter().map(|act| act.name.clone()).collect(),
            theme: self.told.clone(),
            libraries: self.piece.libraries.clone(),
            files: self.piece.files.iter().map(Uuid::to_string).collect(),
            is_tall: self.is_as_tall_as_needed(),
        };
        let browsers = all.read(cx).browsers.clone().sharp(place.scale);
        let session = Account::session(cx);
        let files = self.files.clone();
        let bring: Bring = Arc::new(move |wanted| {
            let session = session.clone();
            // It can ask for whatever it likes.
            let may_have = match &wanted {
                Wanted::Library(_) => true,
                Wanted::File(id) => files.read().unwrap_or_else(PoisonError::into_inner).contains(id),
            };
            Box::pin(async move {
                let file = match &wanted {
                    _ if !may_have => return None,
                    Wanted::Library(place) => session.library(place).await,
                    Wanted::File(id) => session.file_for_program(*id).await.map(Into::into),
                };
                file.inspect_err(|error| tracing::warn!(%error, ?wanted, "a program doesn't get a file")).ok()
            })
        });
        let libraries = own_folder(cx).map(|own| own.join("libraries"));
        let started = online(cx, engine::start(browsers, begin, page_size(place.bounds), bring, libraries));
        self.works = Some(cx.spawn(async move |this, cx| {
            let Started { sealed, mut said, mut pictures } = match started.await {
                Ok(started) => started,
                Err(error) => return drop(this.update(cx, |this, cx| this.fail(&error, cx))),
            };
            let begun = this.update(cx, |this, cx| {
                this.sealed = Some(sealed);
                this.stage = Stage::Runs;
                this.fit(cx);
            });
            if begun.is_err() {
                return;
            }
            let mut beat = cx.background_executor().timer(BEAT);
            loop {
                let told = tokio::select! {
                    said = said.recv() => match said {
                        Some(said) => this.update(cx, |this, cx| this.hear(said, cx)),
                        None => return drop(this.update(cx, |this, cx| this.fail(&BrowserError::Gone, cx))),
                    },
                    changed = pictures.changed() => match changed {
                        Ok(()) => {
                            let picture = pictures.borrow_and_update().clone();
                            this.update(cx, |this, cx| this.show(picture, cx))
                        }
                        Err(_) => return drop(this.update(cx, |this, cx| this.fail(&BrowserError::Gone, cx))),
                    },
                    () = &mut beat => {
                        beat = cx.background_executor().timer(BEAT);
                        this.update(cx, |this, cx| this.beat(cx))
                    }
                };
                if told.is_err() {
                    return;
                }
            }
        }));
        cx.notify();
    }

    /// Has the hub take a picture of it, if there is none yet that fits.
    fn show_still(&mut self, cx: &mut Context<Self>) {
        let Some(Place { bounds, scale, .. }) = self.place else { return };
        let (size, theme) = (page_size(bounds), (self.theme)(cx));
        let height = Some(size.height).filter(|_| !self.is_as_tall_as_needed());
        let kind = still::Kind { width: size.width, height, scale, theme: theme.clone() };
        if self.still.as_ref().is_some_and(|(there, _)| *there == kind) {
            return;
        }
        let wanted = ShowProgram {
            program: self.piece.clone(),
            width: size.width as f32,
            height: size.height as f32,
            scale,
            theme: serde_json::to_value(theme).unwrap_or_default(),
        };
        let shows = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLED).await;
            let taken = this.update(cx, |_, cx| online(cx, still::picture(Account::session(cx), wanted)));
            let Ok(taken) = taken else { return };
            let picture = taken.await;
            let _ = this.update(cx, |this, cx| {
                if let Stage::Still { has_none, .. } = &mut this.stage {
                    *has_none = picture.is_none();
                }
                if let (Some(picture), true) = (&picture, this.is_as_tall_as_needed()) {
                    this.tall = Some((picture.size(0).height.0 as f32 / scale).clamp(LEAST_HEIGHT, MOST_HEIGHT));
                    cx.emit(Event::Grown);
                }
                this.show(picture, cx);
                cx.notify();
            });
        });
        self.still = Some((kind, shows));
    }

    fn fail(&mut self, error: &BrowserError, cx: &mut Context<Self>) {
        tracing::warn!(%error, "a program doesn't run");
        self.end(cx);
        self.stage = Stage::Failed(match error {
            BrowserError::Missing => "Install Google Chrome or Microsoft Edge to use this".into(),
            _ => "This stopped running".into(),
        });
    }

    fn show(&mut self, picture: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let Some(picture) = picture else { return };
        if let Some(old) = self.picture.replace(picture) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    fn hear(&mut self, said: Said, cx: &mut Context<Self>) {
        // Whatever it says, it is still there.
        self.asked = None;
        if std::mem::take(&mut self.is_stuck) {
            cx.notify();
        }
        match said {
            Said::Act { number, name, values } => {
                let act = self.piece.acts.iter().find(|act| act.name == name).map(|act| act.act.clone());
                let (Some(act), Some(place)) = (act, self.place) else { return };
                if !self.may_do_more() {
                    return self.done(number, false, Some("Too often. Wait a moment".into()));
                }
                let by_hand = self.used.is_some_and(|used| used.elapsed() < BY_HAND);
                cx.emit(Event::Act { number, act, values, by_hand, window: place.window });
            }
            Said::Keep { value } => cx.emit(Event::Keep(value.to_string())),
            Said::Broke { problem } => {
                tracing::warn!(problem, "a program has an error");
                cx.emit(Event::Broke(problem));
            }
            Said::Note { text } => tracing::debug!(text, "a program says something"),
            Said::Tall { height } => {
                let height = height.clamp(LEAST_HEIGHT, MOST_HEIGHT);
                if self.tall.is_none_or(|tall| (tall - height).abs() >= 0.5) {
                    self.tall = Some(height);
                    cx.emit(Event::Grown);
                    cx.notify();
                }
            }
            Said::Under(under) => {
                if self.under.cursor != under.cursor {
                    cx.notify();
                }
                self.under = under;
            }
            Said::Ready | Said::Here { .. } => {}
        }
    }

    /// A program can't flood the hub or whoever uses it.
    fn may_do_more(&mut self) -> bool {
        let (left, since) = self.may_do;
        let left = (left + since.elapsed().as_secs_f32() / THEN.as_secs_f32()).min(AT_ONCE);
        let may = left >= 1.;
        self.may_do = (if may { left - 1. } else { left }, Instant::now());
        may
    }

    fn beat(&mut self, cx: &mut Context<Self>) {
        if self.rests {
            return;
        }
        if self.seen.elapsed() > UNSEEN {
            self.rests = true;
            self.asked = None;
            if let Some(sealed) = &self.sealed {
                sealed.rest(true);
            }
            return;
        }
        match self.asked {
            Some(asked) if asked.elapsed() > HANGS => {
                if !std::mem::replace(&mut self.is_stuck, true) {
                    cx.notify();
                }
            }
            Some(_) => {}
            None => {
                if let Some(sealed) = &self.sealed {
                    sealed.ask();
                    self.asked = Some(Instant::now());
                }
            }
        }
        // It is drawn if it is still somewhere, and that is how it knows.
        if self.seen.elapsed() >= BEAT / 2 {
            cx.notify();
        }
    }

    /// It is drawn here now.
    fn placed(&mut self, place: Place, is_seen: bool, cx: &mut Context<Self>) {
        self.place = Some(place);
        if !is_seen {
            return;
        }
        self.seen = Instant::now();
        let this = cx.weak_entity();
        Running::all(cx).update(cx, |all, _| all.seen(this));
        if std::mem::take(&mut self.rests)
            && let Some(sealed) = &self.sealed
        {
            sealed.rest(false);
        }
        match self.stage {
            Stage::New => self.begin(cx),
            Stage::Still { .. } => self.show_still(cx),
            _ => self.fit(cx),
        }
        let theme = (self.theme)(cx);
        if theme != self.told
            && let Some(sealed) = &self.sealed
        {
            self.told = theme.clone();
            sealed.tell(&Tell::theme(theme));
        }
    }

    /// Lets the page have the size of its place.
    fn fit(&mut self, cx: &mut Context<Self>) {
        let (Some(place), Some(sealed)) = (self.place, &self.sealed) else { return };
        let (view, size) = (sealed.view().clone(), page_size(place.bounds));
        if view.size() == size {
            self.fits = None;
        } else if self.fits.as_ref().is_none_or(|(to, _)| *to != size) {
            let fits = cx.spawn(async move |_, cx| {
                cx.background_executor().timer(SETTLED).await;
                view.set_size(size);
            });
            self.fits = Some((size, fits));
        }
    }

    fn is_as_tall_as_needed(&self) -> bool {
        self.piece.ratio.is_none() && self.piece.height.is_none()
    }

    /// Where something in the window is in the page.
    fn at(&self, position: Point<Pixels>) -> (f32, f32) {
        let origin = self.place.map_or_else(Point::default, |place| place.bounds.origin);
        let there = position - origin;
        (there.x.as_f32(), there.y.as_f32())
    }

    fn moved(&mut self, event: &MouseMoveEvent, is_over: bool, cx: &mut Context<Self>) {
        let is_at_tools = self.place.is_some_and(|Place { bounds, .. }| {
            let top =
                Bounds::from_corners(bounds.origin - point(px(0.), TOOLS), bounds.top_right() + point(px(0.), TOOLS));
            self.is_near && top.contains(&event.position)
        });
        self.set_near(is_over || is_at_tools, cx);
        let Some(sealed) = &self.sealed else { return };
        // Whoever has pressed something can go on outside, as with any slider.
        if is_over || self.held.is_some() {
            sealed.view().point(self.at(event.position), self.held == Some(Pressed::Left));
        } else if self.under != Under::default() {
            // Nothing in it is lit up any more.
            sealed.view().point((-1., -1.), false);
            self.under = Under::default();
        }
    }

    fn set_near(&mut self, is_near: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_near, is_near) != is_near {
            cx.notify();
        }
    }

    fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(button) = button(event.button) else { return };
        window.focus(&self.focus, cx);
        self.used = Some(Instant::now());
        self.held = Some(button);
        if let Some(sealed) = &self.sealed {
            sealed.view().press_with(button, Press::Down, self.at(event.position), event.click_count);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn let_go(&mut self, event: &MouseUpEvent) {
        let Some(button) = button(event.button).filter(|button| self.held == Some(*button)) else { return };
        self.held = None;
        self.used = Some(Instant::now());
        if let Some(sealed) = &self.sealed {
            sealed.view().press_with(button, Press::Up, self.at(event.position), event.click_count);
        }
    }

    fn scrolled(&mut self, event: &ScrollEvent, window: &Window, cx: &mut Context<Self>) {
        let Some(sealed) = &self.sealed else { return };
        let by = match event.delta {
            ScrollDelta::Pixels(by) => (by.x.as_f32(), by.y.as_f32()),
            ScrollDelta::Lines(by) => (by.x * 40., by.y * 40.),
            ScrollDelta::Pages(by) => (by.x * 600., by.y * 600.),
        };
        let is_used = self.is_large || self.focus.is_focused(window);
        let goes_past = self.scrolled_past.is_some_and(|since| since.elapsed() < SCROLLS_PAST);
        if goes_past || !takes_wheel(&self.under, by.1, is_used) {
            self.scrolled_past = Some(Instant::now());
            return;
        }
        sealed.view().scroll(self.at(event.position), by);
        cx.stop_propagation();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sealed) = &self.sealed else { return };
        let stroke = &event.keystroke;
        let (view, is_shortcut) = (sealed.view(), stroke.modifiers.secondary(cx));
        if is_shortcut && stroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                view.write(&text);
            }
            return cx.stop_propagation();
        }
        // The app's own shortcuts still work.
        if is_shortcut && !matches!(&*stroke.key, "a" | "z" | "y" | "left" | "right" | "backspace") {
            return;
        }
        let (key, text) = in_browsers(&stroke.key, stroke.key_char.as_deref().filter(|_| !is_shortcut));
        if event.is_held {
            view.key_again(key, text, held(stroke.modifiers));
        } else {
            view.key(key, text, held(stroke.modifiers), Press::Down);
        }
        self.used = Some(Instant::now());
        cx.stop_propagation();
        // Otherwise nobody without a mouse would get out of it.
        if stroke.key == "escape" && !self.is_large {
            window.blur(cx);
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent) {
        let Some(sealed) = &self.sealed else { return };
        let stroke = &event.keystroke;
        let (key, text) = in_browsers(&stroke.key, stroke.key_char.as_deref());
        sealed.view().key(key, text, held(stroke.modifiers), Press::Up);
    }

    /// Shift and the like are keys to a game.
    fn modifiers_changed(&mut self, now: Modifiers) {
        let before = std::mem::replace(&mut self.modifiers, now);
        let Some(sealed) = &self.sealed else { return };
        let keys = [
            ("Shift", before.shift, now.shift),
            ("Control", before.control, now.control),
            ("Alt", before.alt, now.alt),
            ("Meta", before.platform, now.platform),
        ];
        for (key, was, is) in keys {
            if was != is {
                sealed.view().key(key, None, held(now), if is { Press::Down } else { Press::Up });
            }
        }
    }

    /// The program itself, which fills its parent.
    pub(crate) fn surface(&mut self, radius: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let handle = window.window_handle();
        if self._blurs.is_none() {
            // Whoever leaves with a key down does not let go of it here.
            self._blurs = Some(cx.on_blur(&self.focus.clone(), window, |this, _, cx| {
                this.modifiers_changed(Modifiers::default());
                cx.notify();
            }));
        }
        let this = cx.entity();
        let scale = window.scale_factor();
        let area = canvas(
            move |bounds, window, cx| {
                let is_seen = window.is_visible() && {
                    let seen = window.content_mask().bounds.intersect(&bounds).size;
                    seen.width > px(1.) && seen.height > px(1.)
                };
                this.update(cx, |this, cx| this.placed(Place { bounds, scale, window: handle }, is_seen, cx));
                (window.insert_hitbox(bounds, HitboxBehavior::Normal), this.downgrade())
            },
            |_, (area, this): (Hitbox, WeakEntity<Self>), window, _| {
                let on_move = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.bubble() {
                        let is_over = area.is_hovered(window);
                        on_move.update(cx, |this, cx| this.moved(event, is_over, cx)).ok();
                    }
                });
                let on_exit = this.clone();
                window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| {
                    on_exit.update(cx, |this, cx| this.set_near(false, cx)).ok();
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() {
                        this.update(cx, |this, _| this.let_go(event)).ok();
                    }
                });
            },
        );
        let picture = self.picture.clone().map(|picture| {
            // One that is a pixel off would be scaled, which makes every letter soft.
            let drawn = picture.size(0).map(|pixels| px(pixels.0 as f32 / scale));
            let room = self.place.map_or(drawn, |place| place.bounds.size);
            let is_off = |drawn: Pixels, room: Pixels| (drawn - room).abs() < px(2.);
            let picture = img(picture).rounded(radius);
            let picture = match is_off(drawn.width, room.width) && is_off(drawn.height, room.height) {
                true => picture.w(drawn.width).h(drawn.height),
                false => picture.size_full().object_fit(ObjectFit::Fill),
            };
            div().size_full().overflow_hidden().child(picture).appears("program shows")
        });
        let is_begun =
            matches!(self.stage, Stage::New | Stage::Begins | Stage::Runs | Stage::Still { has_none: false, .. });
        let is_waiting = self.picture.is_none() && is_begun;
        let waiting = is_waiting.then(|| middle().child(progress_ring("program begins", px(20.), cx)));
        let veil = self.veil(radius, &style, cx);
        let is_there = self.sealed.is_some() && veil.is_none();
        div()
            .id("program")
            .relative()
            .size_full()
            .rounded(radius)
            .bg(style.colors.card)
            .track_focus(&self.focus)
            .when(is_there, |this| {
                this.cursor(cursor(&self.under.cursor))
                    .on_any_mouse_down(cx.listener(|this, event, window, cx| this.pressed(event, window, cx)))
                    .on_scroll(cx.listener(|this, event, window, cx| this.scrolled(event, window, cx)))
                    .on_key_down(cx.listener(|this, event, window, cx| this.key_down(event, window, cx)))
                    .on_key_up(cx.listener(|this, event, _, _| this.key_up(event)))
                    .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, _| {
                        this.modifiers_changed(event.modifiers);
                    }))
            })
            .children(picture)
            .child(area.absolute().inset_0())
            .children(waiting)
            .children(veil)
            .into_any_element()
    }

    /// What is in front of it while nobody can use it.
    fn veil(&self, radius: Pixels, style: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = &style.colors;
        let over = || middle().rounded(radius).bg(c.window.opacity(0.78)).occlude();
        let words = |text: SharedString| {
            div().max_w(px(360.)).px(px(20.)).text_center().text_body(style).text_color(c.text).child(text)
        };
        let button = |label: &'static str, icon| {
            Button::new("run", label).icon(icon).on_click(cx.listener(|this, _, _, cx| {
                this.end(cx);
                this.picture.take().inspect(|picture| cx.drop_image(picture.clone(), None));
            }))
        };
        Some(match &self.stage {
            Stage::Still { has_none: false, .. } => return None,
            Stage::Still { why, .. } => over()
                .child(words(self.piece.about.clone().into()))
                .child(div().text_caption(style).text_color(c.text_secondary).child(*why))
                .into_any_element(),
            Stage::Waits => over()
                .child(words(self.piece.about.clone().into()))
                .child(button("Run", Icon::Named("play")).primary())
                .child(div().text_caption(style).child("Made in another home"))
                .into_any_element(),
            Stage::Failed(problem) => {
                over().child(words(problem.clone())).child(button("Try again", Icon::Refresh)).into_any_element()
            }
            _ if self.is_stuck => over()
                .child(words("This isn't responding".into()))
                .child(button("Restart", Icon::Refresh))
                .into_any_element(),
            _ => return None,
        })
    }

    /// What can be done with it, over its edge, so that it covers little of the program.
    fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let restart = Button::icon_only("restart", Icon::Refresh, "Restart")
            .small()
            .on_click(cx.listener(|this, _, _, cx| this.end(cx)));
        let open = Button::icon_only("large", Icon::Apart, "Open in new window").small().on_click(open_large(cx));
        let tools = div().flex().p(px(2.)).rounded_full().on_glass(glass(px(16.)).thick(0.7));
        let tools = tools.child(restart).child(open).appears("tools of a program");
        // On the other side are the tools of whatever it is a part of, such as a page of the wiki.
        div().absolute().top(-TOOLS).left(px(12.)).child(tools)
    }
}

impl Render for Runner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.card_radius;
        // Not taller than the window, or nobody would see all of a game at once.
        let most = (window.viewport_size().height * 0.72).max(px(240.));
        let place = div().relative().w_full();
        let place = match (self.piece.ratio, self.piece.height) {
            (Some(ratio), _) => {
                let ratio = ratio.clamp(0.3, 5.);
                place.max_w(most * ratio).mx_auto().aspect_ratio(ratio)
            }
            (None, Some(height)) => place.h(px(height).clamp(px(LEAST_HEIGHT), most.max(px(420.)))),
            (None, None) => place.h(px(self.tall.unwrap_or(USUAL_HEIGHT))),
        };
        if self.is_large {
            let back = Button::new("show-window", "Show window").icon(Icon::Apart).on_click(open_large(cx));
            let words = div().text_body(&style).text_color(c.text_secondary).child("Open in another window");
            let inside = middle().rounded(radius).bg(c.subtle_hover).child(words).child(back);
            return place.child(inside).into_any_element();
        }
        let is_used = self.focus.is_focused(window) && self.sealed.is_some();
        // Whoever presses keys has to know who hears them.
        let edge = if is_used { c.accent } else { c.edge };
        let edge = div().absolute().inset_0().rounded(radius).border_1().border_color(edge);
        let has_tools = self.is_near && self.sealed.is_some() && self.held.is_none();
        let tools = has_tools.then(|| self.tools(cx));
        let surface = self.surface(radius, window, cx);
        let place = place.child(surface).child(edge).children(tools);
        let Stage::Still { why, has_none: false } = self.stage else { return place.into_any_element() };
        // Below the picture, because the program may have something to say anywhere in it.
        let words = SharedString::from(format!("This is a picture. {why}"));
        let words = div().text_caption(&style).text_color(c.text_secondary).text_center().child(words);
        div().w_full().flex().flex_col().gap(px(8.)).child(place).child(words).into_any_element()
    }
}

fn middle() -> gpui_kit::Div {
    div().absolute().inset_0().flex().flex_col().items_center().justify_center().gap(px(14.))
}

/// Something that isn't JSON is nothing.
fn read(json: &str) -> Value {
    serde_json::from_str(json).unwrap_or_default()
}

fn page_size(bounds: Bounds<Pixels>) -> Size {
    let whole = |length: Pixels| length.as_f32().round().max(1.) as u32;
    Size { width: whole(bounds.size.width), height: whole(bounds.size.height), is_phone: false }
}

fn button(button: MouseButton) -> Option<Pressed> {
    match button {
        MouseButton::Left => Some(Pressed::Left),
        MouseButton::Right => Some(Pressed::Right),
        MouseButton::Middle => Some(Pressed::Middle),
        MouseButton::Navigate(_) => None,
    }
}

fn held(modifiers: Modifiers) -> Held {
    let Modifiers { control, alt, shift, platform, .. } = modifiers;
    Held { alt, control, command: platform, shift }
}

/// The window reads the program, so the click may not hold on to it.
fn open_large(cx: &Context<Runner>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let runner = cx.entity();
    move |_, _, cx| large::open(runner.clone(), cx)
}
