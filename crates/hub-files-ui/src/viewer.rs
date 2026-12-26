//! One photo, as large as the window. It grows out of its place on the wall and goes back there.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyWindowHandle, App, Bounds, Context, CursorStyle, Div, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, KeyDownEvent, MouseButton, Pixels, Point, Role, ScrollEvent, SharedString, Task, Window, anchored,
    black, canvas, deferred, div, hsla, linear_color_stop, linear_gradient, point, px, size, transparent_black, white,
};
use hub_app::{
    Account, AddWho, FindWho, InTab, Loaded, OtherHomes, Thing, ToShare, WhoPicked, failure, on_change, online,
    seen_by_icon, seen_by_whom, share, show, words,
};
use hub_client::{
    Error, Session, Topic,
    protocol::{
        Album, Audience, Destination, Face, File, FileDetails, Location, NewTag, PreviewSize, Tag, Tagged, WallPhoto,
        Within,
        contacts::CONTACTS,
        homes::{ALBUMS, FILES},
    },
};
use hub_talk_ui::Conversation;
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, Kind, OnGlass, Picked, Scrolls, Style, StyledText, TitleBar, details_row,
    floats, glass, high, menu_at,
    motion::{Glide, Ramp, mix, spring},
    on_photo, open_menu, page_bounds, progress_ring_on, smooth, window_menu_button,
};
use jiff::tz::TimeZone;
use uuid::Uuid;

use crate::{
    PHOTOS,
    cover::{between, filling, photo},
    edit::{Editor, EditorEvent},
    files::{as_photo, habits::Habits, open_document, show_document},
    film::{self, Film, FilmEvent},
    on_home::{self, show_on_home},
    photos::out_of_the_trash,
    pick,
    pictures::{Pictures, open_elsewhere},
    portrait::choose_picture,
    slides::{Slides, can_show, is_ready},
    tile, when_where,
};

/// How long the longer side of a photo that moves is here. More than most phones record.
const LARGE: u32 = 1920;
const SHEET: f32 = 320.;
/// The row of small photos at the bottom.
const STRIP: f32 = 68.;
const SMALL: f32 = 42.;
const NEAREST: f32 = 6.;
/// The words and buttons for photos that show nearly the same.
const ALIKE: f32 = 50.;
/// How long the pointer rests on a full screen before nothing but the photo is there.
const PATIENCE: Duration = Duration::from_millis(2200);

pub enum ViewerEvent {
    /// Another photo is in view.
    Turned(Uuid),
    /// It is about to go back to its place. Call [`Viewer::land_on`].
    Closing(Uuid),
    Closed,
}

impl EventEmitter<ViewerEvent> for Viewer {}

/// A face in the photo, and who it is if somebody said so.
#[derive(Clone)]
struct Spot {
    face: Face,
    tag: Option<Tag>,
}

pub struct Viewer {
    /// It has a window of its own, instead of lying over the page it came from.
    alone: bool,
    photos: Arc<Vec<WallPhoto>>,
    index: usize,
    /// Where it was before it went into photos that show nearly the same.
    outside: Option<(Arc<Vec<WallPhoto>>, usize)>,
    /// The button under those who are in the photo.
    add_who: Entity<AddWho>,
    /// For a face that has no name yet.
    find_who: Entity<FindWho>,
    albums: Loaded<Vec<Album>>,
    details: Loaded<FileDetails>,
    /// The details are still those of the photo before.
    stale: bool,
    opened: Instant,
    opening: Ramp,
    from: Option<Bounds<Pixels>>,
    closing: Option<Ramp>,
    /// The photo before, and to which side it leaves.
    turning: Option<(Ramp, usize, f32)>,
    along: Glide,
    sheet: Glide,
    /// 1 when it has the whole screen for itself.
    full: Glide,
    /// The buttons and the small photos, which go away on a full screen.
    tools: Glide,
    /// Where the pointer was, and the wait until it has rested for long enough.
    pointer: Option<Point<Pixels>>,
    resting: Option<Task<()>>,
    habits: Entity<Habits>,
    zoom: Glide,
    /// How far the photo is moved, while it is larger than the window.
    moved: Point<Pixels>,
    grabbed: Option<Point<Pixels>>,
    /// What people say about the photo in view.
    conversation: Entity<Conversation>,
    busy: bool,
    /// The video in view, once somebody plays it.
    film: Option<Entity<Film>>,
    /// Somebody wants to see it as soon as it is known what it is.
    wants_film: bool,
    /// This one cannot be played here.
    foreign: Option<Uuid>,
    /// It is on its way to another player.
    leaving: bool,
    /// Where the hub sees faces, and in which photo.
    faces: Option<(Uuid, Vec<Face>)>,
    /// Photos of another home that were copied from here, so that nobody does it twice.
    kept: Vec<(Uuid, Audience)>,
    /// The pointer is on the photo.
    over: bool,
    /// A face somebody clicked, and where.
    asked: Option<(Spot, Point<Pixels>)>,
    trouble: Option<SharedString>,
    /// Lies over everything while somebody turns or crops the photo.
    editor: Option<Entity<Editor>>,
    /// The photos go by on their own.
    slides: Option<Slides>,
    /// The one it is in.
    window: Option<AnyWindowHandle>,
    /// Where the page is in the window. All places here are counted from there.
    origin: Point<Pixels>,
    pictures: Entity<Pictures>,
    focus: FocusHandle,
}

impl Viewer {
    pub fn new(
        photos: Arc<Vec<WallPhoto>>,
        index: usize,
        from: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let conversation = cx.new(|cx| Conversation::new(window, cx).beside());
        cx.observe(&conversation, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let habits = Habits::of(cx);
        let about = habits.read(cx).about_photos();
        let wants_film = photos[index].video && !cx.reduce_motion();
        let viewer = cx.weak_entity();
        let there = move |cx: &App| viewer.upgrade().map(|viewer| viewer.read(cx).tagged(false)).unwrap_or_default();
        let button = || Button::new("who-button", "Add a person").icon(Icon::Add).kind(Kind::Subtle);
        let tag = |this: &mut Self, who, cx: &mut Context<Self>| this.add_tag(NewTag::of(who), cx);
        let add_who = pick::who(button, Anchor::TopCenter, there, window, cx, tag);
        let find_who = cx.new(|cx| FindWho::new(window, cx));
        let name_face = |this: &mut Self,
                         _: &Entity<FindWho>,
                         WhoPicked(known): &WhoPicked,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            if let Some((Spot { face, .. }, _)) = this.asked.take() {
                this.add_tag(NewTag { face: Some(face), ..NewTag::of(pick::tagged(known)) }, cx);
            }
            window.focus(&this.focus, cx);
        };
        cx.subscribe_in(&find_who, window, name_face).detach();
        // The next ones matter too, and whether one of them moves.
        let pictures = Pictures::of(cx);
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            alone: false,
            photos,
            index,
            outside: None,
            add_who,
            find_who,
            albums: Loaded::Loading,
            details: Loaded::Loading,
            stale: false,
            opened: Instant::now(),
            opening: Ramp::now(300),
            from: from.map(|from| from - page_bounds(window, cx).origin),
            closing: None,
            turning: None,
            along: Glide::still(index as f32),
            sheet: Glide::still(f32::from(about)),
            full: Glide::still(f32::from(window.is_fullscreen())),
            tools: Glide::still(1.),
            pointer: None,
            resting: None,
            habits,
            zoom: Glide::still(1.),
            moved: Point::default(),
            grabbed: None,
            conversation,
            editor: None,
            slides: None,
            busy: false,
            film: None,
            // Whoever opens a video wants to see it.
            wants_film,
            foreign: None,
            leaving: false,
            faces: None,
            kept: Vec::new(),
            over: false,
            asked: None,
            trouble: None,
            window: Some(window.window_handle()),
            origin: page_bounds(window, cx).origin,
            pictures,
            focus,
        };
        this.load(cx);
        this.find_faces(cx);
        this.greet(cx);
        on_change(cx, &["files", "albums", "tags", "talk", CONTACTS], |this, cx| this.load(cx));
        Loaded::follow(cx, &["albums"], |this: &mut Self| &mut this.albums, async |session| session.albums().await);
        this
    }

    /// Photos in a window or tab of their own, which stay open while people go on.
    pub fn apart(photos: Arc<Vec<WallPhoto>>, index: usize) -> Option<Thing> {
        let photo = photos.get(index)?;
        let (key, title) = (key_of(photo.id), title_of(photo));
        Some(Thing::new(key, title, Icon::Photos, APART, move |window, cx| {
            Self::alone(photos.clone(), index, InTab::here(window, cx), window, cx)
        }))
    }

    fn alone(photos: Arc<Vec<WallPhoto>>, index: usize, tab: InTab, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let viewer = cx.new(|cx| Self { alone: true, ..Self::new(photos, index, None, window, cx) });
        window
            .subscribe(&viewer, cx, move |viewer, event, window, cx| match event {
                ViewerEvent::Closed => tab.close(window, cx),
                ViewerEvent::Turned(photo) => {
                    let title = title_of(&viewer.read(cx).photos[viewer.read(cx).index]);
                    tab.shows(key_of(*photo), title, Icon::Photos, window, cx);
                }
                ViewerEvent::Closing(_) => {}
            })
            .detach();
        viewer
    }

    fn go_apart(&mut self, cx: &mut Context<Self>) {
        if let Some(thing) = Self::apart(self.photos.clone(), self.index) {
            show(thing, cx);
        }
        self.close(cx);
    }

    pub fn current(&self) -> Uuid {
        self.photos[self.index].id
    }

    /// Where to go back to. Without a place it fades away.
    pub fn land_on(&mut self, place: Option<Bounds<Pixels>>) {
        self.from = place.map(|place| place - self.origin);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (session, id) = (Account::session(cx), self.current());
        let answer = online(cx, async move { session.details(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                // Somebody may have gone on to the next one by now.
                if this.current() == id {
                    this.stale = false;
                    match answer {
                        Ok(details) => {
                            this.follow_edit(&details.file, cx);
                            this.conversation.update(cx, |conversation, cx| {
                                conversation.hear(Topic::File(id), &details.talk, cx);
                            });
                            this.details = Loaded::Ready(details);
                            if std::mem::take(&mut this.wants_film) {
                                this.begin_film(cx);
                            }
                        }
                        Err(error) => this.trouble = Some(failure(&error, cx)),
                    }
                    cx.notify();
                }
            })
        })
        .detach();
    }

    /// Asks where faces are, once somebody stays with a photo.
    fn find_faces(&mut self, cx: &mut Context<Self>) {
        const STAY: Duration = Duration::from_millis(350);
        if self.photos[self.index].video || self.is_fixed() {
            return;
        }
        let (session, id) = (Account::session(cx), self.current());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STAY).await;
            let asked = this.update(cx, |this, cx| {
                (this.current() == id).then(|| online(cx, async move { session.faces(id).await }))
            });
            let Ok(Some(answer)) = asked else { return };
            // Without them, people can still be named in the list.
            let Ok(faces) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.faces = Some((id, faces));
                cx.notify();
            });
        })
        .detach();
    }

    /// The faces of the photo in view: those with a name, and those the hub sees.
    fn spots(&self) -> Vec<Spot> {
        let Some(details) = self.details.ready().filter(|_| !self.stale) else { return Vec::new() };
        let named = details.tags.iter().filter_map(|tag| Some(Spot { face: tag.tag.face?, tag: Some(tag.clone()) }));
        let mut spots: Vec<Spot> = named.collect();
        let named = spots.len();
        if let Some((_, faces)) = self.faces.as_ref().filter(|(photo, _)| *photo == self.current()) {
            for face in faces {
                let (x, y) = (face.x + face.width / 2., face.y + face.height / 2.);
                let is_inside =
                    |it: &Face| (it.x..it.x + it.width).contains(&x) && (it.y..it.y + it.height).contains(&y);
                if !spots[..named].iter().any(|spot| is_inside(&spot.face)) {
                    spots.push(Spot { face: *face, tag: None });
                }
            }
        }
        spots
    }

    /// Rings around faces while the pointer is on the photo, which is at `place`.
    fn rings(&self, place: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = spring("faces", f32::from(self.over || self.asked.is_some()), window, cx).clamp(0., 1.);
        let still = self.turning.is_none() && self.closing.is_none();
        if shown < 0.01 || !still {
            return None;
        }
        let style = cx.style();
        let rings = self.spots().into_iter().enumerate().map(|(n, spot)| {
            const AIR: f32 = 0.1;
            let face = spot.face;
            let (width, height) = (place.size.width * face.width, place.size.height * face.height);
            let words = match &spot.tag {
                Some(tag) if tag.confirmed => tag.tag.name.clone(),
                Some(tag) => format!("{}?", tag.tag.name),
                None => "Add a person".to_owned(),
            };
            let unknown = spot.tag.is_none();
            div()
                .id(("face", n))
                .group("face")
                .role(Role::Button)
                .aria_label(words.clone())
                .absolute()
                .left(place.origin.x + place.size.width * face.x - width * AIR)
                .top(place.origin.y + place.size.height * face.y - height * AIR)
                .w(width * (1. + 2. * AIR))
                .h(height * (1. + 2. * AIR))
                .rounded(px(18.).min(width * 0.3))
                .border_2()
                .border_color(faint(if unknown { 0.6 } else { 0.92 }))
                .hover(|this| this.border_color(white()).bg(faint(0.08)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if spot.tag.is_none() {
                        // Whoever is here already has a face, or is waiting for one.
                        let there = this.tagged(true);
                        this.find_who.update(cx, |find, cx| find.start(there, window, cx));
                        window.focus(&this.find_who.focus_handle(cx), cx);
                    }
                    this.asked = Some((spot.clone(), event.position() - this.origin));
                    cx.notify();
                }))
                .child(
                    // Wider than the face, so that a long name still has its middle below it.
                    div()
                        .absolute()
                        .top_full()
                        .left(px(-80.))
                        .right(px(-80.))
                        .pt(px(8.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(11.))
                                .py(px(4.))
                                .rounded_full()
                                .bg(Hsla { a: 0.68, ..black() })
                                .text_caption(&style)
                                .text_color(white())
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .when(unknown, |this| this.opacity(0.).group_hover("face", |this| this.opacity(1.)))
                                .child(words),
                        ),
                )
        });
        let rings: Vec<_> = rings.collect();
        Some(div().absolute().inset_0().opacity(shown).children(rings).into_any_element())
    }

    /// Who is in the photo, or only those of whom it is known where.
    fn tagged(&self, with_face: bool) -> Vec<Uuid> {
        let tags = self.details.ready().into_iter().flat_map(|details| &details.tags);
        tags.filter(|tag| !with_face || tag.tag.face.is_some()).map(|tag| tag.tag.who.id()).collect()
    }

    fn add_tag(&mut self, tag: NewTag, cx: &mut Context<Self>) {
        self.call(cx, async move |session: Session, id| session.add_tag(id, &tag).await.map(drop));
    }

    /// What can be said about the face somebody clicked.
    fn face_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (Spot { face, tag }, place) = self.asked.clone()?;
        let Some(tag) = tag else {
            let close = cx.listener(|this, _: &gpui_kit::MouseDownEvent, window, cx| {
                this.asked = None;
                window.focus(&this.focus, cx);
                cx.notify();
            });
            let find = floats().p(px(14.)).occlude().on_mouse_down_out(close).child(self.find_who.clone());
            let find = anchored().position(place).snap_to_window_with_margin(px(8.)).child(find);
            return Some(deferred(find).with_priority(2).into_any_element());
        };
        let mut options = Vec::new();
        let mut deeds: Vec<Result<NewTag, Uuid>> = Vec::new();
        if !tag.confirmed {
            options.push(Picked::from(format!("Yes, this is {}", tag.tag.name)).icon(Icon::Check));
            deeds.push(Ok(NewTag { face: Some(face), ..tag.tag.clone() }));
        }
        options.push(Picked::from(format!("No, this isn't {}", tag.tag.name)).icon(Icon::Close));
        deeds.push(Err(tag.id));
        let (this, closing) = (cx.entity().downgrade(), cx.entity().downgrade());
        Some(menu_at(
            place,
            &options,
            move |index, _, cx| {
                let deed = deeds[index].clone();
                let _ = this.update(cx, |this, cx| {
                    this.call(cx, async move |session: Session, id| match deed {
                        Ok(tag) => session.add_tag(id, &tag).await.map(drop),
                        Err(tag) => session.remove_tag(id, tag).await,
                    });
                });
            },
            move |_, cx| {
                let _ = closing.update(cx, |this, cx| {
                    this.asked = None;
                    cx.notify();
                });
            },
            window,
            cx,
        ))
    }

    fn turn_to(&mut self, index: usize, cx: &mut Context<Self>) {
        if index == self.index || index >= self.photos.len() || self.closing.is_some() {
            return;
        }
        let side = if index > self.index { 1. } else { -1. };
        self.turning = Some((Ramp::now(280), self.index, side));
        self.along.send(index as f32, 320, cx);
        self.index = index;
        self.zoom = Glide::still(1.);
        self.moved = Point::default();
        self.stale = true;
        self.trouble = None;
        self.asked = None;
        self.forget_film();
        self.load(cx);
        self.find_faces(cx);
        self.greet(cx);
        if let Some(slides) = &mut self.slides {
            slides.leaving = None;
            if !slides.is_paused() {
                slides.start_over(cx);
            }
        }
        if self.outside.is_none() {
            cx.emit(ViewerEvent::Turned(self.current()));
        }
        cx.notify();
    }

    /// Has the photos go by on their own, on the whole screen. `back` goes from the last one to the first.
    pub fn show_slides(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !can_show(&self.photos) {
            return;
        }
        let slides = Slides::new(back, cx);
        if self.photos[self.index].video
            && let Some(first) = slides.next(&self.photos, self.index)
        {
            self.turn_to(first, cx);
        }
        self.slides = Some(slides);
        self.zoom.send(1., 220, cx);
        if !window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.tools.send(0., 420, cx);
        cx.notify();
    }

    /// Starts them, or has them wait.
    fn toggle_slides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.slides {
            None => self.show_slides(false, window, cx),
            Some(slides) if slides.is_paused() => {
                slides.start_over(cx);
                self.tools.send(0., 420, cx);
            }
            Some(slides) => slides.pause(),
        }
        cx.notify();
    }

    pub fn is_next_slide_ready(&mut self, cx: &mut Context<Self>) -> bool {
        let next = self.slides.as_ref().and_then(|slides| slides.next(&self.photos, self.index));
        next.is_none_or(|next| self.pictures.update(cx, |pictures, cx| is_ready(&self.photos[next], pictures, cx)))
    }

    pub fn next_slide(&mut self, cx: &mut Context<Self>) {
        let before = self.index;
        let Some(next) = self.slides.as_ref().and_then(|slides| slides.next(&self.photos, before)) else { return };
        // It starts the clock again, too.
        self.turn_to(next, cx);
        self.turning = None;
        if let Some(slides) = &mut self.slides {
            slides.leaving = Some((before, Instant::now()));
        }
        // The next one can come while this one is looked at.
        self.is_next_slide_ready(cx);
    }

    /// Has other photos in view, without anything moving.
    fn change_to(&mut self, photos: Arc<Vec<WallPhoto>>, index: usize, cx: &mut Context<Self>) {
        let before = self.current();
        (self.photos, self.index) = (photos, index);
        self.along = Glide::still(index as f32);
        self.turning = None;
        self.slides = None;
        if self.current() != before {
            self.zoom = Glide::still(1.);
            self.moved = Point::default();
            self.stale = true;
            self.asked = None;
            self.forget_film();
            self.load(cx);
            self.find_faces(cx);
        }
        cx.notify();
    }

    /// Goes into the photos that show nearly the same as this one.
    fn show_alike(&mut self, cx: &mut Context<Self>) {
        let (session, id) = (Account::session(cx), self.current());
        let answer = online(cx, async move { session.photos_alike(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(alike) if this.current() == id && this.outside.is_none() => {
                    let Some(index) = alike.iter().position(|photo| photo.id == id) else { return };
                    this.outside = Some((this.photos.clone(), this.index));
                    this.change_to(Arc::new(alike), index, cx);
                }
                Ok(_) => {}
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn leave_alike(&mut self, cx: &mut Context<Self>) {
        if let Some((photos, index)) = self.outside.take() {
            self.change_to(photos, index, cx);
        }
    }

    /// Does something with the photos that show nearly the same, and then goes on with those that are left of them. The
    /// first is the best. `apart` are those that stand on their own from now on.
    fn arrange<F>(
        &mut self,
        left: Vec<WallPhoto>,
        apart: Option<WallPhoto>,
        cx: &mut Context<Self>,
        call: impl FnOnce(Session) -> F,
    ) where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let answer = online(cx, call(Account::session(cx)));
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                this.trouble = answer.as_ref().err().map(|error| failure(error, cx));
                cx.notify();
                if answer.is_err() {
                    return;
                }
                let Some((photos, index)) = &mut this.outside else { return };
                let Some(best) = left.first() else { return };
                let photos = Arc::make_mut(photos);
                photos[*index] = WallPhoto { alike: left.len() as u32 - 1, ..best.clone() };
                if let Some(apart) = apart {
                    photos.insert(*index + 1, WallPhoto { alike: 0, ..apart });
                }
                if left.len() > 1 {
                    this.change_to(Arc::new(left), 0, cx);
                } else {
                    this.leave_alike(cx);
                }
            })
        })
        .detach();
        cx.notify();
    }

    /// The photo in view, and the others that show nearly the same.
    fn this_and_others(&self) -> (WallPhoto, Vec<WallPhoto>) {
        let mut others = Vec::clone(&self.photos);
        let this = others.remove(self.index);
        (this, others)
    }

    fn choose_best(&mut self, cx: &mut Context<Self>) {
        let (best, others) = self.this_and_others();
        let id = best.id;
        let left = std::iter::once(best).chain(others).collect();
        self.arrange(left, None, cx, async move |session| session.choose_best(id).await);
    }

    fn show_alone(&mut self, cx: &mut Context<Self>) {
        let (alone, others) = self.this_and_others();
        let id = alone.id;
        self.arrange(others, Some(alone), cx, async move |session| session.show_alone(id).await);
    }

    fn keep_only_this(&mut self, cx: &mut Context<Self>) {
        let (best, others) = self.this_and_others();
        let (id, others): (Uuid, Vec<Uuid>) = (best.id, others.iter().map(|photo| photo.id).collect());
        out_of_the_trash(others.clone(), cx);
        self.arrange(vec![best], None, cx, async move |session| {
            session.choose_best(id).await?;
            for other in others {
                session.move_photo_to_trash(other).await?;
            }
            Ok(())
        });
    }

    /// What can be done with photos that show nearly the same.
    fn alike_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = style_on_photo(cx);
        let is_best = self.index == 0;
        let words = if is_best { "Top pick, shown in Photos" } else { "Similar photo" };
        let button = |id: &'static str, words: &'static str, does: fn(&mut Self, &mut Context<Self>)| {
            Button::new(id, words).disabled(self.busy).on_click(cx.listener(move |this, _, _, cx| does(this, cx)))
        };
        let bar = div()
            .occlude()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(high(44.))
            .pl(px(16.))
            .pr(px(6.))
            .rounded(px(12.))
            .bg(Hsla { a: 0.62, ..black() })
            .border_1()
            .border_color(faint(0.1))
            .child(div().pr(px(8.)).text_body(&style).whitespace_nowrap().child(words))
            .when(!is_best, |this| this.child(button("best", "Set as top pick", Self::choose_best)))
            .child(button("alone", "Remove from group", Self::show_alone))
            .child(button("only", "Keep this, delete the rest", Self::keep_only_this))
            .child(button("done", "Done", Self::leave_alike).kind(Kind::Subtle));
        on_photo(bar).into_any_element()
    }

    /// A photo that moves does so once when it comes into view, without a sound.
    fn greet(&mut self, cx: &mut Context<Self>) {
        let photo = &self.photos[self.index];
        if photo.moves && !cx.reduce_motion() {
            let id = photo.id;
            self.pictures.update(cx, |pictures, cx| pictures.play(id, LARGE, false, cx));
        }
    }

    /// With its sound, because somebody asked for it.
    fn toggle_moving(&mut self, cx: &mut Context<Self>) {
        let id = self.current();
        self.pictures.update(cx, |pictures, cx| {
            if pictures.is_aloud(id) { pictures.rest(id, cx) } else { pictures.play(id, LARGE, true, cx) }
        });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.outside.is_some() {
            return self.leave_alike(cx);
        }
        let id = self.current();
        self.pictures.update(cx, |pictures, cx| pictures.rest(id, cx));
        self.wants_film = false;
        if let Some(film) = &self.film {
            film.update(cx, Film::stop);
        }
        if self.alone {
            cx.emit(ViewerEvent::Closed);
        } else if self.closing.is_none() {
            self.closing = Some(Ramp::now(240));
            cx.emit(ViewerEvent::Closing(self.current()));
            cx.notify();
        }
    }

    /// Calls the hub about the photo in view, then shows how it is now.
    fn call<F>(&mut self, cx: &mut Context<Self>, call: impl FnOnce(Session, Uuid) -> F)
    where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let answer = online(cx, call(Account::session(cx), self.current()));
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                this.trouble = answer.err().map(|error| failure(&error, cx));
                // Changes are heard from the hub. After a failure, nothing changed and the screen may be ahead.
                if this.trouble.is_some() {
                    this.load(cx);
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Turns or crops the photo.
    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(details) = self.details.ready().filter(|_| !self.stale && !self.photos[self.index].video) else {
            return;
        };
        let (photo, edited) = (self.current(), details.edited);
        let editor = cx.new(|cx| Editor::new(photo, edited, window, cx));
        cx.subscribe_in(&editor, window, move |this, _, event: &EditorEvent, window, cx| {
            if let EditorEvent::Saved(file, previews) = event {
                this.pictures.update(cx, |pictures, cx| {
                    for (size, image) in previews {
                        pictures.exchange(photo, *size, image.clone(), cx);
                    }
                });
                this.follow_edit(file, cx);
                this.zoom = Glide::still(1.);
                this.faces = None;
                this.load(cx);
            }
            this.editor = None;
            window.focus(&this.focus, cx);
            cx.notify();
        })
        .detach();
        self.editor = Some(editor);
        cx.notify();
    }

    /// Says when and where it was taken.
    fn ask_when_and_where(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let file = self.details.ready().filter(|_| !self.stale).map(|details| &details.file);
        let place = file.and_then(|file| {
            let (latitude, longitude) = file.place?;
            Some(Location { address: file.location.clone(), latitude, longitude, country: None })
        });
        when_where::ask(&self.photos[self.index..=self.index], place, window, cx);
    }

    /// Somebody may have turned or cropped the photo, here or somewhere else.
    fn follow_edit(&mut self, file: &File, cx: &mut Context<Self>) {
        let Some(new) = as_photo(file) else { return };
        let Some(at) = self.photos.iter().position(|photo| photo.id == new.id) else { return };
        let old = &self.photos[at];
        if (old.width, old.height, &old.glimpse) == (new.width, new.height, &new.glimpse) || new.glimpse.is_none() {
            return;
        }
        let changed = WallPhoto { alike: old.alike, ..new };
        let id = changed.id;
        Arc::make_mut(&mut self.photos)[at] = changed;
        self.pictures.update(cx, |pictures, cx| pictures.renew(id, cx));
    }

    fn love(&mut self, cx: &mut Context<Self>) {
        // What is known is still about the photo before.
        if !self.stale && self.details.ready().is_some() {
            self.conversation.update(cx, Conversation::love);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(details) = self.details.ready().filter(|_| !self.stale) else { return };
        let folder = std::env::home_dir().unwrap_or_default();
        let asked = cx.prompt_for_new_path(&folder, Some(&details.file.name));
        let session = Account::session(cx);
        let id = self.current();
        // An iPhone photo that moves is only whole with its video beside it, by the same name.
        let video = details.file.motion;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = asked.await else { return };
            let save = async move {
                if let Some(video) = video {
                    save_beside(&session, video, &path).await?;
                }
                session.download(id, &path).await
            };
            let Ok(saved) = this.update(cx, |_, cx| online(cx, save)) else {
                return;
            };
            let saved = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.trouble = saved.err().map(|error| failure(&error, cx));
                cx.notify();
            });
        })
        .detach();
    }

    /// Plays the video here, or stops it.
    fn play(&mut self, cx: &mut Context<Self>) {
        if self.foreign == Some(self.current()) {
            self.play_elsewhere(cx);
        } else if let Some(film) = &self.film {
            film.update(cx, Film::toggle);
        } else {
            self.begin_film(cx);
        }
    }

    fn begin_film(&mut self, cx: &mut Context<Self>) {
        let Some(details) = self.details.ready().filter(|_| !self.stale) else {
            self.wants_film = true;
            return cx.notify();
        };
        if self.film.is_some() || !self.photos[self.index].video {
            return;
        }
        let (file, this) = (details.file.clone(), cx.weak_entity());
        self.trouble = None;
        // A window is needed for it, and not everybody who calls this has one.
        cx.defer(move |cx| {
            let Some(window) = this.upgrade().and_then(|this| this.read(cx).window) else { return };
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.set_film(&file, window, cx));
            });
        });
    }

    fn set_film(&mut self, file: &File, window: &mut Window, cx: &mut Context<Self>) {
        if self.current() != file.id || self.closing.is_some() {
            return;
        }
        // No screen shows more, and more would only take time.
        const MOST: f32 = 3840.;
        let screen = window.viewport_size();
        let most = (screen.width.max(screen.height).as_f32() * window.scale_factor()).min(MOST);
        let film = cx.new(|cx| Film::new(file, most as u32, window, cx));
        cx.observe(&film, |this, film, cx| {
            if film.read(cx).is_refused() {
                this.foreign = Some(film.read(cx).file);
                this.film = None;
                this.trouble =
                    Some("This video format can't be played here. Press play to open it in another app.".into());
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(&film, |this, _, event, cx| match event {
            FilmEvent::Elsewhere => this.play_elsewhere(cx),
        })
        .detach();
        self.film = Some(film);
        cx.notify();
    }

    fn forget_film(&mut self) {
        (self.film, self.wants_film) = (None, false);
    }

    /// Opens a video in the player this person likes to use.
    fn play_elsewhere(&mut self, cx: &mut Context<Self>) {
        let Some(details) = self.details.ready().filter(|_| !self.stale && !self.leaving) else { return };
        let opened = open_elsewhere(&details.file, cx);
        self.leaving = true;
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| {
                this.leaving = false;
                this.trouble = opened.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn play_button(&self, middle: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        const SIZE: f32 = 88.;
        let ink = hsla(0., 0., 0.1, 1.);
        let face = if self.leaving || self.wants_film {
            div().child(progress_ring_on("coming", px(34.), ink))
        } else {
            // A triangle looks centred when it is a little to the right.
            div().pl(px(5.)).child(Icon::Play.size(px(32.)).plain().text_color(ink))
        };
        div()
            .id("play")
            .role(Role::Button)
            .aria_label("Play")
            .absolute()
            .left(middle.x - px(SIZE / 2.))
            .top(middle.y - px(SIZE / 2.))
            .size(px(SIZE))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(faint(0.9))
            .shadow(vec![gpui_kit::BoxShadow {
                color: Hsla { a: 0.45, ..black() },
                offset: point(px(0.), px(8.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .hover(|this| this.bg(white()))
            .active(|this| this.bg(faint(0.8)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.play(cx);
            }))
            .child(face)
            .into_any_element()
    }

    fn menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        type Does = fn(&mut Viewer, &mut Window, &mut Context<Viewer>);
        let mut all: Vec<(Picked, Does)> = Vec::new();
        let fixed = self.is_fixed();
        if let Some(within) = self.photos[self.index].within.clone() {
            let document = Picked::from("Open document").icon(Icon::File);
            all.push((document, |this, _, cx| this.with_document(cx, |_, within, cx| open_document(within, cx))));
            let folder = Picked::from(format!("Show {} in folder", within.name)).icon(Icon::Folder);
            all.push((folder, |this, _, cx| this.with_document(cx, show_document)));
        }
        if fixed {
            let keep = Picked::from("Save a copy for everyone at home").icon(Icon::People);
            all.push((keep, |this, _, cx| this.keep(Audience::Home, cx)));
            let mine = Picked::from("Save a private copy").icon(Icon::Lock);
            all.push((mine, |this, _, cx| this.keep(Audience::Private, cx)));
        }
        if !self.photos[self.index].video && !fixed {
            let show: Does = |this, _, cx| show_on_home(this.current(), cx);
            let (icon, name) = on_home::offer(cx);
            all.push((Picked::from(name).icon(icon), show));
        }
        if self.outside.is_none() && self.photos[self.index].alike > 0 {
            let look: Does = |this, _, cx| this.show_alike(cx);
            all.push((Picked::from("Show similar photos").icon(Icon::Named("copy")), look));
        }
        if !self.photos[self.index].video && !fixed {
            all.push((Picked::from("Edit photo").icon(Icon::Named("crop")), |this, window, cx| this.edit(window, cx)));
        }
        if self.photos[self.index].video {
            let elsewhere = Picked::from("Open in another app").icon(Icon::Named("play"));
            all.push((elsewhere, |this, _, cx| {
                this.with_film(cx, Film::stop);
                this.play_elsewhere(cx);
            }));
        }
        if !fixed {
            all.push((Picked::from("Edit date and location").icon(Icon::Calendar), |this, window, cx| {
                this.ask_when_and_where(window, cx)
            }));
        }
        if can_show(&self.photos) && self.slides.is_none() {
            let play = Picked::from("Slideshow").icon(Icon::Named("play")).keys("F5");
            all.push((play, |this, window, cx| this.show_slides(false, window, cx)));
        }
        all.push((Picked::from("Download").icon(Icon::Download), |this, _, cx| this.save(cx)));
        if !self.alone {
            all.push((Picked::from("Open in new window").icon(Icon::Apart), |this, _, cx| this.go_apart(cx)));
        }
        let full = Icon::Named(if window.is_fullscreen() { "fullscreen-exit" } else { "fullscreen" });
        all.push((Picked::from("Full screen").icon(full).keys("F11"), |_, window, _| window.toggle_fullscreen()));
        if !fixed {
            all.push((Picked::from("Move to trash").icon(Icon::Delete).divided(), |this, _, cx| this.trash(cx)));
        }
        let (options, does): (Vec<Picked>, Vec<Does>) = all.into_iter().unzip();
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| does[index](this, window, cx));
        };
        open_menu(at, options, pick, window, cx);
    }

    /// Whether nothing about it can be changed, because it belongs to another home or to a document. A copy can.
    fn is_fixed(&self) -> bool {
        let photo = &self.photos[self.index];
        photo.away || photo.within.is_some()
    }

    fn with_document(&self, cx: &mut Context<Self>, does: fn(Audience, &Within, &mut App)) {
        let photo = &self.photos[self.index];
        if let Some(within) = &photo.within {
            does(photo.space, within, cx);
        }
    }

    /// Copies a photo of another home, or a picture in a document, to the photos of this home, where it stays.
    fn keep(&mut self, space: Audience, cx: &mut Context<Self>) {
        if !self.kept.contains(&(self.current(), space)) {
            self.kept.push((self.current(), space));
            let to = Destination { space, parent: None };
            self.call(cx, async move |session: Session, id| session.copy_file(id, to).await.map(drop));
        }
    }

    fn trash(&mut self, cx: &mut Context<Self>) {
        if self.outside.is_some() {
            let (this, others) = self.this_and_others();
            out_of_the_trash(vec![this.id], cx);
            return self.arrange(others, None, cx, async move |session| session.move_photo_to_trash(this.id).await);
        }
        self.call(cx, async move |session: Session, id| session.move_photo_to_trash(id).await);
        out_of_the_trash(vec![self.current()], cx);
        self.from = None;
        self.close(cx);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // While somebody writes, the keys belong to the text.
        let writing = !self.focus.is_focused(window);
        match event.keystroke.key.as_str() {
            "escape" if self.asked.is_some() => self.asked = None,
            "escape" if writing => window.focus(&self.focus, cx),
            "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
            "escape" => self.close(cx),
            _ if writing => return,
            "f" => window.toggle_fullscreen(),
            "f5" => self.toggle_slides(window, cx),
            "space" if self.slides.is_some() => self.toggle_slides(window, cx),
            "left" | "right" | "," | "."
                if self.film.is_some() && (event.keystroke.modifiers.shift || !event.keystroke.key.ends_with('t')) =>
            {
                let back = matches!(event.keystroke.key.as_str(), "left" | ",");
                self.with_film(cx, |film, cx| film.go_by(if back { -film::STEP } else { film::STEP }, cx));
            }
            "up" if self.film.is_some() => self.with_film(cx, |film, cx| film.louder(0.1, cx)),
            "down" if self.film.is_some() => self.with_film(cx, |film, cx| film.louder(-0.1, cx)),
            "m" if self.film.is_some() => self.with_film(cx, Film::mute),
            "left" => self.turn_to(self.index.wrapping_sub(1), cx),
            "space" if self.photos[self.index].video => self.play(cx),
            "space" if self.photos[self.index].moves => self.toggle_moving(cx),
            "right" | "space" => self.turn_to(self.index + 1, cx),
            "home" => self.turn_to(0, cx),
            "end" => self.turn_to(self.photos.len() - 1, cx),
            "delete" | "e" if self.is_fixed() => return,
            "delete" => self.trash(cx),
            "i" if !window.is_fullscreen() => self.toggle_sheet(cx),
            "l" => self.love(cx),
            "e" => self.edit(window, cx),
            "+" | "=" => self.zoom_by(1.5, None, cx),
            "-" => self.zoom_by(1. / 1.5, None, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Does something with the video, if one is open.
    fn with_film(&mut self, cx: &mut Context<Self>, does: impl FnOnce(&mut Film, &mut Context<Film>)) {
        if let Some(film) = &self.film {
            film.update(cx, does);
        }
    }

    fn toggle_sheet(&mut self, cx: &mut Context<Self>) {
        let to = 1. - self.sheet.target();
        self.sheet.send(to, 260, cx);
        self.habits.update(cx, |habits, cx| habits.set_about_photos(to == 1., cx));
        cx.notify();
    }

    /// The pointer moved, so everything is there again for a while.
    fn wake(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        self.with_film(cx, |film, cx| film.point(pointer, cx));
        // Systems also say that it moved when something else moved under it.
        if self.pointer.replace(pointer) == Some(pointer) {
            return;
        }
        if self.tools.target() < 1. {
            self.tools.send(1., 160, cx);
            cx.notify();
        }
        self.rest(cx);
    }

    fn rest(&mut self, cx: &mut Context<Self>) {
        self.resting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if this.full.target() == 1. && this.asked.is_none() {
                    this.tools.send(0., 420, cx);
                    cx.notify();
                }
            });
        }));
    }

    /// Follows the window into the full screen and back, whoever asked for it.
    fn follow_screen(&mut self, window: &Window, cx: &mut Context<Self>) {
        let full = f32::from(window.is_fullscreen());
        if self.full.target() != full {
            self.full.send(full, 220, cx);
            // Whoever asked for a slideshow wants to see nothing else.
            self.tools.send(f32::from(full == 0. || self.slides.is_none()), 160, cx);
            self.pointer = None;
            if full == 1. {
                self.rest(cx);
            } else {
                self.resting = None;
                self.slides = None;
            }
        }
    }

    /// Zooms so that what is under the pointer stays there. `at` counts from the middle of the photo's room.
    fn zoom_by(&mut self, by: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let before = self.zoom.target();
        let after = (before * by).clamp(1., NEAREST);
        let at = at.unwrap_or_default();
        self.moved = if after == 1. {
            Point::default()
        } else {
            point(at.x - (at.x - self.moved.x) * (after / before), at.y - (at.y - self.moved.y) * (after / before))
        };
        self.zoom.send(after, 160, cx);
        cx.notify();
    }

    /// Where a photo goes when all of it is shown.
    fn fit(photo: &WallPhoto, room: Bounds<Pixels>) -> Bounds<Pixels> {
        let (width, height) = (photo.width.unwrap_or(4).max(1) as f32, photo.height.unwrap_or(3).max(1) as f32);
        let scale = (room.size.width.as_f32() / width).min(room.size.height.as_f32() / height);
        let fitted = size(px(width * scale), px(height * scale));
        let origin = room.center() - point(fitted.width / 2., fitted.height / 2.);
        Bounds::new(origin, fitted)
    }

    fn glass_button(
        id: &'static str,
        icon: Icon,
        name: &'static str,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(32.))
            .rounded(px(7.))
            .hover(|this| this.bg(faint(0.14)))
            .active(|this| this.bg(faint(0.14)))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                on_click(this, window, cx);
            }))
            .tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
            .child(icon.size(px(16.)).plain().text_color(white()))
            .into_any_element()
    }

    fn bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let photo = &self.photos[self.index];
        let taken = photo.taken_at.to_zoned_datetime(TimeZone::system());
        let conversation = self.conversation.read(cx);
        let (loved, hearts, said) = match self.stale {
            true => (false, 0, 0),
            false => (conversation.is_loved(cx), conversation.hearts(cx).len(), conversation.count()),
        };
        let heart = div()
            .id("love")
            .role(Role::Button)
            .aria_label("Like")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .h(high(32.))
            .min_w(px(32.))
            .px(px(8.))
            .rounded(px(7.))
            .hover(|this| this.bg(faint(0.14)))
            .on_click(cx.listener(|this, _, _, cx| this.love(cx)))
            .tooltip(|window, cx| Tooltip::new("Like").build(window, cx))
            .child(if loved {
                Icon::Loved.size(px(16.)).painted()
            } else {
                Icon::Heart.size(px(16.)).plain().text_color(white())
            })
            .when(hearts > 0, |this| this.child(div().text_body(&style).text_color(white()).child(hearts.to_string())));
        let corner = window_menu_button(window, cx).filter(|_| self.alone && self.origin.y <= px(0.));
        let (title, detail) = match &photo.within {
            // When it was made nobody knows.
            Some(within) if within.about.is_empty() => (within.name.clone(), within.place.clone()),
            Some(within) => (within.about.clone(), within.written()),
            None => (taken.strftime("%A %-d %B %Y").to_string(), taken.strftime("%H:%M").to_string()),
        };
        let detail = match (detail.as_str(), self.photos.len()) {
            (_, 1) if photo.within.is_some() => detail,
            ("", count) => format!("{} of {count}", self.index + 1),
            (detail, count) => format!("{detail}, {} of {count}", self.index + 1),
        };
        let tools = |this: Div| this.relative().occlude().flex().flex_none().items_center().gap(px(2.));
        div()
            .flex()
            .size_full()
            .items_center()
            .gap(px(8.))
            .pl(px(0.))
            .pr(px(8.))
            .children(corner.map(|corner| tools(div()).child(corner)))
            .when(!self.alone, |this| {
                this.child(tools(div()).child(Self::glass_button("close", Icon::Back, "Back", cx, |this, _, cx| {
                    this.close(cx);
                })))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_baseline()
                    .gap(px(9.))
                    .pl(px(6.))
                    .child(div().text_subtitle(&style).text_color(white()).truncate().child(title))
                    .child(div().flex_none().text_caption(&style).text_color(faint(0.6)).child(detail)),
            )
            .child(
                tools(div())
                    .when(photo.alike > 0 && self.outside.is_none(), |this| {
                        let count = div().pr(px(9.)).text_body(&style).text_color(white());
                        let count = count.child((photo.alike + 1).to_string());
                        let button =
                            Self::glass_button("alike", Icon::Named("copy"), "Similar photos", cx, |this, _, cx| {
                                this.show_alike(cx);
                            });
                        this.child(div().flex().items_center().child(button).child(count))
                    })
                    .when(photo.moves, |this| {
                        let moving = self.pictures.read(cx).is_moving(photo.id);
                        let button = Self::glass_button(
                            "live",
                            Icon::Named("live-photo"),
                            "Play with sound",
                            cx,
                            |this, _, cx| this.toggle_moving(cx),
                        );
                        this.child(div().rounded(px(7.)).when(moving, |this| this.bg(faint(0.16))).child(button))
                    })
                    .when(can_show(&self.photos), |this| {
                        let goes_by = self.slides.as_ref().is_some_and(|slides| !slides.is_paused());
                        let (icon, name) = if goes_by { ("pause", "Pause") } else { ("play", "Slideshow") };
                        this.child(Self::glass_button("slides", Icon::Named(icon), name, cx, |this, window, cx| {
                            this.toggle_slides(window, cx);
                        }))
                    })
                    .when(!photo.video && !self.is_fixed(), |this| {
                        let edit =
                            Self::glass_button("edit", Icon::Named("crop"), "Edit photo", cx, |this, window, cx| {
                                this.edit(window, cx)
                            });
                        this.child(edit)
                    })
                    .child(heart)
                    .child(Self::glass_button("save", Icon::Download, "Download", cx, |this, _, cx| this.save(cx)))
                    .when(!self.is_fixed(), |this| {
                        this.child(Self::glass_button("trash", Icon::Delete, "Move to trash", cx, |this, _, cx| {
                            this.trash(cx);
                        }))
                    })
                    .child(Self::glass_button(
                        "full",
                        Icon::Named(if window.is_fullscreen() { "fullscreen-exit" } else { "fullscreen" }),
                        "Full screen",
                        cx,
                        |_, window, _| window.toggle_fullscreen(),
                    ))
                    .when(!window.is_fullscreen(), |this| {
                        let open = self.sheet.target() == 1.;
                        let pane = Icon::Named("preview-pane");
                        let info = Self::glass_button("info", pane, "Details", cx, |this, _, cx| this.toggle_sheet(cx));
                        // They are below the details, so whoever wants to read them needs the same.
                        let said = (said > 0).then(|| {
                            let button =
                                Self::glass_button("comments", Icon::Comment, "Comments", cx, |this, _, cx| {
                                    this.toggle_sheet(cx);
                                });
                            let count = div().pr(px(9.)).text_body(&style).text_color(white()).child(said.to_string());
                            div().flex().items_center().child(button).child(count)
                        });
                        let info = div().rounded(px(7.)).child(info);
                        this.children(said).child(info.when(open, |this| this.bg(faint(0.16))))
                    })
                    .when(!self.alone, |this| {
                        this.child(Self::glass_button("apart", Icon::Apart, "Open in new window", cx, |this, _, cx| {
                            this.go_apart(cx);
                        }))
                    }),
            )
    }

    /// The photos around this one.
    fn strip(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let along = self.along.at(window, cx);
        let step = SMALL + 6.;
        let reach = (width / step / 2.).ceil() as usize + 1;
        let middle = along.round() as usize;
        let range = middle.saturating_sub(reach)..(middle + reach + 1).min(self.photos.len());
        div().relative().h(px(STRIP)).w_full().overflow_hidden().children(range.map(|n| {
            // The one in view is wider and has some air around it.
            let near = (1. - (n as f32 - along).abs()).clamp(0., 1.);
            let distance = n as f32 - along;
            let left = width / 2. + distance * step - SMALL / 2. + distance.clamp(-1., 1.) * 14.;
            let grow = near * 12.;
            // They come out of the dark at both ends.
            let edge = (left.min(width - left - SMALL) / 90.).clamp(0., 1.);
            div()
                .id(("small", n))
                .role(Role::Button)
                .aria_label(format!("Photo {}", n + 1))
                .absolute()
                .left(px(left - grow / 2.))
                .top(px((STRIP - SMALL - grow) / 2. - 4.))
                .size(px(SMALL + grow))
                .opacity(mix(0.55, 1., near) * edge)
                .hover(|this| this.opacity(1.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.turn_to(n, cx);
                }))
                .child(photo(&self.photos[n], false, px(10. + near * 3.), 1., &self.pictures, window, cx))
        }))
    }

    fn said(&self, style: &Style) -> impl IntoElement + use<> {
        let title = div().text_caption(style).font_weight(gpui_kit::FontWeight::MEDIUM).pb(px(4.));
        div().child(title.child("Comments")).child(on_photo(self.conversation.clone()))
    }

    /// What there is to know about a photo of another home, or about a picture in a document.
    fn sheet_of_fixed(&self, file: &File, from: Owner, style: &Style, cx: &Context<Self>) -> AnyElement {
        let (from_what, name, place) = match from {
            Owner::Home(name) => ("From", name, String::new()),
            Owner::Document(within) => ("Document", &within.name, within.place.clone()),
        };
        let facts = [
            (from_what, name.to_owned()),
            ("Position", place),
            ("Name", file.name.clone()),
            ("Size", size_of(file)),
            ("Duration", file.seconds.map(words::length).unwrap_or_default()),
        ];
        let keep = |id, words, space, icon| {
            let is_kept = self.kept.contains(&(file.id, space));
            let (words, icon) = if is_kept { ("Copy saved", Icon::Check) } else { (words, icon) };
            let button = Button::new(id, words).icon(icon).kind(Kind::Subtle).disabled(is_kept);
            div().flex().child(button.on_click(cx.listener(move |this, _, _, cx| this.keep(space, cx))))
        };
        let words = match from {
            Owner::Home(_) => {
                "This photo is stored in the other home. If they stop sharing it, you lose access unless you save a \
                 copy."
            }
            Owner::Document(_) => "This image is part of a document. Save a copy to keep it as a separate photo.",
        };
        let document = matches!(from, Owner::Document(_)).then(|| {
            let open = Button::new("document", "Open document").icon(Icon::File).kind(Kind::Subtle);
            let find = Button::new("folder", "Show in folder").icon(Icon::Folder).kind(Kind::Subtle);
            let open = open.on_click(cx.listener(|this, _, _, cx| {
                this.with_document(cx, |_, within, cx| open_document(within, cx));
            }));
            let find = find.on_click(cx.listener(|this, _, _, cx| this.with_document(cx, show_document)));
            div().ml(px(-10.)).mt(px(-12.)).child(div().flex().child(open)).child(div().flex().child(find))
        });
        let about = file.within.as_ref().map(|within| within.about.clone()).filter(|about| !about.is_empty());
        div()
            .flex()
            .flex_col()
            .gap(px(26.))
            .children(about.map(|about| div().text_body(style).child(about)))
            .child(self.said(style))
            .child(
                div().flex().flex_col().gap(px(8.)).children(
                    facts
                        .into_iter()
                        .filter(|(_, value)| !value.is_empty())
                        .map(|(name, value)| details_row(name, value, style)),
                ),
            )
            .children(document)
            .child(
                div().child(div().text_body(style).text_color(style.colors.text_secondary).child(words)).child(
                    div()
                        .mt(px(10.))
                        .ml(px(-10.))
                        .child(keep("keep-home", "Save a shared copy", Audience::Home, Icon::People))
                        .child(keep("keep-mine", "Save a private copy", Audience::Private, Icon::Lock)),
                ),
            )
            .into_any_element()
    }

    /// `covered` says how much of a zoomed photo may be behind it, from 0 to 1.
    fn sheet(&self, covered: f32, cx: &mut Context<Self>) -> AnyElement {
        // It lies in the dark room of the photo, also by day.
        let style = style_on_photo(cx);
        let c = &style.colors;
        let me = cx.global::<Account>().me.person.clone();
        let shown = self.details.show(cx, |details| {
            let file = &details.file;
            let part = |title: &'static str| {
                div().text_caption(&style).font_weight(gpui_kit::FontWeight::MEDIUM).pb(px(10.)).child(title)
            };
            if let Some(home) = &file.home {
                return self.sheet_of_fixed(file, Owner::Home(&home.name), &style, cx);
            }
            if let Some(within) = &file.within {
                return self.sheet_of_fixed(file, Owner::Document(within), &style, cx);
            }
            let photo = self.photos[self.index].clone();
            let as_mine = (!photo.video).then(|| {
                let me = me.clone();
                Button::new("as-mine", "Use as profile picture")
                    .icon(Icon::Smile)
                    .kind(Kind::Subtle)
                    .on_click(move |_, window, cx| choose_picture(me.clone(), Some(photo.clone()), window, cx))
            });
            let this = cx.entity().downgrade();
            let add_album = pick::album(
                "into",
                Button::new("into-button", "Add to album").icon(Icon::Add).kind(Kind::Subtle),
                self.albums
                    .ready()
                    .into_iter()
                    .flatten()
                    .filter(|album| !details.albums.contains(&album.id))
                    .cloned()
                    .collect(),
                file.space,
                move |album, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.call(cx, async move |session: Session, id| session.add_to_album(album, id).await);
                    });
                },
            );
            let albums = self.albums.ready().into_iter().flatten().filter(|album| details.albums.contains(&album.id));
            let mut visible_to = vec![seen_by_whom(file.space, cx)];
            let albums_of_it = details.albums.iter().map(|album| (ALBUMS, *album));
            for (area, id) in albums_of_it.chain([(FILES, file.id)]).chain(file.parent.map(|folder| (FILES, folder))) {
                let homes = OtherHomes::who_see(area, id, cx);
                visible_to.extend(homes.into_iter().filter(|home| !visible_to.contains(home)).collect::<Vec<_>>());
            }
            let what = if self.photos[self.index].video { "video" } else { "photo" };
            let to_share = ToShare::all(FILES, [(file.id, file.space)], what);
            let facts = [
                ("Name", file.name.clone()),
                ("Size", size_of(file)),
                ("Duration", file.seconds.map(words::length).unwrap_or_default()),
                ("Location", file.location.clone()),
                ("Visible to", visible_to.join(", ")),
            ];
            div()
                .flex()
                .flex_col()
                .gap(px(26.))
                .child(
                    div()
                        .child(part(if self.photos[self.index].video {
                            "People in this video"
                        } else {
                            "People in this photo"
                        }))
                        .child(
                            smooth("tags").child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(8.))
                                    .children(details.tags.iter().map(|tag| self.tag(tag, cx))),
                            ),
                        )
                        .child(
                            div()
                                .mt(px(6.))
                                .ml(px(-10.))
                                .flex()
                                .flex_wrap()
                                .child(self.add_who.clone())
                                .children(as_mine),
                        ),
                )
                .child(
                    div()
                        .child(part("Albums"))
                        .child(smooth("albums").children(albums.map(|album| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .py(px(4.))
                                .text_body(&style)
                                .child(Icon::Album.size(px(16.)).text_color(c.accent_text))
                                .child(album.name.clone())
                        })))
                        .child(div().mt(px(6.)).ml(px(-10.)).flex().child(add_album)),
                )
                .child(self.said(&style))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(part("File").pb(px(2.)))
                        .children(
                            facts
                                .into_iter()
                                .filter(|(_, value)| !value.is_empty())
                                .map(|(name, value)| details_row(name, value, &style)),
                        )
                        .child(
                            div()
                                .ml(px(-10.))
                                .flex()
                                .flex_wrap()
                                .child(
                                    Button::new("share", "Share")
                                        .icon(Icon::Named("share"))
                                        .kind(Kind::Subtle)
                                        .on_click(move |_, window, cx| share(to_share.clone(), window, cx)),
                                )
                                .child(
                                    Button::new("when-and-where", "Edit date and location")
                                        .icon(Icon::Calendar)
                                        .kind(Kind::Subtle)
                                        .on_click(
                                            cx.listener(|this, _, window, cx| this.ask_when_and_where(window, cx)),
                                        ),
                                ),
                        ),
                )
                .into_any_element()
        });
        div()
            .id("sheet")
            .occlude()
            .w(px(SHEET - 20.))
            .h_full()
            .rounded(px(12.))
            // Glass, and once a photo comes underneath, it has to hide even a white one.
            .bg(Hsla { a: mix(0.075, 0.9, covered), ..hsla(0., 0., mix(1., 0.11, covered), 1.) })
            .border_1()
            .border_color(faint(0.09))
            .scrolls()
            .p(px(24.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .mt(px(-10.))
                    .mr(px(-10.))
                    .pb(px(12.))
                    .child(div().flex_1().text_subtitle(&style).child("Details"))
                    .child(
                        Button::icon_only("hide-sheet", Icon::Close, "Close")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sheet(cx))),
                    ),
            )
            .child(
                smooth("trouble").children(
                    self.trouble
                        .clone()
                        .map(|words| div().pb(px(16.)).text_body(&style).text_color(c.critical).child(words)),
                ),
            )
            .child(div().when(self.stale, |this| this.opacity(0.4)).child(shown))
            // Nothing can be done to the photo before by accident.
            .when(self.stale, |this| this.child(div().absolute().inset_0().occlude()))
            .into_any_element()
    }

    fn tag(&self, tag: &Tag, cx: &Context<Self>) -> AnyElement {
        let style = style_on_photo(cx);
        let c = &style.colors;
        let id = tag.id;
        let at_home = match tag.tag.who {
            Tagged::Person(id) => Some(id),
            _ => None,
        };
        let seen_by = tag.seen_by.map(|audience| {
            let words = format!("Visible to: {}", seen_by_whom(audience, cx));
            div()
                .id("seen-by")
                .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
                .child(seen_by_icon(audience).size(px(13.)).text_color(c.text_secondary))
        });
        div()
            .id(id)
            .group("tag")
            .flex()
            .items_center()
            .gap(px(8.))
            .h(high(36.))
            .pl(px(4.))
            .pr(px(6.))
            .rounded_full()
            .bg(c.control)
            .border_1()
            .border_color(c.control_border)
            .child(Avatar::new(tag.tag.name.clone()).of(at_home).size(px(26.)))
            .child(div().text_body(&style).child(match tag.confirmed {
                true => tag.tag.name.clone(),
                false => format!("{}?", tag.tag.name),
            }))
            .children(seen_by)
            .when(!tag.confirmed, |this| {
                let right = tag.tag.clone();
                this.child(
                    div()
                        .id("right")
                        .role(Role::Button)
                        .aria_label(format!("Yes, this is {}", tag.tag.name))
                        .rounded_full()
                        .p(px(5.))
                        .bg(c.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let right = right.clone();
                            this.call(cx, async move |session: Session, file| {
                                session.add_tag(file, &right).await.map(drop)
                            });
                        }))
                        .child(Icon::Check.size(px(12.)).text_color(c.on_accent)),
                )
            })
            .child(
                div()
                    .id("untag")
                    .role(Role::Button)
                    .aria_label(format!("Removed {} from this photo", tag.tag.name))
                    .rounded_full()
                    .p(px(4.))
                    .opacity(0.35)
                    .group_hover("tag", |this| this.opacity(1.))
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.call(cx, async move |session: Session, file| session.remove_tag(file, id).await);
                    }))
                    .child(Icon::Close.size(px(12.)).text_color(c.text_secondary)),
            )
            .into_any_element()
    }
}

/// How large the window of a photo is the first time.
const APART: (f32, f32) = (1000., 740.);

fn size_of(file: &File) -> String {
    let size = words::size(file.size as i64);
    match (file.width, file.height) {
        (Some(width), Some(height)) => format!("{width} × {height}, {size}"),
        _ => size.to_string(),
    }
}

fn key_of(photo: Uuid) -> SharedString {
    format!("{}:{photo}", PHOTOS.id).into()
}

/// Whose something is that cannot be changed here.
#[derive(Clone, Copy)]
enum Owner<'a> {
    /// The name of another one.
    Home(&'a String),
    Document(&'a Within),
}

fn title_of(photo: &WallPhoto) -> SharedString {
    if let Some(within) = &photo.within {
        return if within.about.is_empty() { &within.name } else { &within.about }.clone().into();
    }
    let taken = photo.taken_at.to_zoned_datetime(TimeZone::system());
    format!("Photo, {}", taken.strftime("%-d %B %Y")).into()
}

/// One photo, for a window or a tab, when only its id is known.
pub fn thing(photo: &str, _: &mut App) -> Option<Thing> {
    let photo: Uuid = photo.parse().ok()?;
    Some(Thing::new(key_of(photo), "Photo", Icon::Photos, APART, move |window, cx| {
        cx.new(|cx| Late::new(photo, window, cx))
    }))
}

/// Opens a photo of which only the id is known.
pub fn reopen(photo: &str, cx: &mut App) {
    if let Some(thing) = thing(photo, cx) {
        show(thing, cx);
    }
}

/// A photo that the hub still has to say something about.
struct Late {
    viewer: Option<Entity<Viewer>>,
    trouble: Option<SharedString>,
}

impl Late {
    fn new(photo: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tab = InTab::here(window, cx);
        let session = Account::session(cx);
        let answer = online(cx, async move {
            let details = session.details(photo).await?;
            // The other pictures of its document are next to it.
            Ok::<Vec<WallPhoto>, Error>(match &details.file.within {
                Some(within) => {
                    let inside = session.details(within.document).await?.inside;
                    inside.iter().filter(|file| file.has_preview).filter_map(as_photo).collect()
                }
                None => as_photo(&details.file).into_iter().collect(),
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(photos) => match photos.iter().position(|it| it.id == photo) {
                        Some(index) => {
                            tab.shows(key_of(photo), title_of(&photos[index]), Icon::Photos, window, cx);
                            this.viewer = Some(Viewer::alone(Arc::new(photos), index, tab, window, cx));
                        }
                        None => this.trouble = Some("This photo can't be shown".into()),
                    },
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        Self { viewer: None, trouble: None }
    }
}

impl Render for Late {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let trouble = self.trouble.clone().map(|trouble| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_body(&style)
                .text_color(faint(0.8))
                .child(trouble)
        });
        match &self.viewer {
            Some(viewer) => div().size_full().child(viewer.clone()),
            None => {
                let bar = TitleBar::new().in_the_dark();
                div().size_full().flex().flex_col().bg(hsla(0., 0., 0.05, 1.)).child(bar).children(trouble)
            }
        }
    }
}

fn faint(opacity: f32) -> Hsla {
    Hsla { a: opacity, ..white() }
}

/// How things look right on a photo, where the app is dark by day too.
fn style_on_photo(cx: &App) -> Style {
    let mut style = Style::clone(&cx.style());
    style.colors = style.colors.on_photo();
    style.dark = true;
    style
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.closing.is_some_and(|closing| closing.is_over(cx)) {
            cx.emit(ViewerEvent::Closed);
        }
        if self.turning.is_some_and(|(turning, ..)| turning.is_over(cx)) {
            self.turning = None;
        }
        // 0 on the wall, 1 when it fills the window.
        let there = match self.closing {
            Some(closing) => 1. - closing.at(window, cx),
            None => self.opening.at(window, cx),
        };
        self.follow_screen(window, cx);
        self.window = Some(window.window_handle());
        let full = self.full.at(window, cx);
        let style = cx.style();
        // On a full screen it also covers the tabs.
        let page = match self.full.target() {
            1. => Bounds::new(Point::default(), window.viewport_size()),
            _ => page_bounds(window, cx),
        };
        self.origin = page.origin;
        let whole = page.size;
        let sheet = self.sheet.at(window, cx) * (1. - full);
        let top = style.metrics.title_bar_height;
        let side = px(SHEET * sheet);
        let alike = spring("alike", f32::from(self.outside.is_some()), window, cx).clamp(0., 1.);
        let room = Bounds::new(
            point(px(12.), top + px(6.)),
            size(whole.width - px(24.) - side, whole.height - top - px(STRIP + 12. + ALIKE * alike)),
        );
        let room = between(room, Bounds::new(Point::default(), whole), full);
        let zoom = self.zoom.at(window, cx);
        // How much of it may be behind what lies around it.
        let covered = ((zoom - 1.) * 5.).clamp(0., 1.);
        let current = self.photos[self.index].clone();
        let absent = self.pictures.read(cx).absent(current.id);
        let fitted = Self::fit(&current, room);
        let large = size(fitted.size.width * zoom, fitted.size.height * zoom);
        // Its edges never come further in than the room they have.
        let limit = |moved: Pixels, large: Pixels, room: Pixels| {
            let most = ((large - room) / 2.).max(px(0.));
            moved.clamp(-most, most)
        };
        if zoom == self.zoom.target() {
            self.moved = point(
                limit(self.moved.x, large.width, room.size.width),
                limit(self.moved.y, large.height, room.size.height),
            );
        }
        let share = if self.zoom.target() == 1. { 0. } else { ((zoom - 1.) / (self.zoom.target() - 1.)).clamp(0., 1.) };
        let shift = point(self.moved.x * share, self.moved.y * share);
        let resting = Bounds::new(room.center() - point(large.width / 2., large.height / 2.) + shift, large);
        let place = match self.from {
            Some(from) => between(from, resting, there),
            None => resting,
        };
        let screen = Bounds::new(Point::default(), whole);
        let slide = self.slides.as_mut().filter(|_| zoom == 1. && self.turning.is_none());
        let (place, fading) = match slide {
            Some(slides) => {
                let slide = slides.place(&current, screen, window, cx);
                (between(place, slide, full * there), slides.fade(window, cx))
            }
            None => (place, None),
        };
        // A film has straight corners, and they are straight before it begins.
        let round = 1. - spring("film", f32::from(self.film.is_some()), window, cx).clamp(0., 1.);
        let radius = if zoom > 1. { 0. } else { 6. * (1. - full) * round };
        let radius = px(mix(tile::RADIUS.as_f32() * round, radius, there));
        let fade = if self.from.is_some() { 1. } else { there };

        let mut frames: Vec<AnyElement> = Vec::new();
        let mut frame = |photo_: &WallPhoto, place: Bounds<Pixels>, opacity: f32, window: &mut Window, cx: &mut App| {
            frames.push(
                div()
                    .absolute()
                    .left(place.origin.x)
                    .top(place.origin.y)
                    .w(place.size.width)
                    .h(place.size.height)
                    .opacity(opacity)
                    .child(photo(photo_, true, radius, 1., &self.pictures, window, cx))
                    .into_any_element(),
            );
        };
        let is_video = current.video;
        let mut arriving = 1.;
        if let Some((turning, before, to)) = self.turning {
            let turned = turning.at(window, cx);
            let before = &self.photos[before];
            let mut leaving = Self::fit(before, room);
            leaving.origin.x -= px(to * 70. * turned);
            frame(before, leaving, 1. - turned * turned, window, cx);
            arriving = turned;
            let mut coming = place;
            coming.origin.x += px(to * 90. * (1. - turned));
            frame(&current, coming, (turned * 1.3).min(1.), window, cx);
        } else if let Some((before, share)) = fading {
            let before = &self.photos[before];
            // The old one only goes when the new one covers most of it, so that it never gets dark in between.
            frame(before, crate::slides::resting(before, screen), ((1. - share) * 2.).min(1.), window, cx);
            frame(&current, place, share, window, cx);
            arriving = share;
        } else {
            frame(&current, place, fade, window, cx);
        }
        let film = self.film.clone().filter(|_| self.turning.is_none());
        if let Some(picture) = film.as_ref().and_then(|film| film.read(cx).picture()) {
            let there = div().absolute().left(place.origin.x).top(place.origin.y);
            frames.push(there.w(place.size.width).h(place.size.height).opacity(fade).child(picture).into_any_element());
        }
        // The next ones are there before anybody asks.
        for next in [self.index + 1, self.index.wrapping_sub(1)] {
            if let Some(next) = self.photos.get(next).filter(|next| next.glimpse.is_some()) {
                let id = next.id;
                self.pictures.update(cx, |pictures, cx| drop(pictures.get(id, PreviewSize::Large, cx)));
            }
        }
        // The room takes on the colours of the photo.
        let mut lights: Vec<AnyElement> = Vec::new();
        let before = self.turning.map(|(_, before, _)| before).or(fading.map(|(before, _)| before));
        let before = before.map(|before| self.photos[before].clone());
        for (photo, strength) in [(before, 1.), (Some(current), arriving)] {
            let Some(photo) = photo else { continue };
            let glimpse = photo.glimpse.as_ref().and_then(|glimpse| {
                self.pictures.update(cx, |pictures, _| pictures.glimpse(photo.id, glimpse.as_ref()))
            });
            lights.extend(
                glimpse.map(|glimpse| filling(glimpse, px(0.), 1.25).opacity(0.62 * strength).into_any_element()),
            );
        }

        let rings = (there == 1.).then(|| self.rings(place, window, cx)).flatten();
        let face_menu = self.face_menu(window, cx);
        let grabbing = self.grabbed.is_some();
        let center = room.center();
        let width = (whole.width - side).as_f32() + 20. * sheet;
        let tools = self.tools.at(window, cx);
        let loose = spring("viewer-controls", 1., window, cx) * there * tools;
        // What cannot be seen should not take clicks.
        let has_tools = tools > 0.02;
        let has_slides = self.slides.is_some();
        let page_of_pointer = cx.entity();
        // Also over the buttons, which keep the pointer for themselves.
        let pointer = (full > 0. || film.is_some()).then(|| {
            let hear = move |_, (), window: &mut Window, _: &mut App| {
                window.on_mouse_event(move |event: &gpui_kit::MouseMoveEvent, phase, _, cx| {
                    if phase.capture() {
                        page_of_pointer.update(cx, |this, cx| this.wake(event.position, cx));
                    }
                });
            };
            canvas(|_, _, _| {}, hear).absolute().size_0()
        });
        let film_bar = film.as_ref().filter(|_| there == 1. && has_tools).map(|film| {
            let above = Bounds::new(Point::default(), size(px(width), whole.height - px(STRIP)));
            let (at, wide) = film::place_of_bar(place, above);
            let bar = film.update(cx, |film, cx| film.bar(wide, window, cx));
            div().absolute().left(at.x).top(at.y).opacity(loose).child(bar)
        });
        let film_waits = film.as_ref().filter(|_| there == 1.).and_then(|film| film.read(cx).waits());
        let film_waits = film_waits.map(|ring| {
            let (left, wide) = (place.center().x - px(200.), px(400.));
            div().absolute().left(left).top(place.center().y - px(19.)).w(wide).flex().justify_center().child(ring)
        });
        deferred(
            anchored().position(page.origin).child(
                div()
                    .id("viewer")
                    .occlude()
                    .relative()
                    .w(whole.width)
                    .h(whole.height)
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .cursor(match (zoom > 1., grabbing) {
                        (true, true) => CursorStyle::ClosedHand,
                        (true, false) => CursorStyle::OpenHand,
                        _ => CursorStyle::Arrow,
                    })
                    .child(
                        div().absolute().inset_0().opacity(there).bg(hsla(0., 0., 0.05, 1.)).children(lights).child(
                            div()
                                .absolute()
                                .inset_0()
                                .bg(Hsla { a: mix(0.5, if has_slides { 0.62 } else { 1. }, full), ..black() }),
                        ),
                    )
                    .child(
                        div()
                            .id("photo")
                            .absolute()
                            .inset_0()
                            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                                let delta = event.delta.pixel_delta(px(20.)).y.as_f32();
                                if delta != 0. {
                                    this.zoom_by(
                                        (delta / 160.).clamp(-0.4, 0.4).exp(),
                                        Some(event.position - this.origin - center),
                                        cx,
                                    );
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &gpui_kit::MouseDownEvent, window, cx| {
                                    window.focus(&this.focus, cx);
                                    // Somebody who opened it with two clicks meant nothing else with the second.
                                    if this.opened.elapsed() < Duration::from_millis(500) {
                                        return;
                                    }
                                    if event.click_count == 2 {
                                        // Back to all of it, or the whole screen for it.
                                        if this.zoom.target() > 1. {
                                            this.zoom_by(1. / NEAREST, None, cx);
                                        } else {
                                            // The first click was not meant for the film.
                                            if place.contains(&(event.position - this.origin)) {
                                                this.with_film(cx, Film::toggle);
                                            }
                                            window.toggle_fullscreen();
                                        }
                                    } else if this.zoom.target() > 1. {
                                        this.grabbed = Some(event.position - this.moved);
                                        cx.notify();
                                    } else if place.contains(&(event.position - this.origin)) {
                                        this.with_film(cx, Film::toggle);
                                    }
                                }),
                            )
                            .on_mouse_move(cx.listener(move |this, event: &gpui_kit::MouseMoveEvent, _, cx| {
                                let over = place.contains(&(event.position - this.origin));
                                if this.over != over {
                                    this.over = over;
                                    cx.notify();
                                }
                                if let Some(grabbed) = this.grabbed {
                                    if event.pressed_button == Some(MouseButton::Left) {
                                        this.moved = event.position - grabbed;
                                    } else {
                                        this.grabbed = None;
                                    }
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|this, event: &gpui_kit::MouseDownEvent, window, cx| {
                                    this.menu(event.position, window, cx);
                                }),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.grabbed = None;
                                    cx.notify();
                                }),
                            )
                            .children(frames)
                            .children(rings),
                    )
                    .children(film_waits)
                    .children(film_bar)
                    .when(is_video && film.is_none(), |this| {
                        this.child(div().opacity(loose * arriving).child(self.play_button(place.center(), cx)))
                    })
                    .children(pointer)
                    .when(covered.max(full) > 0. && has_tools, |this| {
                        // What is written at the top is white, and so is snow.
                        this.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(190.))
                                .opacity(covered.max(full) * loose)
                                .bg(linear_gradient(
                                    180.,
                                    linear_color_stop(Hsla { a: 0.85, ..black() }, 0.),
                                    linear_color_stop(transparent_black(), 1.),
                                )),
                        )
                    })
                    .when(has_tools, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .opacity(loose)
                                .child(TitleBar::new().in_the_dark().child(self.bar(window, cx))),
                        )
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .bottom_0()
                                .w(px(width))
                                .opacity(loose)
                                .child(self.strip(width, window, cx)),
                        )
                        .when(alike > 0.01 && self.outside.is_some(), |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .bottom(px(STRIP + 2.))
                                    .w(px(width))
                                    .flex()
                                    .justify_center()
                                    .opacity(loose * alike)
                                    .child(self.alike_bar(cx)),
                            )
                        })
                    })
                    // Otherwise it stands in the sheet.
                    .children(self.trouble.clone().filter(|_| sheet < 0.5).or(absent).map(|words| {
                        let words = div().px(px(14.)).py(px(8.)).rounded(px(12.)).on_glass(glass(px(12.))).child(words);
                        let color = if self.trouble.is_some() { style.colors.critical } else { style.colors.text };
                        let words = words.text_body(&style).text_color(color);
                        div().absolute().bottom(px(STRIP + 14.)).left_0().right_0().flex().justify_center().child(words)
                    }))
                    .when(sheet > 0.01, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top(top + px(6.))
                                .bottom(px(12.))
                                .right(px(12. - (1. - sheet * there) * SHEET))
                                .opacity(there)
                                .child(on_photo(self.sheet(covered, cx))),
                        )
                    })
                    .children(face_menu)
                    .children(self.editor.clone()),
            ),
        )
        .with_priority(1)
    }
}

/// Saves the video of a photo that moves next to it, without replacing another video that is there.
async fn save_beside(session: &Session, video: Uuid, photo: &Path) -> Result<(), Error> {
    let video = session.file(video).await?;
    let ending = Path::new(&video.name).extension().unwrap_or("mov".as_ref()).to_owned();
    let mut to = photo.with_extension(&ending);
    match tokio::fs::metadata(&to).await {
        Ok(there) if there.len() == video.size => return Ok(()),
        Ok(_) => {
            let name = photo.file_stem().unwrap_or_default().to_string_lossy();
            to = photo.with_file_name(format!("{name} (movement)")).with_extension(&ending);
        }
        Err(_) => {}
    }
    session.download(video.id, &to).await
}
