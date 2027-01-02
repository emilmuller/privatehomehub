mod albums;
mod front;

use std::{
    collections::{HashMap, HashSet},
    mem::take,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::component::Selectable;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, Entity, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Point, Posed, Role, ScrollEvent, ScrollHandle, SharedString, Stateful,
    Subscription, Task, Window, div, point, px, size,
};
use hub_app::{
    AccessChip, Account, AddWho, AskAiSees, BRING, Create, DraggedFiles, HomeBackground, Loaded, NowPlaying, OtherHomes, Player,
    Section, Seen, Thing, ToShare, Turns, Whose, add_to_do, ask_hub, can_restore, can_send_files, can_undo,
    choose_player, could_not_load, did_not_work, each, each_of, failure, follow_players, go_to, go_to_and, gone,
    gone_and, hide_shared, keep, keep_in, offer_access, on_change, online, open_window, play_on, play_words,
    players_for, seen_by, seen_sign, send_files, share, show, show_on_desktop_words, soon, who_can_see, words,
};
use hub_client::{
    Error, Session, Topics,
    protocol::{
        Album, Audience, ContactInPhotos, Destination, FaceIn, File, Guess, HomeOf, InPhotos, NewTag, Person,
        PersonSummary, PhotoSort, PhotosApart, PreviewSize, Tagged, WallPhoto,
        ai::AiSees,
        house::Play,
        changes::DeletedBy,
        contacts::CONTACTS,
        homes::{ALBUMS, FILES},
        notices::ThingKind,
        search::Named,
    },
};
use hub_talk_ui::Listener;
use hub_ui::motion::{MOVES, Moves as _, ZOOMS};
use hub_ui::{
    ActiveStyle, AfterClick, AskName, Button, Chosen, Edge, Field, Icon, Kind, Lasso, Lassoed, ListKey, ListKeys,
    Notice, Picked, Reachable, Scrolls, StyledText, Tone, Toolbar, Tools, apart, begin_lasso, chosen_bar, empty_page,
    give_up_lasso, high, is_searching, lasso, list_room, offer, on_scrolled, open_menu, page_width, progress_ring, pt,
    screen, settling, side, side_icon, side_item, side_title, smooth, switch, wide, with_list,
};
use hub_views::{
    photos::{self, Memory, albums_by_home},
    wall::{Cell, GAP, Strip, Wall, What},
};
use jiff::{civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{
    cover::{portrait, with_missing},
    files::{as_photo, go_to_trash, source_of_photo},
    library::Library,
    on_desktop::show_on_desktop,
    order::{Order, OrderEvent, OrderLine},
    pick,
    pictures::Pictures,
    roll::{Roll, Turned},
    shelf::unavailable,
    slides::can_show,
    tile::{Being, Inside, tile},
    uploads::{Uploads, drop_zone},
    viewer, when_where,
    zoom::{Before, Stays, Zoom},
};

pub const PHOTOS: Section = Section::new("photos", "Photos", Icon::Photos, |window, cx| {
    let page = keep_in(window, cx, Photos::new);
    window.focus(&page.read(cx).focus.clone(), cx);
    page.into()
})
.seen(Seen::Each)
.about("Photos, videos and albums")
.also("pictures, images, gallery, camera roll, google photos, icloud, bilder")
.size(1180., 780.)
.starts(|cx| {
    drop(keep(cx, Talk::new));
    offer_access(PHOTOS.id, Whose::Mine, |cx| cx.new(|cx| OrderLine::new(true, cx)).into(), cx);
    offer_access(PHOTOS.id, Whose::Household, |cx| cx.new(|cx| OrderLine::new(false, cx)).into(), cx);
})
.creates(
    Create::of("Upload photos", |window, cx| {
        let uploads = keep_in(window, cx, Photos::new).read(cx).uploads.clone();
        pick::ask_for_photos(uploads, window, cx);
    })
    .also("add pictures, add videos, photos from my phone, photos from my camera, save photos, legg til bilder"),
)
.also_creates(&[Create::of("New album", |window, cx| {
    let at = window.bounds().size.center();
    keep_in(window, cx, Photos::new).update(cx, |page, cx| page.ask_new_album(at, window, cx));
})
.also("photo album, collect photos, group photos, fotoalbum")])
.things(viewer::thing)
.opens(|thing, _| {
    let album = thing.is("files", "album")?;
    Some(Rc::new(move |_, cx| {
        let show = move |window: &mut Window, cx: &mut App| {
            keep_in(window, cx, Photos::new).update(cx, |page, cx| page.go(Showing::Album(album), window, cx));
        };
        go_to_and(PHOTOS.id, show, cx);
    }))
});

/// What these are called together, such as “3 photos”.
fn name_of(photos: &[&WallPhoto]) -> String {
    let count = words::count(photos.len() as u64);
    match photos {
        [photo] if photo.video => "video".into(),
        [_] => "photo".into(),
        all if all.iter().all(|photo| photo.video) => format!("{count} videos"),
        all if all.iter().any(|photo| photo.video) => format!("{count} photos and videos"),
        _ => format!("{count} photos"),
    }
}

/// Hears what people say about photos.
struct Talk(#[expect(dead_code, reason = "it only has to be there")] Entity<Listener>);

impl Talk {
    fn new(cx: &mut Context<Self>) -> Self {
        let open = |photo: Uuid, cx: &mut App| viewer::open_one(photo, cx);
        Self(cx.new(|cx| Listener::new(Topics::Files, PHOTOS.id, "photo", ThingKind::File, open, cx)))
    }
}

/// Opens the photos, but only some of them, with a name for what they are.
pub fn show_only(name: impl Into<SharedString>, photos: Arc<HashSet<Uuid>>, cx: &mut App) {
    let name = name.into();
    let show = move |window: &mut Window, cx: &mut App| {
        keep_in(window, cx, Photos::new).update(cx, |page, cx| page.go(Showing::Only(name, photos), window, cx));
    };
    go_to_and(PHOTOS.id, show, cx);
}

type Does = Box<dyn Fn(&mut Photos, &mut Window, &mut Context<Photos>)>;

const EDGE: f32 = 16.;
/// Room for the years on the right.
const RAIL: f32 = 56.;
/// How high the thumb between them is.
const THUMB: f32 = 32.;
/// A narrower window has none for them.
const ROOM_FOR_YEARS: f32 = 640.;
/// A photo of earlier years is at least this wide, or its words do not fit.
const MEMORY: f32 = 150.;
/// How high rows can be.
const ROWS: [f32; 6] = [96., 132., 176., 228., 300., 400.];
const MEMORIES: f32 = 196.;
/// So many of the newest albums of each home are in the list on the left. The page with all of them has the rest.
const LISTED: usize = 10;

#[derive(Clone, PartialEq)]
enum Showing {
    Timeline,
    Albums,
    People,
    Album(Uuid),
    Person(Uuid),
    /// From some years ago, around this day.
    Memory(i16),
    Found(SharedString),
    /// The ones that another part of the app wants to show, and what it calls them.
    Only(SharedString, Arc<HashSet<Uuid>>),
    /// Screenshots or papers.
    Apart(PhotoSort),
    /// What the hub did to keep all of this in order.
    Order,
}

/// A picture with a title on it, which opens something.
#[derive(Clone)]
struct Card {
    title: SharedString,
    text: SharedString,
    /// None as long as it is empty.
    cover: Option<Uuid>,
    /// The cover, if it is from another home.
    front: Option<WallPhoto>,
    opens: Showing,
}

#[derive(Clone, Default)]
struct Everybody {
    people: Vec<PersonSummary>,
    /// How they look in photos, and where.
    known: HashMap<Uuid, InPhotos>,
    /// Those from outside who are in photos.
    contacts: Vec<ContactInPhotos>,
}

pub struct Photos {
    wall: Loaded<Arc<Vec<WallPhoto>>>,
    /// Where each photo is on it.
    places: HashMap<Uuid, usize>,
    albums: Loaded<Vec<Album>>,
    /// How many there are of each.
    apart: Loaded<PhotosApart>,
    order: Entity<Order>,
    /// Asks once whether the AI may look at the photos.
    ask_ai: Entity<AskAiSees>,
    people: Loaded<Everybody>,
    loads: Turns<Self>,
    showing: Showing,
    /// How many places somebody has been to. The photos of each fade in once.
    visit: usize,
    /// What the current place shows, in order. `None` while it is on its way.
    shown: Option<Arc<Vec<WallPhoto>>>,
    /// Why there is nothing to show.
    failed: Option<SharedString>,
    /// Where the keyboard is.
    at: Option<Uuid>,
    unseen: u64,
    layout: Rc<Wall>,
    /// What the layout was made for.
    laid_out: Option<(f32, f32)>,
    /// The photos are other ones since they were last drawn. So what comes into view now is new, and not only scrolled
    /// there.
    rearranged: bool,
    zoom: Zoom,
    /// Until only the current wall is left.
    zooming: Option<Task<()>>,
    memories: Vec<Card>,
    /// To where somebody wants to go, while that is on its way.
    going: Option<Task<()>>,
    row: usize,
    scroll: ScrollHandle,
    /// How much of the page is in view from top to bottom.
    view: f32,
    /// What is free on the right for the years.
    rail: f32,
    /// How high that is what is above the wall and scrolls with it.
    lead: f32,
    /// How far below the middle of the thumb somebody holds it.
    dragging_rail: Option<Pixels>,
    chosen: Chosen,
    /// Says who is in all that are chosen.
    add_who: Entity<AddWho>,
    lasso: Option<Lasso<Uuid>>,
    /// Guesses that somebody has just said something about.
    answered: HashSet<Uuid>,
    /// What the window with one of these photos goes through, once there is one.
    roll: Option<(Entity<Roll>, Subscription)>,
    search: Entity<InputState>,
    searching: Option<Task<()>>,
    pictures: Entity<Pictures>,
    uploads: Entity<Uploads>,
    trouble: Option<SharedString>,
    focus: FocusHandle,
    /// Of the list with the albums.
    keys: ListKeys,
}

impl Photos {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        follow_players(cx);
        let playing = NowPlaying::of(cx);
        cx.observe(&playing, |_, _, cx| cx.notify()).detach();
        let pictures = with_missing(cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Try “dog in the snow”"));
        cx.subscribe_in(&search, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.search_soon(cx),
            InputEvent::PressEnter { .. } => window.focus(&this.focus, cx),
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
        })
        .detach();
        let uploads = Uploads::of(cx);
        cx.observe(&uploads, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let order = cx.new(Order::new);
        cx.subscribe_in(&order, window, |this, _, event: &OrderEvent, window, cx| {
            let to = match event {
                OrderEvent::Album(album) => Showing::Album(*album),
                OrderEvent::Screenshots => Showing::Apart(PhotoSort::Screenshot),
                OrderEvent::Papers => Showing::Apart(PhotoSort::Paper),
            };
            this.go(to, window, cx);
        })
        .detach();
        let button = || pick::quiet("chosen-person-button", "Add a person", Icon::Person);
        let add_who = pick::who(
            button,
            Anchor::BottomCenter,
            |_| Vec::new(),
            window,
            cx,
            |this: &mut Self, who, cx| {
                let tag =
                    move |session: Session, id| async move { session.add_tag(id, &NewTag::of(who)).await.map(drop) };
                this.with_chosen("Couldn't tag every photo.", tag, |_, _| {}, cx);
            },
        );
        let mut this = Self {
            wall: Loaded::Loading,
            places: HashMap::new(),
            albums: Loaded::Loading,
            apart: Loaded::Loading,
            order,
            ask_ai: cx.new(|cx| AskAiSees::new(AiSees::Photos, cx)),
            people: Loaded::Loading,
            loads: Turns::new(Self::fetch),
            showing: Showing::Timeline,
            shown: None,
            failed: None,
            at: None,
            unseen: 0,
            layout: Rc::default(),
            laid_out: None,
            rearranged: false,
            zoom: Zoom::default(),
            zooming: None,
            memories: Vec::new(),
            going: None,
            row: 3,
            scroll: ScrollHandle::new(),
            view: 0.,
            rail: RAIL,
            lead: 0.,
            visit: 0,
            dragging_rail: None,
            chosen: Chosen::default(),
            add_who,
            lasso: None,
            answered: HashSet::new(),
            roll: None,
            search,
            searching: None,
            pictures,
            uploads,
            trouble: None,
            focus,
            keys: ListKeys::new("Photos and albums", cx),
        };
        let library = Library::of(cx);
        cx.observe(&library, Self::photos_changed).detach();
        this.photos_changed(library, cx);
        this.load(cx);
        Loaded::follow(
            cx,
            &["files"],
            |this: &mut Self| &mut this.apart,
            |session| async move { session.count_photos_apart().await },
        );
        on_change(cx, &["files", "albums", "tags", "entities", "people", CONTACTS], |this, cx| {
            this.load(cx);
            // These are not on the wall, so the library does not say when they change.
            if matches!(this.showing, Showing::Apart(_)) || this.failed.is_some() {
                this.refill(cx);
            }
        });
        this
    }

    /// Albums and people. The photos themselves come from the library.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.loads.take(cx);
    }

    fn fetch(&mut self, cx: &mut Context<Self>) -> Task<()> {
        const PAUSE: Duration = Duration::from_millis(400);
        let (albums, people) = (fetch(cx, albums), fetch(cx, everybody));
        cx.spawn(async move |this, cx| {
            let albums = albums.await;
            let _ = this.update(cx, |this, cx| {
                let same = matches!((&this.albums, &albums), (Loaded::Ready(old), Ok(new)) if old == new);
                put(&mut this.albums, albums, &mut this.trouble, cx);
                if !same {
                    this.memories = this.look_back(cx);
                    // Photos may have come to the one that is open, or left it.
                    if matches!(this.showing, Showing::Album(_)) {
                        this.refill(cx);
                    }
                }
                cx.notify();
            });
            let people = people.await;
            let _ = this.update(cx, |this, cx| {
                put(&mut this.people, people, &mut this.trouble, cx);
                if matches!(this.showing, Showing::Person(_)) {
                    this.refill(cx);
                }
                cx.notify();
            });
            cx.background_executor().timer(PAUSE).await;
        })
    }

    fn photos_changed(&mut self, library: Entity<Library>, cx: &mut Context<Self>) {
        self.wall = library.read(cx).photos.clone();
        let wall = self.wall.ready().into_iter().flat_map(|wall| wall.iter());
        self.places = wall.enumerate().map(|(index, photo)| (photo.id, index)).collect();
        self.memories = self.look_back(cx);
        self.refill(cx);
        cx.notify();
    }

    fn go(&mut self, to: Showing, window: &mut Window, cx: &mut Context<Self>) {
        self.lead_to(to, window, cx);
        window.focus(&self.focus, cx);
    }

    /// Goes there, and leaves the keys to whatever has them.
    fn lead_to(&mut self, to: Showing, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(to, Showing::Found(_)) && !self.search.read(cx).value().is_empty() {
            self.search.update(cx, |search, cx| search.set_value("", window, cx));
        }
        self.show(to, cx);
        self.keys.reveal();
    }

    /// Goes there as soon as the photos are known. Until then, everything stays as it is.
    fn show(&mut self, to: Showing, cx: &mut Context<Self>) {
        let Some(answer) = ask(&to, cx) else {
            self.going = None;
            self.turn_to(to, cx);
            return self.refill(cx);
        };
        self.going = Some(cx.spawn(async move |this, cx| {
            let answer = soon(answer, cx).await;
            let turned = this.update(cx, |this, cx| this.turn_to(to.clone(), cx));
            let answer = match answer {
                Ok(answer) => answer,
                Err(answer) => answer.await,
            };
            if turned.is_ok() {
                let _ = this.update(cx, |this, cx| this.arrived(&to, answer, cx));
            }
        }));
    }

    fn turn_to(&mut self, to: Showing, cx: &mut Context<Self>) {
        // What was found before stays until there is something new.
        if !matches!((&self.showing, &to), (Showing::Found(_), Showing::Found(_))) {
            self.shown = None;
            self.visit += 1;
        }
        self.showing = to;
        // Whoever looks at a photo goes on there with the others that were next to it.
        self.roll = None;
        self.failed = None;
        self.at = None;
        self.laid_out = None;
        self.chosen.clear();
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Fetches or picks what the current place shows.
    fn refill(&mut self, cx: &mut Context<Self>) {
        let Some(wall) = self.wall.ready().cloned() else { return };
        self.laid_out = None;
        match &self.showing {
            Showing::Timeline | Showing::Albums | Showing::People | Showing::Order => self.put(wall, cx),
            Showing::Memory(year) => {
                let today = jiff::ZonedDateTime::now().date();
                self.put(Arc::new(photos::around(&wall, today, *year, &TimeZone::system()).to_vec()), cx);
            }
            Showing::Only(_, ids) => {
                self.put(Arc::new(wall.iter().filter(|photo| ids.contains(&photo.id)).cloned().collect()), cx);
            }
            showing => {
                let showing = showing.clone();
                let Some(answer) = ask(&showing, cx) else { return };
                cx.spawn(async move |this, cx| {
                    let answer = answer.await;
                    this.update(cx, |this, cx| this.arrived(&showing, answer, cx))
                })
                .detach();
            }
        }
    }

    /// Has these photos on the wall, and in the window with one of them.
    fn put(&mut self, photos: Arc<Vec<WallPhoto>>, cx: &mut Context<Self>) {
        if let Some((roll, _)) = &self.roll {
            roll.update(cx, |roll, cx| roll.change(photos.clone(), cx));
        }
        self.shown = Some(photos);
        self.rearranged = true;
    }

    fn arrived(&mut self, at: &Showing, answer: Result<(Vec<WallPhoto>, u64), Error>, cx: &mut Context<Self>) {
        if self.showing != *at {
            return;
        }
        match answer {
            Ok((photos, unseen)) => {
                // The wall knows a little more about them, but not all of them are on it.
                let wall = self.wall.ready().cloned().unwrap_or_default();
                let known: HashMap<Uuid, &WallPhoto> = wall.iter().map(|photo| (photo.id, photo)).collect();
                let photos = photos.into_iter().map(|it| known.get(&it.id).copied().cloned().unwrap_or(it));
                let photos = Arc::new(photos.collect());
                self.put(photos, cx);
                (self.failed, self.unseen, self.laid_out) = (None, unseen, None);
            }
            // What is there stays.
            Err(error) => {
                let why = failure(&error, cx);
                self.failed = self.shown.is_none().then_some(why);
            }
        }
        cx.notify();
    }

    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            let _ = this.update(cx, |this, cx| {
                let text = this.search.read(cx).value().trim().to_owned();
                if !text.is_empty() {
                    this.show(Showing::Found(text.into()), cx);
                } else if matches!(this.showing, Showing::Found(_)) {
                    this.show(Showing::Timeline, cx);
                }
            });
        }));
    }

    fn is_wall(&self) -> bool {
        !matches!(self.showing, Showing::Albums | Showing::People | Showing::Order)
    }

    /// Photos of earlier years around today, and then the newest albums.
    fn look_back(&self, cx: &App) -> Vec<Card> {
        let (Some(wall), Some(albums)) = (self.wall.ready(), self.albums.ready()) else { return Vec::new() };
        let today = jiff::ZonedDateTime::now().date();
        let zone = TimeZone::system();
        let memories = photos::memories(wall, today, &zone).take(2);
        let mut cards: Vec<Card> = memories
            .map(|Memory { year, title, cover }| Card {
                title: title.into(),
                text: "On this day".into(),
                cover: Some(cover),
                front: None,
                opens: Showing::Memory(year),
            })
            .collect();
        let with_photos = albums.iter().filter(|album| album.cover.is_some());
        cards.extend(with_photos.map(|album| album_card(album, cx)).take(4 - cards.len()));
        cards
    }

    fn choose(&mut self, index: usize, range: bool, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else { return };
        self.chosen.choose(index, range, shown.iter().map(|photo| photo.id));
        cx.notify();
    }

    /// Shows a photo in a window of its own. The next one shows there too.
    fn open(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(thing) = self.look_at(index, cx) {
            show(thing, cx);
        }
    }

    fn open_apart(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(thing) = self.look_at(index, cx) {
            open_window(thing, cx);
        }
    }

    fn look_at(&mut self, index: usize, cx: &mut Context<Self>) -> Option<Thing> {
        let photo = self.shown.as_ref()?.get(index)?.id;
        self.at = Some(photo);
        let roll = self.roll(cx)?;
        viewer::one_of(&roll, photo, cx)
    }

    /// The photos that are shown, for a window with one of them. The wall goes along when somebody turns to another.
    fn roll(&mut self, cx: &mut Context<Self>) -> Option<Entity<Roll>> {
        if let Some((roll, _)) = &self.roll {
            return Some(roll.clone());
        }
        let shown = self.shown.clone()?;
        let roll = cx.new(|_| Roll::new(shown));
        let turned = cx.subscribe(&roll, |this, _, Turned(photo), cx| {
            this.at = Some(*photo);
            this.reveal(*photo, cx);
        });
        self.roll = Some((roll.clone(), turned));
        Some(roll)
    }

    /// The wall can change while a photo is open.
    fn index_of(&self, photo: Uuid) -> Option<usize> {
        self.shown.as_ref()?.iter().position(|shown| shown.id == photo)
    }

    /// Where a photo is on the window, if it can be seen.
    fn place_on_window(&self, index: usize) -> Option<Bounds<Pixels>> {
        let (left, top, width, height) = self.layout.find(index)?;
        let view = self.scroll.bounds();
        let origin = point(px(left + EDGE), px(top + self.lead)) + self.scroll.offset() + view.origin;
        let place = Bounds::new(origin, size(px(width), px(height)));
        place.intersects(&view).then_some(place)
    }

    /// Scrolls to a photo that is out of view.
    fn reveal(&mut self, photo: Uuid, cx: &mut Context<Self>) {
        if let Some((_, top, _, height)) = self.index_of(photo).and_then(|index| self.layout.find(index)) {
            let view = self.scroll.bounds().size.height.as_f32();
            let (top, offset) = (top + self.lead, -self.scroll.offset().y.as_f32());
            if top < offset || top + height > offset + view {
                self.scroll_to(top - (view - height) / 2.);
            }
        }
        cx.notify();
    }

    fn scroll_to(&self, y: f32) {
        let most = self.scroll.max_offset().y.as_f32();
        self.scroll.set_offset(point(px(0.), px(-y.clamp(0., most.max(0.)))));
    }

    /// Makes the photos larger or smaller. The one at `around` stays where it is, or the one in the middle.
    fn resize_rows(&mut self, by: isize, around: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let row = self.row.saturating_add_signed(by).min(ROWS.len() - 1);
        if row == self.row {
            return;
        }
        self.row = row;
        cx.notify();
        let (Some((inner, _)), Some(shown)) = (self.laid_out, self.shown.clone()) else { return };
        let (view, offset) = (self.scroll.bounds(), -self.scroll.offset().y.as_f32());
        let at = around.unwrap_or(view.center()) - view.origin;
        let (x, y) = (at.x.as_f32() - EDGE, offset + at.y.as_f32() - self.lead);
        // At the top, what is above the photos stays in view.
        let is_at_top = offset <= 0.;
        let there = if is_at_top { None } else { self.layout.touched((x, y), (x, y)).next() };
        let stays = there.unwrap_or_else(|| self.first_in_view());
        let before = self.layout.clone();
        self.lay_out(inner);
        let mut moved = 0.;
        if let (Some((_, top, _, height)), Some((_, new_top, _, new_height)), false) =
            (before.find(stays), self.layout.find(stays), is_at_top)
        {
            // The same point of it is there again, as long as the wall goes on that far.
            let share = ((y - top) / height).clamp(0., 1.);
            let most = (self.lead + self.wall_height() - view.size.height.as_f32()).max(0.);
            let to = (offset + new_top + share * new_height - (top + share * height)).clamp(0., most);
            self.scroll.set_offset(point(px(0.), px(-to)));
            moved = to - offset;
        }
        if cx.reduce_motion() {
            return;
        }
        let stays = Stays { photo: stays, left: at.x.as_f32() };
        self.zoom.go_on(shown, before, &self.layout, stays, moved);
        self.zooming = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ZOOMS.takes()).await;
            let _ = this.update(cx, |this, cx| {
                this.zoom.is_there();
                cx.notify();
            });
        }));
    }

    /// Finds a place for every photo, on a wall that is this wide.
    fn lay_out(&mut self, inner: f32) {
        let Some(shown) = &self.shown else { return };
        let row = ROWS[self.row];
        if self.laid_out != Some((inner, row)) {
            let months = self.showing == Showing::Timeline;
            self.layout = Rc::new(Wall::new(shown, inner, row, months, &TimeZone::system()));
            self.laid_out = Some((inner, row));
        }
    }

    /// With some air below.
    fn wall_height(&self) -> f32 {
        self.layout.height + 60.
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if self.is_wall() && self.on_wall_key(event, window, cx) {
            cx.stop_propagation();
            return cx.notify();
        }
        match keys.key.as_str() {
            "f" if keys.modifiers.secondary(cx) => self.search.update(cx, |search, cx| search.focus(window, cx)),
            "escape" if give_up_lasso(self, cx) => {}
            "escape" if !self.chosen.is_empty() => self.chosen.clear(),
            "escape" if self.showing != Showing::Timeline => self.go(self.back(), window, cx),
            "a" if keys.modifiers.secondary(cx) && self.is_wall() => {
                self.chosen.choose_all(self.shown.iter().flat_map(|shown| shown.iter().map(|photo| photo.id)));
            }
            "delete" if !self.chosen.is_empty() && !self.is_away() => self.trash(cx),
            "f5" if self.is_wall() => self.show_slides(cx),
            "+" | "=" if keys.modifiers.secondary(cx) => self.resize_rows(1, None, cx),
            "-" if keys.modifiers.secondary(cx) => self.resize_rows(-1, None, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Moves over the photos and does something with the one it is on. With Shift, everything on the way is chosen.
    fn on_wall_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(shown) = self.shown.clone().filter(|shown| !shown.is_empty()) else { return false };
        // The field of the search has the same keys.
        if !self.focus.is_focused(window) || event.keystroke.modifiers.secondary(cx) {
            return false;
        }
        let shift = event.keystroke.modifiers.shift;
        let here = self.at.and_then(|at| self.index_of(at));
        let page = self.scroll.bounds().size.height.as_f32() * 0.9;
        let to = match (event.keystroke.key.as_str(), here) {
            ("left", Some(here)) => here.saturating_sub(1),
            ("right", Some(here)) => here + 1,
            ("up", Some(here)) => self.layout.beyond(here, -1.).unwrap_or(here),
            ("down", Some(here)) => self.layout.beyond(here, 1.).unwrap_or(here),
            ("pageup", Some(here)) => self.layout.beyond(here, -page).unwrap_or(0),
            ("pagedown", Some(here)) => self.layout.beyond(here, page).unwrap_or(shown.len() - 1),
            ("home", _) => 0,
            ("end", _) => shown.len() - 1,
            // The first press goes to what is in view, wherever somebody has scrolled.
            ("left" | "right" | "up" | "down" | "pageup" | "pagedown", None) => self.first_in_view(),
            ("enter", Some(here)) => {
                self.open(here, cx);
                return true;
            }
            ("space", Some(here)) => {
                self.choose(here, shift, cx);
                return true;
            }
            ("menu", Some(here)) | ("f10", Some(here)) if shift || event.keystroke.key == "menu" => {
                let place = self.place_on_window(here).map_or_else(|| window.mouse_position(), |place| place.center());
                self.photo_menu(here, shown[here].id, place, window, cx);
                return true;
            }
            _ => return false,
        };
        let to = to.min(shown.len() - 1);
        self.at = Some(shown[to].id);
        if shift {
            if self.chosen.last().is_none() {
                self.chosen.only(shown[here.unwrap_or(to)].id);
            }
            self.chosen.reach(to, shown.iter().map(|photo| photo.id));
        }
        self.bring_into_view(to);
        true
    }

    fn first_in_view(&self) -> usize {
        let top = -self.scroll.offset().y.as_f32() - self.lead;
        self.layout.touched((f32::MIN, top), (f32::MAX, f32::MAX)).next().unwrap_or(0)
    }

    /// Scrolls no further than it takes to see all of a photo.
    fn bring_into_view(&self, index: usize) {
        const AIR: f32 = 16.;
        let Some((_, top, _, height)) = self.layout.find(index) else { return };
        let (top, view) = (top + self.lead, self.scroll.bounds().size.height.as_f32());
        let offset = -self.scroll.offset().y.as_f32();
        if top - AIR < offset {
            self.scroll_to(top - AIR);
        } else if top + height + AIR > offset + view {
            self.scroll_to(top + height + AIR - view);
        }
    }

    /// Between the photos, next to a month or below the last one, somebody can begin to draw a frame around many.
    /// With Shift, on a photo as well: there is little room between them.
    fn begin_frame(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let at = on_scrolled(&self.scroll, event.position);
        if self.is_wall() && self.shown.is_some() && at.y.as_f32() > self.lead {
            let chosen: Vec<Uuid> = self.chosen.iter().copied().collect();
            begin_lasso(self, &self.scroll.clone(), chosen, event, cx);
        }
    }

    /// An album is a story, so it begins with its oldest photo. Everything else begins with the first one.
    fn show_slides(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.clone().filter(|shown| can_show(shown)) else { return };
        let is_story = matches!(self.showing, Showing::Album(_));
        let first = shown[if is_story { shown.len() - 1 } else { 0 }].id;
        if let Some(thing) = self.roll(cx).and_then(|roll| viewer::slideshow(&roll, first, is_story, cx)) {
            show(thing, cx);
        }
    }

    /// Has a TV show these photos and videos one after the other.
    fn show_on_tv(all: &[&WallPhoto], window: &mut Window, cx: &mut App) {
        let files: Vec<Uuid> = all.iter().map(|photo| photo.id).collect();
        choose_player(tvs_for(all.iter().copied(), cx), window, cx, move |tv, _, cx| {
            play_on(tv.id, Play { files: files.clone(), ..Play::default() }, cx);
        });
    }

    fn back(&self) -> Showing {
        match self.showing {
            Showing::Album(_) => Showing::Albums,
            Showing::Person(_) => Showing::People,
            _ => Showing::Timeline,
        }
    }

    /// Does something with all chosen photos, and goes on with those for which it worked, for example to let people undo
    /// it. The others are chosen again, so that somebody can try once more. `couldnt` is a sentence.
    fn with_chosen<F>(
        &mut self,
        couldnt: &'static str,
        call: impl Fn(Session, Uuid) -> F + Send + Sync + 'static,
        then: impl FnOnce(Vec<Uuid>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let ids = self.chosen.take();
        let answer = online(cx, each_of(Account::session(cx), ids.clone(), call));
        cx.spawn(async move |this, cx| {
            let (done, answer) = answer.await;
            let left: Vec<Uuid> = ids.into_iter().filter(|id| !done.contains(id)).collect();
            cx.update(|cx| {
                if !done.is_empty() {
                    then(done, cx);
                }
                let Err(error) = answer else { return };
                did_not_work(couldnt, &error, cx);
                let _ = this.update(cx, |this, cx| {
                    if this.chosen.is_empty() {
                        this.chosen.choose_all(left);
                        cx.notify();
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether what is shown belongs to another home. It can be looked at and copied, nothing else.
    fn is_away(&self) -> bool {
        self.shown.iter().flat_map(|shown| shown.iter()).next().is_some_and(|photo| photo.away)
    }

    /// Copies photos of another home to this one, where they stay.
    fn keep(&mut self, space: Audience, cx: &mut Context<Self>) {
        let copy = move |session: Session, id| async move {
            session.copy_file(id, Destination { space, parent: None }).await.map(drop)
        };
        self.with_chosen("Couldn't save a copy.", copy, |_, _| {}, cx);
    }

    /// What can be done with a photo, or with all that are chosen if it is one of them.
    fn photo_menu(
        &mut self,
        index: usize,
        photo: Uuid,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.chosen.contains(&photo) {
            self.chosen.clear();
        }
        let mut all: Vec<(Picked, Does)> = vec![
            (Picked::from("Open").icon(Icon::Eye), Box::new(move |this, _, cx| this.open(index, cx))),
            (
                Picked::from("Open in new window").icon(Icon::Apart),
                Box::new(move |this, _, cx| this.open_apart(index, cx)),
            ),
            (
                Picked::from("Select").icon(Icon::Check).divided(),
                Box::new(move |this, _, cx| this.choose(index, false, cx)),
            ),
        ];
        // These concern all that are chosen, if it is one of them.
        let with_all = |does: fn(&mut Photos, &mut Window, &mut Context<Photos>)| -> Does {
            Box::new(move |this, window, cx| {
                if !this.chosen.contains(&photo) {
                    this.chosen.only(photo);
                }
                does(this, window, cx);
            })
        };
        if self.is_away() {
            let mut keep = |words, icon, space| {
                let does = Box::new(move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    if !this.chosen.contains(&photo) {
                        this.chosen.only(photo);
                    }
                    this.keep(space, cx);
                });
                all.push((Picked::from(words).icon(icon), does as Does));
            };
            keep("Save a copy for everyone at home", Icon::People, Audience::Home);
            keep("Save a private copy", Icon::Lock, Audience::Private);
            if let Some(album) = self.album_to_fill() {
                let leave = Picked::from("Remove from album").icon(Icon::Album).divided();
                all.push((
                    leave,
                    Box::new(move |this, _, cx| {
                        if !this.chosen.contains(&photo) {
                            this.chosen.only(photo);
                        }
                        this.leave_album(album, cx);
                    }),
                ));
            }
            return self.offer(all, at, window, cx);
        }
        // A video would not hold still behind words, and there is only one place for a photo.
        let is_video = self.shown.iter().flat_map(|shown| shown.iter()).any(|it| it.id == photo && it.video);
        if !is_video && self.chosen.len() <= 1 {
            let behind = Picked::from("Set as background").icon(Icon::Named("wallpaper"));
            all.push((behind, Box::new(move |_, _, cx| HomeBackground::choose_photo(photo, cx))));
            let show = Picked::from(show_on_desktop_words(cx)).icon(Icon::Named("computer"));
            all.push((show, Box::new(move |_, _, cx| show_on_desktop(photo, cx))));
        }
        if let Showing::Album(album) = self.showing {
            let leave: Does = Box::new(move |this, _, cx| {
                if !this.chosen.contains(&photo) {
                    this.chosen.only(photo);
                }
                this.leave_album(album, cx);
            });
            if self.chosen.len() <= 1 {
                let cover: Does = Box::new(move |this, _, cx| this.choose_cover(album, photo, cx));
                all.push((Picked::from("Set as album cover").icon(Icon::Photos), cover));
            }
            all.push((Picked::from("Remove from album").icon(Icon::Album), leave));
        }
        all.push((Picked::from("Share").icon(Icon::Named("share")), with_all(Self::share_chosen)));
        if can_send_files(cx) {
            all.push((Picked::from("Send").icon(Icon::Send), with_all(|this, _, cx| this.send_chosen(cx))));
        }
        let here = self.shown.iter().flat_map(|shown| shown.iter());
        let meant = here.filter(|it| if self.chosen.is_empty() { it.id == photo } else { self.chosen.contains(&it.id) });
        let tvs = tvs_for(meant, cx);
        if !tvs.is_empty() {
            let tv = Picked::from(play_words(&tvs)).icon(Icon::Named("tv"));
            all.push((tv, with_all(|this, window, cx| Self::show_on_tv(&this.all_chosen(), window, cx))));
        }
        let shown = self.shown.iter().flat_map(|shown| shown.iter()).find(|it| it.id == photo);
        if let Some(source) = shown.filter(|_| self.chosen.len() <= 1).map(source_of_photo) {
            let add: Does = Box::new(move |_, window, cx| add_to_do(source.clone(), "", window, cx));
            all.push((Picked::from("Add to To-do").icon(Icon::Named("chores")), add));
        }
        if matches!(self.showing, Showing::Apart(_)) {
            let back = Picked::from("Move to main view").icon(Icon::Photos).divided();
            all.push((back, with_all(|this, _, cx| this.sort_chosen(None, cx))));
        } else if !is_video {
            let screen = Picked::from("Move to Screenshots").icon(Icon::Phone).divided();
            all.push((screen, with_all(|this, _, cx| this.sort_chosen(Some(PhotoSort::Screenshot), cx))));
            let paper = Picked::from("Move to Documents").icon(Icon::Notes);
            all.push((paper, with_all(|this, _, cx| this.sort_chosen(Some(PhotoSort::Paper), cx))));
        }
        let trash = Picked::from("Move to trash").icon(Icon::Delete).divided();
        all.push((trash, with_all(|this, _, cx| this.trash(cx))));
        self.offer(all, at, window, cx);
    }

    fn offer(&self, all: Vec<(Picked, Does)>, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (options, does): (Vec<Picked>, Vec<Does>) = all.into_iter().unzip();
        let this = cx.weak_entity();
        let pick = move |picked: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| does[picked](this, window, cx));
        };
        open_menu(at, options, pick, window, cx);
        cx.notify();
    }

    /// What goes with the pointer when somebody drags a photo: all that are chosen, if it is one of them.
    fn dragged(&self, photo: Uuid, chosen: &Arc<[Uuid]>) -> DraggedFiles {
        let ids = if self.chosen.contains(&photo) { chosen.clone() } else { Arc::from([photo]) };
        let name = if ids.len() == 1 { "Photo" } else { "Photos" };
        DraggedFiles::new(ids, Icon::Named("image"), name)
    }

    fn trash(&mut self, cx: &mut Context<Self>) {
        let trash = |session: Session, id| async move { session.move_photo_to_trash(id).await };
        self.with_chosen("Couldn't move everything to trash.", trash, out_of_the_trash, cx);
    }

    fn sort_chosen(&mut self, sort: Option<PhotoSort>, cx: &mut Context<Self>) {
        let before = if let Showing::Apart(sort) = self.showing { Some(sort) } else { None };
        let place = match sort {
            Some(PhotoSort::Screenshot) => "Moved to Screenshots",
            Some(PhotoSort::Paper) => "Moved to Documents",
            None => "Moved to All photos",
        };
        let to = move |sort| move |session: Session, id| async move { session.sort_photo(id, sort).await };
        let then = move |ids, cx: &mut App| gone(place, move |session| each(session, ids, to(before)), cx);
        self.with_chosen("Couldn't move everything.", to(sort), then, cx);
    }

    fn leave_album(&mut self, album: Uuid, cx: &mut Context<Self>) {
        let leave = move |session: Session, id| async move { session.remove_from_album(album, id).await };
        let back = move |session: Session, id| async move { session.add_to_album(album, id).await };
        let then = move |ids, cx: &mut App| gone("Removed from album", move |session| each(session, ids, back), cx);
        self.with_chosen("Couldn't remove everything from the album.", leave, then, cx);
    }

    fn choose_cover(&mut self, album: Uuid, photo: Uuid, cx: &mut Context<Self>) {
        let before = self.album(album).and_then(|album| album.cover);
        let session = Account::session(cx);
        let change = online(cx, async move { session.choose_cover(album, photo).await });
        cx.spawn(async move |_, cx| {
            let answer = change.await;
            cx.update(|cx| match (answer, before) {
                (Ok(()), Some(before)) => {
                    can_undo(async move |session: Session| session.choose_cover(album, before).await, cx);
                }
                (Ok(()), None) => {}
                (Err(error), _) => did_not_work("Couldn't change the album cover.", &error, cx),
            });
        })
        .detach();
    }

    /// All that are chosen, in their order.
    fn all_chosen(&self) -> Vec<&WallPhoto> {
        let shown = self.shown.iter().flat_map(|shown| shown.iter());
        shown.filter(|photo| self.chosen.contains(&photo.id)).collect()
    }

    /// Asks which chat or email they go to. They stay chosen, for whatever comes next.
    fn send_chosen(&mut self, cx: &mut Context<Self>) {
        let chosen = self.all_chosen();
        let ids: Vec<Uuid> = chosen.iter().map(|photo| photo.id).collect();
        let name = match chosen.as_slice() {
            [photo] => (if photo.video { "Video" } else { "Photo" }).to_owned(),
            all => name_of(all),
        };
        send_files(DraggedFiles::new(ids, Icon::Named("image"), name), cx);
    }

    /// Asks who can see them. They stay chosen, for whatever comes next.
    fn share_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.all_chosen();
        let what = name_of(&chosen);
        share(ToShare::all(FILES, chosen.iter().map(|photo| (photo.id, photo.space)), what), window, cx);
    }

    /// The row of the list that this belongs to.
    fn selected(&self) -> Option<Showing> {
        match &self.showing {
            Showing::Memory(_) | Showing::Found(_) => Some(Showing::Timeline),
            Showing::Person(_) => Some(Showing::People),
            Showing::Only(..) => None,
            here => Some(here.clone()),
        }
    }

    fn on_list_key(&mut self, key: &ListKey<Showing>, window: &mut Window, cx: &mut Context<Self>) {
        // What belongs to other homes stays as it is.
        let album = |to: &Showing| match to {
            Showing::Album(id) => self.album(*id).filter(|album| album.home.is_none()).cloned(),
            _ => None,
        };
        match key {
            ListKey::Select(to) => self.lead_to(to.clone(), window, cx),
            // On to the photos.
            ListKey::Open(_) => window.focus(&self.focus, cx),
            ListKey::Rename(to) => {
                if let Some(album) = album(to) {
                    rename_album(album.id, album.name.into(), window, cx);
                }
            }
            ListKey::Delete(to) => {
                if let Some(album) = album(to) {
                    delete_album(album.id, cx);
                }
            }
            ListKey::Fold(Showing::Album(_)) => self.lead_to(Showing::Albums, window, cx),
            ListKey::Close if self.showing != Showing::Timeline => self.lead_to(self.back(), window, cx),
            _ => {}
        }
    }

    /// The places to go: everything over time, everybody, and the albums.
    fn places(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let here = self.selected();
        let mut rows: Vec<(Showing, SharedString)> = Vec::new();
        let mut item =
            |to: Showing, id: ElementId, icon, name: SharedString, count: Option<u64>, cx: &mut Context<Self>| {
                rows.push((to.clone(), name.clone()));
                let is_here = here.as_ref() == Some(&to);
                let count = count.map(|count| words::count(count).into());
                let item = self.keys.item_with(id, side_icon(icon, cx), name, count, is_here, cx);
                item.on_click(cx.listener(move |this, _, window, cx| {
                    if this.showing != to {
                        this.lead_to(to.clone(), window, cx);
                    }
                }))
            };
        let count = self.wall.ready().map(|wall| wall.len() as u64);
        let albums = albums_by_home(self.albums.ready().map(Vec::as_slice).unwrap_or_default());
        let all = Some(albums.len() as u64).filter(|all| *all > 0);
        let mut items = vec![
            item(Showing::Timeline, "timeline".into(), Icon::Photos, "All photos".into(), count, cx),
            item(Showing::People, "people".into(), Icon::People, "People".into(), None, cx),
            item(Showing::Albums, "albums".into(), Icon::Album, "Albums".into(), all, cx),
        ];
        let (mut home, mut listed) = (None, 0);
        // After our own albums, and before those that other homes share.
        let mut add = Some(self.new_album(cx).pl(px(24.)));
        for album in &albums {
            if album.home != home {
                items.extend(self.rest_of_albums(home.as_ref(), listed, cx));
                items.extend(add.take());
                (home, listed) = (album.home.clone(), 0);
                items.extend(home.as_ref().map(|home| {
                    let words = div().text_caption(&cx.style()).truncate().child(format!("From {}", home.name));
                    div().pl(px(24.)).pr(px(8.)).pt(px(10.)).pb(px(4.)).child(words).id(home.id)
                }));
            }
            listed += 1;
            if listed > LISTED && self.showing != Showing::Album(album.id) {
                continue;
            }
            let icon = if album.home.is_some() { Icon::Named("homes") } else { Icon::Named("image") };
            let (id, name) = (album.id, SharedString::from(album.name.clone()));
            // How many photos are in it stands on the album. Here the name needs the room.
            let line = item(Showing::Album(id), id.into(), icon, name.clone(), None, cx).pl(px(24.));
            // Those of another home are under its name.
            let sign = album.home.is_none().then(|| seen_sign(("album-seen", listed), album.space, cx));
            let line = line.children(sign);
            items.push(match album.home {
                Some(_) => line.on_mouse_down(MouseButton::Right, menu_of_theirs(id, album.name.clone())),
                None => line.on_mouse_down(MouseButton::Right, album_menu(id, name)),
            });
        }
        items.extend(self.rest_of_albums(home.as_ref(), listed, cx));
        items.extend(add);
        let PhotosApart { screenshots, papers } = self.apart.ready().copied().unwrap_or_default();
        for (to, id, icon, name, count) in [
            (Showing::Apart(PhotoSort::Screenshot), "screenshots", Icon::Phone, "Screenshots", screenshots),
            (Showing::Apart(PhotoSort::Paper), "papers", Icon::Notes, "Documents", papers),
        ] {
            if count > 0 || self.showing == to {
                items.push(item(to, id.into(), icon, name.into(), Some(count.into()), cx));
            }
        }
        items.push(item(Showing::Order, "order".into(), Icon::Assistant, "Auto-organize".into(), None, cx));
        // There is one for everything that is stored, and people look for their photos here.
        let trash = side_item("trash", Icon::Delete, "Trash", None, false, cx);
        items.push(trash.on_click(|_, _, cx| go_to_trash(cx)));
        let on_key = cx.listener(Self::on_list_key);
        let content = div().size_full().flex().flex_col().child(side_title("Photos", Tools::new(), window, cx)).child(
            self.keys
                .over(div(), rows, here.as_ref(), move |key, window, cx| on_key(&key, window, cx), cx)
                .id("photo-places")
                .track_scroll(self.keys.scroll())
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .scrolls()
                .gap(px(1.))
                .px(px(8.))
                .pb(px(12.))
                .children(items),
        );
        content.into_any_element()
    }

    /// Leads to the albums of a home that are not in the list, if there are any.
    fn rest_of_albums(&self, home: Option<&HomeOf>, all: usize, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let id = ElementId::from(("all-albums", home.map_or(Uuid::nil(), |home| home.id).as_u128() as usize));
        let row = side_item(id, Icon::More, format!("Show all {}", words::count(all as u64)), None, false, cx);
        let row = row.pl(px(24.)).on_click(cx.listener(|this, _, window, cx| {
            this.lead_to(Showing::Albums, window, cx);
        }));
        (all > LISTED).then_some(row)
    }

    fn new_album(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        side_item("new-album", Icon::Add, "New album", None, false, cx).on_click(cx.listener(
            |this, event: &ClickEvent, window, cx| {
                this.ask_new_album(event.position(), window, cx);
            },
        ))
    }

    fn ask_new_album(&self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let made = move |album, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.go(Showing::Album(album), window, cx));
        };
        pick::ask_for_album(at, made, window, cx);
    }

    fn toolbar(&self, room: Pixels, window: &Window, cx: &mut Context<Self>) -> Toolbar {
        let (title, detail) = self.heading(cx);
        let is_narrow = room < px(640.);
        let is_searching = is_searching(&self.search, window, cx);
        let mut toolbar = match self.has_front() {
            // What has its name on a cover says the rest there.
            true => Toolbar::new(title).inner(),
            false => Toolbar::new(title).detail(detail).inner(),
        };
        if matches!(self.showing, Showing::Album(_) | Showing::Person(_) | Showing::Memory(_) | Showing::Found(_)) {
            let above = self.back();
            let name = match above {
                Showing::Albums => "Albums",
                Showing::People => "People",
                _ => "All photos",
            };
            toolbar = toolbar.inside(name, cx.listener(move |this, _, window, cx| this.go(above.clone(), window, cx)));
        }
        if let Showing::Album(id) = self.showing
            && let Some(album) = self.album(id).filter(|album| album.home.is_none())
        {
            let access = AccessChip::new(("album-access", id.as_u64_pair().1), Named::file(id), album.space);
            toolbar = toolbar.right(if is_narrow { access.icon_only() } else { access });
            let name = SharedString::from(album.name.clone());
            let button = Button::new("share-album", "Share").icon(Icon::Named("share")).kind(Kind::Subtle);
            let button =
                button.on_click(move |_, window, cx| share(ToShare::new(ALBUMS, id, name.clone()), window, cx));
            toolbar = toolbar.right(button);
        }
        // Everywhere else, what is shown has a name that needs the room more. Its photos still change size with the wheel.
        let searches = is_searching || self.showing == Showing::Timeline || room > px(1080.);
        if self.is_wall() && room > px(720.) {
            let playing = NowPlaying::of(cx);
            let zoom = |id, icon, name, by| {
                Button::icon_only(id, icon, name)
                    .on_click(cx.listener(move |this, _, _, cx| this.resize_rows(by, None, cx)))
            };
            // Always there, because the photos come later than the buttons.
            let slides = Button::new("slides", "Slideshow")
                .icon(Icon::Named("play"))
                .kind(Kind::Subtle)
                .folds()
                .disabled(self.shown.as_ref().is_some_and(|shown| !can_show(shown)))
                .on_click(cx.listener(|this, _, _, cx| this.show_slides(cx)));
            toolbar = toolbar.right(slides);
            let tvs = tvs_for(self.shown.iter().flat_map(|shown| shown.iter()), cx);
            if !tvs.is_empty() {
                let on = playing.read(cx).mine(&tvs).cloned();
                let words = match &on {
                    Some(tv) => format!("Stop showing on {}", tv.name).into(),
                    None => play_words(&tvs),
                };
                let tv = Button::icon_only("on-tv", Icon::Named("tv"), words).selected(on.is_some());
                toolbar = toolbar.right(tv.on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(tv) = &on {
                        return playing.update(cx, |playing, cx| playing.stop(tv.id, cx));
                    }
                    let Some(shown) = this.shown.clone() else { return };
                    // An album tells a story, which begins with the oldest one.
                    let mut all: Vec<&WallPhoto> = shown.iter().collect();
                    if matches!(this.showing, Showing::Album(_)) {
                        all.reverse();
                    }
                    Self::show_on_tv(&all, window, cx);
                })));
            }
            if searches {
                toolbar = toolbar.right(zoom("smaller", Icon::Named("zoom-out"), "Zoom out", -1)).right(zoom(
                    "larger",
                    Icon::Named("zoom-in"),
                    "Zoom in",
                    1,
                ));
            }
        }
        toolbar = if searches {
            toolbar.search(Field::new(&self.search, "Search all photos").in_toolbar().icon(Icon::Search), wide(240.))
        } else {
            let search = Button::icon_only("search", Icon::Search, "Search all photos").on_click(cx.listener(
                |this, _, window, cx| {
                    this.go(Showing::Timeline, window, cx);
                    this.search.update(cx, |search, cx| search.focus(window, cx));
                },
            ));
            toolbar.right(search)
        };
        toolbar.right(pick::upload_photos(self.uploads.clone(), cx))
    }

    fn album(&self, id: Uuid) -> Option<&Album> {
        self.albums.ready()?.iter().find(|album| album.id == id)
    }

    /// The album of another home that is shown, if people here can add to it.
    fn album_to_fill(&self) -> Option<Uuid> {
        let Showing::Album(id) = self.showing else { return None };
        self.album(id).filter(|album| album.home.as_ref().is_some_and(|home| home.can_edit)).map(|album| album.id)
    }

    /// Why some photos of this album don't come.
    fn unavailable(&self, cx: &mut App) -> Option<String> {
        let Showing::Album(id) = self.showing else { return None };
        let home = self.album(id)?.home.as_ref()?;
        unavailable(self.shown.as_ref()?, &home.name, &self.pictures, cx)
    }

    /// The name of the place, and what is there.
    fn heading(&self, cx: &App) -> (SharedString, SharedString) {
        let count =
            self.shown.as_ref().map_or_else(SharedString::default, |shown| photos::count(shown.len() as u64).into());
        match &self.showing {
            Showing::Timeline => ("All photos".into(), count),
            Showing::Albums => ("Albums".into(), "".into()),
            Showing::People => ("People".into(), "".into()),
            Showing::Apart(PhotoSort::Screenshot) => ("Screenshots".into(), count),
            Showing::Apart(PhotoSort::Paper) => ("Documents".into(), count),
            Showing::Order => ("Auto-organize".into(), "".into()),
            Showing::Album(id) => {
                let album = self.album(*id);
                let name = album.map(|album| album.name.clone()).unwrap_or_default();
                let about = self.span().unwrap_or(count);
                let about = match album.and_then(|album| album.home.as_ref()) {
                    Some(home) => format!("From {}. {about}", home.name).into(),
                    None => match OtherHomes::who_see(ALBUMS, *id, cx) {
                        seen if seen.is_empty() => about,
                        seen => format!("{about}. Shared with {}", seen.join(", ")).into(),
                    },
                };
                (name.into(), about)
            }
            Showing::Person(id) => {
                let everybody = self.people.ready();
                if let Some(contact) = everybody.and_then(|all| all.contacts.iter().find(|it| it.contact == *id)) {
                    let count = format!("{count}. {}", who_can_see(contact.audience, "this person", cx));
                    return (contact.name.clone().into(), count.into());
                }
                let person = everybody.and_then(|all| all.people.iter().find(|it| it.person.id == *id));
                (person.map(|person| person.person.name.clone()).unwrap_or_default().into(), count)
            }
            Showing::Memory(year) => (format!("On this day in {year}").into(), count),
            Showing::Found(text) if self.unseen > 0 => {
                let rest = format!("{count}. Still analyzing {}", photos::count(self.unseen));
                (format!("“{text}”").into(), rest.into())
            }
            Showing::Found(text) => (format!("“{text}”").into(), count),
            Showing::Only(name, ids) => {
                let shown = self.shown.as_ref().map_or(0, |shown| shown.len());
                let count = match ids.len().saturating_sub(shown) {
                    0 => count,
                    // Only the best of several is on the wall, and no screenshots or papers.
                    others => {
                        format!("{count}. {} hidden, such as screenshots", words::many(others, "more is", "more are"))
                            .into()
                    }
                };
                (name.clone(), count)
            }
        }
    }

    /// Whether the person whose photos these are is recognised, and the switch for it if it is up to whoever is here.
    fn recognition(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Showing::Person(id) = self.showing else { return None };
        let known = self.known(id)?;
        if !known.may_decide {
            let words = known.recognised.then_some("Face recognition is on");
            return words.map(|words| div().text_caption(&cx.style()).child(words).into_any_element());
        }
        let this = cx.entity().downgrade();
        let me = cx.global::<Account>().me.person.id == id;
        let label = if me { "Recognize me in new photos" } else { "Recognize in new photos" };
        let on_change = move |yes, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.recognise(id, yes, cx));
        };
        Some(switch("recognise", label, known.recognised, cx, on_change).into_any_element())
    }

    /// The days the shown photos are from.
    fn span(&self) -> Option<SharedString> {
        let shown = self.shown.as_ref()?;
        let days = photos::days(shown, &TimeZone::system())?;
        Some(format!("{days}, {}", photos::count(shown.len() as u64)).into())
    }

    /// From where to where the page is drawn. That is more than what is in view, so that the page stays as it is until
    /// somebody has scrolled a good part of it.
    fn near(&self) -> (f32, f32) {
        let view = self.view.max(400.);
        let step = view / 2.;
        let top = self.scroll.stretch(px(step)).as_f32();
        (top - view / 4., top + step + view * 1.25)
    }

    /// Has the pictures fetched that are about to come into view, so that they are there by then.
    fn look_ahead(&self, shown: &[WallPhoto], cx: &mut Context<Self>) {
        let ((from, to), view) = (self.near(), self.view.max(400.));
        let ahead = |from: f32, to: f32| self.layout.between(from - self.lead, to - self.lead).iter();
        let strips = ahead(from - view, from).chain(ahead(to, to + view));
        let photos = strips.flat_map(|strip| match &strip.what {
            What::Month(..) => &[][..],
            What::Photos(cells) => cells,
        });
        self.pictures.aside(cx, |pictures, cx| {
            for cell in photos.filter(|cell| shown[cell.index].glimpse.is_some()) {
                pictures.get(shown[cell.index].id, PreviewSize::Small, cx);
            }
        });
    }

    /// The strips of a wall that are in view, or almost. The wall begins `lower` than the current one.
    fn in_view<'a>(&self, layout: &'a Wall, lower: f32) -> &'a [Strip] {
        let (from, to) = self.near();
        let above = self.lead + lower;
        layout.between(from - above, to - above)
    }

    /// A wall that was there until somebody zoomed.
    fn wall_before(&self, wall: &Before) -> Posed {
        let strips = self.in_view(&wall.layout, wall.lower).iter();
        let content = strips.flat_map(|strip| match &strip.what {
            What::Month(..) => Vec::new(),
            What::Photos(cells) => {
                let photo = |cell: &Cell| {
                    let picture = Inside {
                        photo: wall.shown[cell.index].clone(),
                        pictures: self.pictures.clone(),
                        is_hovered: false,
                    };
                    place_of_photo(strip, cell).child(picture).into_any_element()
                };
                cells.iter().map(photo).collect()
            }
        });
        wall.wall(content.collect())
    }

    /// The names of the months. They stay as large as they are when the photos get another size.
    fn months(&self, are_new: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        let along = if self.zoom.begins() { ZOOMS } else { MOVES };
        let spots = settling("months", self.visit, window, cx).along(along).together();
        let spots = spots.with_new_ones(are_new || self.zoom.begins(), window);
        let months = self.in_view(&self.layout, 0.).iter().filter_map(|strip| {
            let What::Month(month, photos) = &strip.what else { return None };
            let key = month.year() as u64 * 12 + month.month() as u64;
            let name = spots.item(key, (self.row, photos.start), name_of_month(*month, photos.len(), cx));
            let place = div().absolute().top(px(strip.top)).left(px(EDGE)).right(px(self.rail));
            Some(place.h(px(strip.height - 14.)).child(name))
        });
        months.collect()
    }

    fn strips(
        &mut self,
        shown: &Arc<Vec<WallPhoto>>,
        are_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let layout = self.layout.clone();
        let all_chosen: Arc<[Uuid]> = self.chosen.iter().copied().collect();
        let mut elements = Vec::new();
        // When one of them comes or goes, the others glide to their new places.
        let spots = settling("photos", (self.visit, self.row), window, cx).together().in_rows();
        let spots = spots.with_new_ones(are_new, window);
        for strip in self.in_view(&layout, 0.) {
            match &strip.what {
                What::Month(..) => {}
                What::Photos(cells) => {
                    for cell in cells {
                        let photo = &shown[cell.index];
                        let being = Being {
                            chosen: self.chosen.contains(&photo.id),
                            choosing: !self.chosen.is_empty(),
                            at: self.at == Some(photo.id) && window.last_input_was_keyboard(),
                        };
                        let size = size(px(cell.width), px(strip.height - GAP));
                        let index = cell.index;
                        let this = cx.entity().downgrade();
                        let on_click = move |corner: bool,
                                             event: &gpui_kit::ClickEvent,
                                             _: &mut Window,
                                             cx: &mut gpui_kit::App| {
                            let keys = event.modifiers();
                            let _ = this.update(cx, |this, cx| {
                                if corner || being.choosing || keys.secondary(cx) || keys.shift {
                                    this.choose(index, keys.shift, cx);
                                } else {
                                    this.open(index, cx);
                                }
                            });
                        };
                        let id = photo.id;
                        let on_menu = cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.photo_menu(index, id, event.position, window, cx);
                        });
                        let tile = tile(photo, size, being, &self.pictures, on_click, window, cx)
                            .when(self.at == Some(id), |this| this.aria_active_descendant_of(&self.focus))
                            .on_mouse_down(MouseButton::Right, on_menu)
                            .map(|tile| match window.modifiers().shift {
                                true => tile.on_mouse_down(MouseButton::Left, cx.listener(Self::begin_frame)),
                                false if photo.away => tile,
                                false => tile.on_drag(self.dragged(id, &all_chosen), |files, held, _, cx| {
                                    cx.new(|_| files.held(held))
                                }),
                            });
                        let tile = spots.item(photo.id.as_u64_pair().1, index, tile);
                        elements.push(place_of_photo(strip, cell).child(tile).into_any_element());
                    }
                }
            }
        }
        elements
    }

    /// The years on the right. Dragging along them flies through time.
    fn has_years(&self) -> bool {
        let most = self.lead + self.wall_height() - self.view;
        self.showing == Showing::Timeline && self.shown.is_some() && most >= 600. && self.view >= 248.
    }

    fn rail(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let style = cx.style();
        if !self.has_years() {
            return None;
        }
        let most = self.scroll.max_offset().y.as_f32().max(1.);
        let track = self.view - 48.;
        let (lead, total) = (self.lead, self.layout.height + self.lead);
        let mut years: Vec<(i16, f32)> = Vec::new();
        for strip in &self.layout.strips {
            if let What::Month(month, _) = strip.what
                && years.last().is_none_or(|(year, _)| *year != month.year())
            {
                years.push((month.year(), (strip.top + lead) / total * track));
            }
        }
        // Close together, only the first can be read.
        let mut free = f32::MIN;
        years.retain(|(_, y)| {
            let fits = *y >= free;
            free = if fits { y + 26. } else { free };
            fits
        });
        let offset = -self.scroll.offset().y.as_f32();
        let thumb = (offset / most).clamp(0., 1.) * track;
        let month = self.layout.month_at(offset - lead + 100.);
        let origin = self.scroll.bounds().origin.y.as_f32() + 24.;
        let is_dragged = self.dragging_rail.is_some();
        let color = if is_dragged { style.colors.accent } else { style.colors.text_disabled };
        let lit = if is_dragged { color } else { style.colors.text_tertiary };
        Some(
            div()
                .id("years")
                .group("years")
                .absolute()
                // Half of the thumb goes beyond both ends.
                .top(px(24. - THUMB / 2.))
                .right_0()
                .w(px(self.rail + 8.))
                .h(px(track + THUMB))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        let from_middle = event.position.y - px(origin + thumb);
                        // The thumb stays where somebody takes it. Anywhere else it comes to the pointer.
                        let is_on_thumb = from_middle.abs() <= px(THUMB / 2.);
                        this.dragging_rail = Some(if is_on_thumb { from_middle } else { px(0.) });
                        this.drag_rail(event.position.y);
                        cx.notify();
                    }),
                )
                .children(years.into_iter().filter(|_| self.rail > EDGE).map(|(year, y)| {
                    div().absolute().right(px(16.)).top(px(y + THUMB / 2.)).text_caption(&style).child(year.to_string())
                }))
                .child(
                    div()
                        .absolute()
                        .right(px(4.))
                        .top(px(thumb))
                        .w(px(6.))
                        .h(px(THUMB))
                        .rounded_full()
                        .bg(color)
                        .group_hover("years", move |this| this.bg(lit)),
                )
                .children(month.filter(|_| is_dragged).map(|month| {
                    div()
                        .absolute()
                        .right(px(22.))
                        .top(px(thumb + THUMB / 2. - 18.))
                        .px(px(14.))
                        .h(high(36.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .shadow_lg()
                        .bg(style.colors.accent_ground)
                        .text_strong(&style)
                        .text_color(style.colors.on_accent)
                        .whitespace_nowrap()
                        .child(month.strftime("%B %Y").to_string())
                })),
        )
    }

    /// Goes to where the rail is held.
    fn drag_rail(&mut self, y: Pixels) {
        let Some(from_middle) = self.dragging_rail else { return };
        let view = self.scroll.bounds();
        let share = (y - from_middle - view.origin.y - px(24.)) / (view.size.height - px(48.));
        self.scroll_to(share * self.scroll.max_offset().y.as_f32());
    }

    /// What can be done with the chosen photos.
    fn actions(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let none = cx.listener(|this, _: &ClickEvent, _, cx| {
            this.chosen.clear();
            cx.notify();
        });
        // While a frame is drawn, it would be in the way.
        let count = if self.lasso.is_some() { 0 } else { self.chosen.len() };
        if self.is_away() {
            let keep = [
                ("keep-home", "Save a shared copy", Icon::People, Audience::Home),
                ("keep-mine", "Save a private copy", Icon::Lock, Audience::Private),
            ];
            let mut keep = Vec::from(keep.map(|(id, words, icon, space)| {
                let button = Button::new(id, words).icon(icon).kind(Kind::Subtle);
                button.on_click(cx.listener(move |this, _, _, cx| this.keep(space, cx))).into_any_element()
            }));
            keep.extend(self.album_to_fill().map(|album| {
                Button::new("leave-album", "Remove from album")
                    .icon(Icon::Album)
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(move |this, _, _, cx| this.leave_album(album, cx)))
                    .into_any_element()
            }));
            return chosen_bar(count, |_: &mut Window, _: &mut App| keep, none, window, cx);
        }
        let chosen = self.shown.iter().flat_map(|shown| shown.iter()).filter(|p| self.chosen.contains(&p.id));
        // An album belongs to those who see it, and so does each photo in it.
        let mut spaces = chosen.map(|photo| photo.space);
        let space = spaces.next().filter(|first| spaces.all(|space| space == *first)).unwrap_or_default();
        let this = cx.entity().downgrade();
        let into_album = pick::album(
            "chosen-album",
            pick::quiet("chosen-album-button", "Add to album", Icon::Album),
            self.albums.ready().cloned().unwrap_or_default(),
            space,
            {
                let this = this.clone();
                move |album, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        let add = move |session: Session, id| async move { session.add_to_album(album, id).await };
                        this.with_chosen("Couldn't add everything to the album.", add, |_, _| {}, cx);
                    });
                }
            },
        );
        let person = self.add_who.clone();
        let share = Button::new("chosen-share", "Share")
            .icon(Icon::Named("share"))
            .kind(Kind::Subtle)
            .on_click(cx.listener(|this, _, window, cx| this.share_chosen(window, cx)));
        let send = Button::new("chosen-send", "Send")
            .icon(Icon::Send)
            .kind(Kind::Subtle)
            .on_click(cx.listener(|this, _, _, cx| this.send_chosen(cx)));
        let send = can_send_files(cx).then(|| send.into_any_element());
        let when = Button::icon_only("chosen-when", Icon::Calendar, "Edit date and location").on_click(cx.listener(
            |this, _, window, cx| {
                let chosen = this.shown.iter().flat_map(|shown| shown.iter());
                let chosen: Vec<_> = chosen.filter(|photo| this.chosen.contains(&photo.id)).cloned().collect();
                when_where::ask(&chosen, None, window, cx);
            },
        ));
        let trash = Button::icon_only("chosen-trash", Icon::Delete, "Move to trash")
            .on_click(cx.listener(|this, _, _, cx| this.trash(cx)));
        let actions = |_: &mut Window, _: &mut App| {
            let first = [into_album.into_any_element(), person.into_any_element(), share.into_any_element()];
            let last = [when.into_any_element(), trash.into_any_element()];
            first.into_iter().chain(send).chain(last).collect()
        };
        chosen_bar(count, actions, none, window, cx)
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let (icon, title, text) = match self.showing {
            Showing::Found(_) => (Icon::Search, "No results", "Try different words or a person's name."),
            Showing::Album(id)
                if self.album_to_fill().is_none() && self.album(id).is_some_and(|album| album.home.is_some()) =>
            {
                (Icon::Album, "This album is empty", "Photos show up here when the other home adds them.")
            }
            Showing::Album(_) => (Icon::Album, "This album is empty", "Select photos and add them to this album."),
            Showing::Albums => {
                (Icon::Album, "No albums yet", "Your hub creates albums automatically, for example of trips.")
            }
            Showing::People => {
                (Icon::Person, "No people yet", "People appear here when you add them on the People page.")
            }
            Showing::Person(_) => (Icon::Person, "No photos of this person yet", "To tag someone, open a photo."),
            Showing::Apart(_) => (Icon::Success, "No items", "New ones are added automatically."),
            _ => (Icon::Photos, "No photos yet", "Drag photos here or select Upload."),
        };
        empty_page(icon, title, text, cx)
            .when(self.showing == Showing::Timeline, |this| {
                let bring = Button::new("bring", "Import photos").icon(Icon::Named("package"));
                this.child(div().pt(px(12.)).child(bring.on_click(|_, _, cx| go_to(BRING, cx))))
            })
            .into_any_element()
    }

    /// Stands in for something that is not there: because it is on its way, because it failed or because there is none.
    fn missing<T>(&self, what: &Loaded<T>, couldnt: &'static str, cx: &mut Context<Self>) -> AnyElement {
        match what {
            Loaded::Failed(why) => failed(couldnt, why),
            // Everything else shows photos, which come after the wall does.
            Loaded::Ready(_) if matches!(self.showing, Showing::Albums | Showing::People) => self.nothing(cx),
            _ => {
                let ring = progress_ring("loading", px(28.), cx);
                div().flex().justify_center().pt(px(120.)).child(ring).into_any_element()
            }
        }
    }

    /// The wall, and what lies over it.
    fn photos(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.measure(width, cx);
        // Somebody who scrolls only moves the wall, and has the years beside it drawn again.
        let room = (width, self.view);
        let content =
            apart("content", room, window, cx, |this, (width, _), window, cx| this.content(*width, window, cx));
        let years = apart("years", room, window, cx, |this, _, _, cx| match this.rail(cx) {
            Some(rail) => rail.into_any_element(),
            None => div().absolute().into_any_element(),
        });
        let wall = div()
            .id("wall")
            .size_full()
            .scrolls()
            .track_scroll(&self.scroll)
            .bar(!self.has_years())
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if event.modifiers.secondary(cx) {
                    let up = event.delta.pixel_delta(px(20.)).y > px(0.);
                    this.resize_rows(if up { 1 } else { -1 }, Some(event.position), cx);
                    cx.stop_propagation();
                }
            }))
            .on_background_mouse_down(cx.listener(Self::begin_frame))
            .child(content);
        let over = div().relative().flex_1().min_h_0().child(wall);
        over.children(lasso(self.lasso.as_ref(), cx)).child(years)
    }

    /// Finds out how much room there is for the wall, and where everything on it goes.
    fn measure(&mut self, width: f32, cx: &App) {
        let is_timeline = self.showing == Showing::Timeline;
        self.view = self.scroll.view_size(cx).height.as_f32();
        self.lead = match self.front_of(width, cx) {
            Some((height, _)) => height,
            None if is_timeline && !self.memories.is_empty() => MEMORIES,
            None => 0.,
        };
        self.rail = if is_timeline && width >= ROOM_FOR_YEARS { RAIL } else { EDGE };
        match self.is_wall() && self.shown.as_ref().is_some_and(|shown| !shown.is_empty()) {
            true => self.lay_out(self.inner(width)),
            false => (self.layout, self.laid_out) = (Rc::default(), None),
        }
    }

    /// How wide the wall is.
    fn inner(&self, width: f32) -> f32 {
        width - EDGE - self.rail
    }

    fn content(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match &self.showing {
            Showing::Albums => {
                if self.albums.ready().is_none_or(Vec::is_empty) {
                    return self.missing(&self.albums, "Couldn't load your albums", cx);
                }
                return self.all_albums(width, cx);
            }
            Showing::People if self.people.ready().is_none_or(|all| all.people.is_empty()) => {
                return self.missing(&self.people, "Couldn't load people", cx);
            }
            Showing::People => return self.everybody(window, cx),
            Showing::Order => return self.order.clone().into_any_element(),
            _ => {}
        }
        // The photo on it moves while somebody scrolls, and what is below doesn't have to be drawn for that.
        let front = self.has_front().then(|| {
            let room = (width, self.view);
            let front = apart("front", room, window, cx, |this, (width, _), _, cx| {
                this.front(*width, cx).unwrap_or_else(|| div().into_any_element())
            });
            front.into_any_element()
        });
        let Some(shown) = self.shown.clone() else {
            let rest = match &self.failed {
                Some(why) => failed("Couldn't load these photos", why),
                None => self.missing(&self.wall, "Couldn't load your photos", cx),
            };
            return div().children(front).child(rest).into_any_element();
        };
        if shown.is_empty() {
            let nothing = div().flex_1().min_h_0().child(self.nothing(cx));
            return div().size_full().flex().flex_col().children(front).child(nothing).into_any_element();
        }
        let inner = self.inner(width);
        let is_timeline = self.showing == Showing::Timeline;
        let memories = if is_timeline { self.memories.clone() } else { Vec::new() };
        let memories = (!memories.is_empty()).then(|| {
            let cards: Vec<AnyElement> = memories
                .into_iter()
                .take((inner / MEMORY) as usize)
                .enumerate()
                .map(|(n, card)| self.card(n, card, px(MEMORIES - 12.), cx))
                .collect();
            div().h(px(MEMORIES)).pl(px(EDGE)).pr(px(self.rail)).flex().gap(px(12.)).pt(px(12.)).children(cards)
        });
        // What is in view comes after this, and is wanted more.
        self.look_ahead(&shown, cx);
        let are_new = take(&mut self.rearranged);
        let (strips, months) = (self.strips(&shown, are_new, window, cx), self.months(are_new, window, cx));
        let before: Vec<Posed> = self.zoom.before().iter().rev().map(|wall| self.wall_before(wall)).collect();
        let current = self.zoom.wall(self.layout.height, strips);
        let wall = div().id(("visit", self.visit)).relative().h(px(self.wall_height()));
        let wall = wall.child(current).children(before).children(months);
        div().children(memories.map(IntoElement::into_any_element).or(front)).child(wall).into_any_element()
    }

    fn everybody(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let Everybody { people, contacts, .. } = self.people.ready().cloned().unwrap_or_default();
        let people: Vec<AnyElement> = people
            .into_iter()
            .map(|person| {
                let known = self.known(person.person.id);
                let (portrait, count) = known.map_or((None, 0), |known| (known.portrait, known.count));
                self.somebody(person.person.id, person.person.name, portrait, count, None, cx)
            })
            .collect();
        let contacts: Vec<AnyElement> = contacts
            .into_iter()
            .map(|it| self.somebody(it.contact, it.name, Some(it.portrait), it.count, Some(it.audience), cx))
            .collect();
        let contacts = (!contacts.is_empty()).then(|| {
            let heading = div().px(px(EDGE)).text_subtitle(&style).child("Other people");
            let all = div().flex().flex_wrap().gap(px(12.)).px(px(EDGE - 12.)).children(contacts);
            div().flex().flex_col().gap(px(8.)).child(heading).child(all)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .pt(px(16.))
            .pb(px(48.))
            .child(smooth("questions-space").in_gap(px(20.)).children(self.questions(window, cx)))
            .child(smooth("invitation-space").in_gap(px(20.)).children(self.invitation(cx)))
            .child(div().flex().flex_wrap().gap(px(12.)).px(px(EDGE - 12.)).children(people))
            .children(contacts)
            .into_any_element()
    }

    /// Somebody as they look in photos, and in how many of them they are. A contact says who can see it.
    fn somebody(
        &self,
        id: Uuid,
        name: String,
        portrait: Option<FaceIn>,
        count: u64,
        seen_by: Option<Audience>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let portrait = self.face(id, &name, portrait, seen_by.is_none());
        let seen_by = seen_by.map(|audience| AccessChip::new("contact-access", Named::thing(id), audience).icon_only());
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(name.clone())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .p(px(12.))
            .rounded(style.metrics.card_radius)
            .hover(|this| this.bg(style.colors.subtle_hover))
            .active(|this| this.bg(style.colors.subtle_pressed))
            .reachable(cx)
            .on_click(cx.listener(move |this, _, window, cx| this.go(Showing::Person(id), window, cx)))
            .child(portrait)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().text_strong(&style).child(name))
                            .children(seen_by),
                    )
                    .child(div().text_caption(&style).child(photos::count(count))),
            )
            .into_any_element()
    }

    fn known(&self, person: Uuid) -> Option<&InPhotos> {
        self.people.ready()?.known.get(&person)
    }

    fn photo(&self, id: Uuid) -> Option<&WallPhoto> {
        self.wall.ready()?.get(*self.places.get(&id)?)
    }

    /// Faces that the hub thinks it knows, side by side, to say yes or no to.
    fn questions(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        const SIDE: f32 = 120.;
        let style = cx.style();
        let c = style.colors.clone();
        let everybody = self.people.ready()?;
        let open = everybody.people.iter().flat_map(|person| {
            let guesses = everybody.known.get(&person.person.id).into_iter().flat_map(|known| &known.guesses);
            guesses.map(|guess| (person.person.clone(), *guess))
        });
        let open: Vec<(Person, Guess)> = open.filter(|(_, guess)| !self.answered.contains(&guess.tag)).collect();
        if open.is_empty() {
            return None;
        }
        let cards = open.iter().filter_map(|(person, guess)| {
            let of = self.photo(guess.file)?;
            let first = person.name.split_whitespace().next().unwrap_or(&person.name);
            let (yes, no) = ((person.clone(), *guess), (person.clone(), *guess));
            let answer = |id: &'static str, icon: Icon, name: String| {
                div()
                    .id((ElementId::from(guess.tag), id))
                    .role(Role::Button)
                    .aria_label(name)
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .h(high(36.))
                    .rounded_full()
                    .child(icon.size(px(16.)))
            };
            let face = portrait(of, guess.face, px(15.), &self.pictures, window, cx);
            let card = div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(10.))
                .p(px(8.))
                .rounded(px(12.))
                .bg(c.control)
                .child(div().relative().size(px(SIDE)).child(face))
                .child(div().text_strong(&style).text_center().max_w(px(SIDE)).truncate().child(format!("{first}?")))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            answer("no", Icon::Close, format!("Not {}", person.name))
                                .bg(c.control)
                                .hover(|this| this.bg(c.control_hover))
                                .on_click(cx.listener(move |this, _, _, cx| this.answer(&no, false, cx))),
                        )
                        .child(
                            answer("yes", Icon::Check, format!("This is {}", person.name))
                                .bg(c.accent_ground)
                                .text_color(c.on_accent)
                                .hover(|this| this.opacity(0.88))
                                .on_click(cx.listener(move |this, _, _, cx| this.answer(&yes, true, cx))),
                        ),
                );
            Some(card.into_any_element())
        });
        let cards: Vec<AnyElement> = cards.take(24).collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(
                    div()
                        .px(px(EDGE))
                        .child(div().text_subtitle(&style).child("Same person?"))
                        .child(div().text_caption(&style).child("Your answers improve face recognition.")),
                )
                .child(
                    div()
                        .id("questions")
                        .flex()
                        .gap(px(12.))
                        .px(px(EDGE))
                        .pb(px(14.))
                        .scrolls_sideways()
                        .children(cards),
                )
                .into_any_element(),
        )
    }

    fn answer(&mut self, (person, guess): &(Person, Guess), yes: bool, cx: &mut Context<Self>) {
        // It leaves at once. The hub is told in the meantime.
        self.answered.insert(guess.tag);
        let (session, guess) = (Account::session(cx), *guess);
        let tag = NewTag { face: Some(guess.face), ..NewTag::of(Tagged::Person(person.id)) };
        let answer = online(cx, async move {
            if yes {
                session.add_tag(guess.file, &tag).await.map(drop)
            } else {
                session.remove_tag(guess.file, guess.tag).await
            }
        });
        cx.spawn(async move |this, cx| {
            let Err(error) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.answered.remove(&guess.tag);
                did_not_work("Couldn't save your answer.", &error, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Asks whoever is here whether they want to be recognised, until they do.
    fn invitation(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let me = cx.global::<Account>().me.person.id;
        self.known(me).filter(|known| !known.recognised)?;
        let words = "Your hub learns your face from photos you're tagged in. Face data stays on your hub and is \
                     deleted when you turn this off.";
        let yes = Button::new("recognise-me", "Turn on")
            .primary()
            .on_click(cx.listener(move |this, _, _, cx| this.recognise(me, true, cx)))
            .into_any_element();
        let offer = offer(Icon::Person, "Turn on face recognition?", words, vec![yes], cx);
        Some(offer.mx(px(EDGE)).into_any_element())
    }

    fn recognise(&mut self, person: Uuid, yes: bool, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.people
            && let Some(known) = all.known.get_mut(&person)
        {
            known.recognised = yes;
        }
        let session = Account::session(cx);
        let answer = online(cx, async move { session.recognise(person, yes).await });
        cx.spawn(async move |this, cx| {
            let Err(error) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(known) = this.people.ready_mut().and_then(|all| all.known.get_mut(&person)) {
                    known.recognised = !yes;
                }
                did_not_work("Couldn't change face recognition.", &error, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// Photos carry no time of arrival. Ids start with one.
fn fetch<T, F>(cx: &mut Context<Photos>, call: impl FnOnce(Session) -> F) -> Task<Result<T, Error>>
where
    T: Send + 'static,
    F: Future<Output = Result<T, Error>> + Send + 'static,
{
    online(cx, call(Account::session(cx)))
}

async fn albums(session: Session) -> Result<Vec<Album>, Error> {
    session.albums().await
}

async fn everybody(session: Session) -> Result<Everybody, Error> {
    let (people, known, contacts) =
        tokio::try_join!(session.people(), session.people_in_photos(), session.contacts_in_photos())?;
    Ok(Everybody { people, known: known.into_iter().map(|it| (it.person, it)).collect(), contacts })
}

/// What was there before stays when something goes wrong.
fn put<T>(place: &mut Loaded<T>, answer: Result<T, Error>, trouble: &mut Option<SharedString>, cx: &mut gpui_kit::App) {
    match answer {
        Ok(new) => *place = Loaded::Ready(new),
        Err(error) => {
            let words = failure(&error, cx);
            match place {
                Loaded::Ready(_) => *trouble = Some(words),
                _ => *place = Loaded::Failed(words),
            }
        }
    }
}

fn album_card(album: &Album, cx: &App) -> Card {
    let text = match (&album.home, album.space) {
        (Some(home), _) => format!("From {}, {}", home.name, photos::count(album.count)),
        (None, space) => format!("{}, {}", seen_by(space, cx), photos::count(album.count)),
    };
    Card {
        title: album.name.clone().into(),
        text: text.into(),
        cover: album.cover,
        front: album.front.clone(),
        opens: Showing::Album(album.id),
    }
}

impl Lassoed for Photos {
    type Id = Uuid;

    fn lasso(&mut self) -> &mut Option<Lasso<Uuid>> {
        &mut self.lasso
    }

    fn within(&self, area: Bounds<Pixels>, _: &Window, _: &Context<Self>) -> Vec<Uuid> {
        let Some(shown) = &self.shown else { return Vec::new() };
        let (left, right) = (area.left().as_f32() - EDGE, area.right().as_f32() - EDGE);
        let (top, bottom) = (area.top().as_f32() - self.lead, area.bottom().as_f32() - self.lead);
        self.layout.touched((left, top), (right, bottom)).filter_map(|index| Some(shown.get(index)?.id)).collect()
    }

    fn choose(&mut self, ids: HashSet<Uuid>, _: &mut Context<Self>) {
        self.chosen.choose_all(ids);
    }
}

impl Render for Photos {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let room = page_width(window, cx) - px(list_room("photo-places-list", 208., window, cx));
        // The photos are drawn anew for each step of the wheel, and nothing around them has to be.
        let photos = apart("photos", room.as_f32(), window, cx, |this, width, window, cx| {
            this.photos(*width, window, cx).into_any_element()
        });
        let toolbar = apart("toolbar", room, window, cx, |this, room, window, cx| {
            this.toolbar(*room, window, cx).into_any_element()
        });
        let places = apart("places", (), window, cx, |this, (), window, cx| this.places(window, cx));
        // Before there are photos, nobody can tell what it is about.
        let has_photos = self.wall.ready().is_some_and(|wall| !wall.is_empty());
        let ask_ai = (self.showing == Showing::Timeline && has_photos)
            .then(|| div().flex_none().px(px(EDGE)).child(self.ask_ai.clone()));
        let page = div()
            .id("photos-page")
            .role(Role::Group)
            .aria_label("Photos")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_modifiers_changed(cx.listener(|_, _, _, cx| cx.notify()))
            .on_mouse_move(cx.listener(|this, event: &gpui_kit::MouseMoveEvent, _, cx| {
                if this.dragging_rail.is_some() {
                    match event.pressed_button {
                        Some(MouseButton::Left) => this.drag_rail(event.position.y),
                        _ => this.dragging_rail = None,
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging_rail = None;
                    cx.notify();
                }),
            )
            .child(smooth("trouble").children(self.trouble.clone().map(|words| {
                div().px(px(EDGE)).pt(px(12.)).child(Notice::new(Tone::Critical, "Something went wrong").text(words))
            })))
            .child(
                smooth("offline").children(
                    self.unavailable(cx).map(|words| {
                        div().px(px(EDGE)).pt(px(12.)).pb(px(4.)).child(Notice::new(Tone::Caution, words))
                    }),
                ),
            )
            .children(ask_ai)
            .child(photos)
            .children(self.actions(window, cx));
        let page = page.child(self.uploads.clone());
        let page = drop_zone(page, &self.uploads, None, true, cx);
        let places = side("photo-places-list", Edge::Left, 208., places, cx);
        with_list(places, screen(toolbar, page, cx), AfterClick::Goes, window, cx)
    }
}

fn place_of_photo(strip: &Strip, cell: &Cell) -> Div {
    let place = div().absolute().left(px(cell.left + EDGE)).top(px(strip.top));
    place.w(px(cell.width)).h(px(strip.height - GAP))
}

fn name_of_month(month: Date, photos: usize, cx: &App) -> Div {
    let style = cx.style();
    let words =
        |words: &str| div().text_title(&style).text_as_large_as(pt(20.)).child(month.strftime(words).to_string());
    let year = words("%Y").font_weight(gpui_kit::FontWeight::LIGHT).text_color(style.colors.text_tertiary);
    let count = div().text_caption(&style).pb(px(6.)).child(photos::count(photos as u64));
    let name = div().size_full().flex().items_end().gap(px(10.));
    name.child(words("%B")).child(year).child(div().flex_1()).child(count)
}

/// Asks the hub for the photos of a place, and how many of them it hasn't looked at yet. The other places are on the wall
/// already.
fn ask(showing: &Showing, cx: &App) -> Option<Task<Result<(Vec<WallPhoto>, u64), Error>>> {
    async fn all<F>(page: impl Fn(usize) -> F) -> Result<(Vec<WallPhoto>, u64), Error>
    where
        F: Future<Output = Result<Vec<File>, Error>>,
    {
        let mut files: Vec<File> = Vec::new();
        loop {
            let page = page(files.len()).await?;
            if page.is_empty() {
                return Ok((files.iter().filter_map(as_photo).collect(), 0));
            }
            files.extend(page);
        }
    }

    let session = Account::session(cx);
    Some(match showing.clone() {
        Showing::Apart(sort) => online(cx, async move { Ok((session.photos_apart(sort).await?, 0)) }),
        Showing::Album(album) => online(cx, async move { all(|skip| session.album(album, skip)).await }),
        Showing::Person(person) => online(cx, async move { all(|skip| session.photos_of(person, skip)).await }),
        Showing::Found(text) => online(cx, async move {
            let found = session.search(None, &text, Some(true)).await?;
            Ok((found.files.iter().filter_map(as_photo).collect(), found.unseen))
        }),
        _ => return None,
    })
}

/// What can be done with an album of another home.
fn menu_of_theirs(album: Uuid, name: String) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) {
    move |event, window, cx| {
        cx.stop_propagation();
        let name = name.clone();
        let hide = move |_: usize, _: &mut Window, cx: &mut App| hide_shared(vec![album], format!("“{name}”"), cx);
        open_menu(event.position, vec![Picked::from("Hide album").icon(Icon::Named("eye-off"))], hide, window, cx);
    }
}

/// The TVs that can show all of these.
fn tvs_for<'a>(all: impl Iterator<Item = &'a WallPhoto>, cx: &App) -> Vec<Player> {
    let (mut photos, mut videos) = (false, false);
    all.for_each(|photo| if photo.video { videos = true } else { photos = true });
    let kinds = [(photos, "image"), (videos, "video")];
    players_for(&kinds.iter().filter(|(is, _)| *is).map(|(_, kind)| *kind).collect::<Vec<_>>(), cx)
}

/// What can be done with an album.
fn album_menu(album: Uuid, name: SharedString) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) {
    move |event, window, cx| {
        cx.stop_propagation();
        let options = vec![
            Picked::from("Share").icon(Icon::Named("share")),
            Picked::from("Rename").icon(Icon::Edit),
            Picked::from("Delete album").icon(Icon::Delete).divided(),
        ];
        let name = name.clone();
        let pick = move |picked: usize, window: &mut Window, cx: &mut App| match picked {
            0 => share(ToShare::new(ALBUMS, album, name.clone()), window, cx),
            1 => rename_album(album, name.clone(), window, cx),
            _ => delete_album(album, cx),
        };
        open_menu(event.position, options, pick, window, cx);
    }
}

fn rename_album(album: Uuid, name: SharedString, window: &mut Window, cx: &mut App) {
    let before = name.to_string();
    let rename = move |name: String, cx: &mut App| {
        ask_hub(async move |session: Session| session.rename_album(album, &name).await, cx)
    };
    let then = move |_, _: &mut Window, cx: &mut App| {
        let before = before.clone();
        can_undo(async move |session: Session| session.rename_album(album, &before).await, cx);
    };
    AskName::new("Rename album", "Name", "Rename").now(name).ask(rename, then, window, cx);
}

fn delete_album(album: Uuid, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.delete_album(album).await });
    cx.spawn(async move |cx| {
        let deleted = answer.await;
        cx.update(|cx| match deleted {
            Ok(Some(DeletedBy { change })) => {
                can_restore("Album deleted. Its photos are still in All photos", change, cx);
            }
            Ok(None) => {}
            Err(error) => did_not_work("Couldn't delete the album.", &error, cx),
        });
    })
    .detach();
}

/// What is on the page instead of photos, albums or people that did not come.
fn failed(couldnt: &'static str, why: &SharedString) -> AnyElement {
    div().px(px(EDGE)).pt(px(12.)).child(could_not_load(couldnt, why.clone())).into_any_element()
}

/// Lets people take back that they moved something to the trash.
pub fn out_of_the_trash(ids: Vec<Uuid>, cx: &mut App) {
    out_of_the_trash_and(ids, |_| {}, cx);
}

/// The same for whoever wants to know at once that they are back.
pub fn out_of_the_trash_and(ids: Vec<Uuid>, then: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    let words = match ids.len() {
        0 => return,
        1 => "Moved to trash".into(),
        count => format!("Moved {count} to trash"),
    };
    let back = |session: Session| async move {
        for id in ids {
            session.bring_back(id).await?;
        }
        Ok(())
    };
    gone_and(words, back, then, cx);
}
