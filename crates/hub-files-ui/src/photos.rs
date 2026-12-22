use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, Entity, FocusHandle, Hsla, KeyDownEvent, MouseButton, Pixels, Role, ScrollEvent,
    ScrollHandle, SharedString, Task, Window, div, point, px, size, white,
};
use hub_app::{Account, Loaded, Section, failure, on_change, online};
use hub_client::{
    Error, Session,
    protocol::{Album, ChangeFile, Destination, NewTag, Person, PersonSummary, Space, WallPhoto},
};
use hub_ui::{ActiveStyle, Avatar, Button, Field, Icon, Kind, Notice, Segmented, StyledText, Tone, progress_ring};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{
    cover::{follow, photo, shade},
    motion::{Rise, mix},
    pick,
    pictures::Pictures,
    tile::{Being, tile},
    uploads::{Uploads, drop_zone},
    viewer::{Viewer, ViewerEvent},
    wall::{GAP, Wall, What},
};

pub const PHOTOS: Section =
    Section::new("photos", "Photos", Icon::Photos, |window, cx| cx.new(|cx| Photos::new(window, cx)).into())
        .glance(|_, cx| cx.new(crate::glance::Newest::new).into());

const TABS: &[&str] = &["Timeline", "Albums", "People"];
const EDGE: f32 = 36.;
/// Room for the years on the right.
const RAIL: f32 = 60.;
/// How high rows can be.
const ROWS: [f32; 6] = [96., 132., 176., 228., 300., 400.];
const MEMORIES: f32 = 252.;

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
}

/// A picture with a title on it, which opens something.
struct Card {
    title: SharedString,
    text: SharedString,
    cover: Uuid,
    opens: Showing,
}

#[derive(Default)]
struct Everybody {
    people: Vec<PersonSummary>,
    /// The newest photo of each, as their cover.
    faces: HashMap<Uuid, Uuid>,
}

pub struct Photos {
    wall: Loaded<Arc<Vec<WallPhoto>>>,
    albums: Loaded<Vec<Album>>,
    people: Loaded<Everybody>,
    loading: bool,
    /// Something changed since the last round began.
    outdated: bool,
    showing: Showing,
    /// What the current place shows, in order. `None` while it is on its way.
    shown: Option<Arc<Vec<WallPhoto>>>,
    unseen: u64,
    layout: Rc<Wall>,
    /// What the layout was made for.
    laid_out: Option<(f32, f32)>,
    arrived: Rise,
    row: usize,
    scroll: ScrollHandle,
    dragging_rail: bool,
    chosen: HashSet<Uuid>,
    /// Shift and a click choose everything from here.
    anchor: Option<usize>,
    viewer: Option<Entity<Viewer>>,
    search: Entity<InputState>,
    searching: Option<Task<()>>,
    pictures: Entity<Pictures>,
    uploads: Entity<Uploads>,
    trouble: Option<SharedString>,
    focus: FocusHandle,
}

impl Photos {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pictures = follow(cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Try “dog in the snow”"));
        cx.subscribe_in(&search, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.search_soon(cx),
            InputEvent::PressEnter { .. } => window.focus(&this.focus, cx),
            _ => {}
        })
        .detach();
        let uploads = Uploads::of(cx);
        cx.observe(&uploads, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            wall: Loaded::Loading,
            albums: Loaded::Loading,
            people: Loaded::Loading,
            loading: false,
            outdated: false,
            showing: Showing::Timeline,
            shown: None,
            unseen: 0,
            layout: Rc::default(),
            laid_out: None,
            arrived: Rise::now(260),
            row: 3,
            scroll: ScrollHandle::new(),
            dragging_rail: false,
            chosen: HashSet::new(),
            anchor: None,
            viewer: None,
            search,
            searching: None,
            pictures,
            uploads,
            trouble: None,
            focus,
        };
        this.load(cx);
        on_change(cx, &["files", "albums", "tags", "entities", "people"], |this, cx| this.load(cx));
        this
    }

    /// Fetches everything again. While somebody adds a thousand photos this is asked for all the time, so it takes one
    /// round after the other, with a pause in between.
    fn load(&mut self, cx: &mut Context<Self>) {
        const PAUSE: Duration = Duration::from_millis(400);
        self.outdated = true;
        if self.loading {
            return;
        }
        self.loading = true;
        cx.spawn(async move |this, cx| {
            while this.update(cx, |this, _| std::mem::take(&mut this.outdated)).unwrap_or(false) {
                let Ok((wall, albums, people)) =
                    this.update(cx, |_, cx| (fetch(cx, wall), fetch(cx, albums), fetch(cx, everybody)))
                else {
                    return;
                };
                let wall = wall.await;
                let _ = this.update(cx, |this, cx| {
                    let unchanged = matches!((&this.wall, &wall), (Loaded::Ready(old), Ok(new)) if old == new);
                    put(&mut this.wall, wall, &mut this.trouble, cx);
                    if !unchanged || !matches!(this.showing, Showing::Timeline) {
                        this.refill(cx);
                    }
                    cx.notify();
                });
                let albums = albums.await;
                let _ = this.update(cx, |this, cx| {
                    put(&mut this.albums, albums, &mut this.trouble, cx);
                    cx.notify();
                });
                let people = people.await;
                let _ = this.update(cx, |this, cx| {
                    put(&mut this.people, people, &mut this.trouble, cx);
                    cx.notify();
                });
                cx.background_executor().timer(PAUSE).await;
            }
            let _ = this.update(cx, |this, _| this.loading = false);
        })
        .detach();
    }

    fn go(&mut self, to: Showing, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(to, Showing::Found(_)) && !self.search.read(cx).value().is_empty() {
            self.search.update(cx, |search, cx| search.set_value("", window, cx));
        }
        self.show(to, cx);
        window.focus(&self.focus, cx);
    }

    fn show(&mut self, to: Showing, cx: &mut Context<Self>) {
        self.showing = to;
        self.shown = None;
        self.chosen.clear();
        self.anchor = None;
        self.arrived = Rise::now(260);
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.refill(cx);
        cx.notify();
    }

    /// Fetches or picks what the current place shows.
    fn refill(&mut self, cx: &mut Context<Self>) {
        let Some(wall) = self.wall.ready().cloned() else { return };
        self.laid_out = None;
        match self.showing.clone() {
            Showing::Timeline | Showing::Albums | Showing::People => self.shown = Some(wall),
            Showing::Memory(year) => {
                let today = jiff::ZonedDateTime::now().date();
                let photos = wall.iter().filter(|photo| is_memory(day(photo.taken_at), today, year));
                self.shown = Some(Arc::new(photos.cloned().collect()));
            }
            Showing::Album(album) => self.fetch(cx, async move |session: Session| {
                let mut ids = Vec::new();
                loop {
                    let page = session.album(album, ids.len()).await?;
                    if page.is_empty() {
                        return Ok((ids, 0));
                    }
                    ids.extend(page.iter().map(|file| file.id));
                }
            }),
            Showing::Person(person) => self.fetch(cx, async move |session: Session| {
                let mut ids = Vec::new();
                loop {
                    let page = session.photos_of(person, ids.len()).await?;
                    if page.is_empty() {
                        return Ok((ids, 0));
                    }
                    ids.extend(page.iter().map(|file| file.id));
                }
            }),
            Showing::Found(text) => self.fetch(cx, async move |session: Session| {
                let found = session.search(None, &text).await?;
                Ok((found.files.iter().map(|file| file.id).collect(), found.unseen))
            }),
        }
    }

    fn fetch<F>(&mut self, cx: &mut Context<Self>, call: impl FnOnce(Session) -> F)
    where
        F: Future<Output = Result<(Vec<Uuid>, u64), Error>> + Send + 'static,
    {
        let answer = online(cx, call(Account::session(cx)));
        let showing = self.showing.clone();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if this.showing != showing {
                    return;
                }
                match answer {
                    Ok((ids, unseen)) => {
                        let wall = this.wall.ready().cloned().unwrap_or_default();
                        let known: HashMap<Uuid, &WallPhoto> = wall.iter().map(|photo| (photo.id, photo)).collect();
                        let photos = ids.iter().filter_map(|id| known.get(id).copied().cloned()).collect();
                        this.shown = Some(Arc::new(photos));
                        this.unseen = unseen;
                        this.laid_out = None;
                    }
                    Err(error) => {
                        this.shown = Some(Arc::default());
                        this.trouble = Some(failure(&error, cx));
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            let _ = this.update(cx, |this, cx| {
                let text = this.search.read(cx).value().trim().to_owned();
                if !text.is_empty() {
                    // What was found before stays until there is something new.
                    let before = matches!(this.showing, Showing::Found(_)).then(|| this.shown.take()).flatten();
                    this.show(Showing::Found(text.into()), cx);
                    this.shown = before;
                } else if matches!(this.showing, Showing::Found(_)) {
                    this.show(Showing::Timeline, cx);
                }
            });
        }));
    }

    fn is_wall(&self) -> bool {
        !matches!(self.showing, Showing::Albums | Showing::People)
    }

    /// Photos of earlier years around today, and then the newest albums.
    fn memories(&self) -> Vec<Card> {
        let (Some(wall), Some(albums)) = (self.wall.ready(), self.albums.ready()) else { return Vec::new() };
        let today = jiff::ZonedDateTime::now().date();
        let mut cards: Vec<Card> = (1..=30)
            .filter_map(|ago| {
                let year = today.year() - ago;
                let photos: Vec<_> = wall.iter().filter(|photo| is_memory(day(photo.taken_at), today, year)).collect();
                let title = years_ago(ago);
                let cover = photos.get(photos.len() / 2)?.id;
                Some(Card { title, text: "Around this day".into(), cover, opens: Showing::Memory(year) })
            })
            .take(2)
            .collect();
        cards.extend(albums.iter().filter_map(album_card).take(4 - cards.len()));
        cards
    }

    fn choose(&mut self, index: usize, range: bool, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else { return };
        match self.anchor.filter(|_| range) {
            Some(anchor) => {
                let range = anchor.min(index)..=anchor.max(index).min(shown.len() - 1);
                self.chosen.extend(shown[range].iter().map(|photo| photo.id));
            }
            None => {
                let id = shown[index].id;
                if !self.chosen.remove(&id) {
                    self.chosen.insert(id);
                }
                self.anchor = Some(index);
            }
        }
        cx.notify();
    }

    fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.clone() else { return };
        let from = self.place_on_window(index);
        let people: Vec<Person> =
            self.people.ready().into_iter().flat_map(|all| &all.people).map(|person| person.person.clone()).collect();
        let viewer = cx.new(|cx| Viewer::new(shown, index, from, people, window, cx));
        cx.subscribe_in(&viewer, window, |this, viewer, event, window, cx| match event {
            ViewerEvent::Turned(photo) => this.reveal(*photo, cx),
            ViewerEvent::Closing(photo) => {
                let to = this.index_of(*photo).and_then(|index| this.place_on_window(index));
                viewer.update(cx, |viewer, _| viewer.land_on(to));
            }
            ViewerEvent::Closed => {
                this.viewer = None;
                window.focus(&this.focus, cx);
                cx.notify();
            }
        })
        .detach();
        self.viewer = Some(viewer);
        cx.notify();
    }

    /// The wall can change while a photo is open.
    fn index_of(&self, photo: Uuid) -> Option<usize> {
        self.shown.as_ref()?.iter().position(|shown| shown.id == photo)
    }

    /// Where a photo is on the window, if it can be seen.
    fn place_on_window(&self, index: usize) -> Option<Bounds<Pixels>> {
        let (left, top, width, height) = self.layout.find(index)?;
        let view = self.scroll.bounds();
        let origin = point(px(left + EDGE), px(top + self.lead())) + self.scroll.offset() + view.origin;
        let place = Bounds::new(origin, size(px(width), px(height)));
        place.intersects(&view).then_some(place)
    }

    /// Scrolls to a photo that is out of view.
    fn reveal(&mut self, photo: Uuid, cx: &mut Context<Self>) {
        if let Some((_, top, _, height)) = self.index_of(photo).and_then(|index| self.layout.find(index)) {
            let view = self.scroll.bounds().size.height.as_f32();
            let (top, offset) = (top + self.lead(), -self.scroll.offset().y.as_f32());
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

    /// What is above the wall and scrolls with it.
    fn lead(&self) -> f32 {
        if self.showing == Showing::Timeline && !self.memories().is_empty() { MEMORIES } else { 0. }
    }

    fn resize_rows(&mut self, by: isize, cx: &mut Context<Self>) {
        let row = self.row.saturating_add_signed(by).min(ROWS.len() - 1);
        if row != self.row {
            // The month in view stays in view.
            let share = -self.scroll.offset().y / self.scroll.max_offset().y.max(px(1.));
            self.row = row;
            self.laid_out = None;
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| {
                    this.scroll_to(share * this.scroll.max_offset().y.as_f32());
                    cx.notify();
                });
            });
            cx.notify();
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewer.is_some() {
            return;
        }
        let keys = &event.keystroke;
        match keys.key.as_str() {
            "escape" if !self.chosen.is_empty() => self.chosen.clear(),
            "escape" if self.showing != Showing::Timeline => self.go(self.back(), window, cx),
            "a" if keys.modifiers.secondary(cx) && self.is_wall() => {
                self.chosen = self.shown.iter().flat_map(|shown| shown.iter().map(|photo| photo.id)).collect();
            }
            "delete" if !self.chosen.is_empty() => self.trash(cx),
            "+" | "=" if keys.modifiers.secondary(cx) => self.resize_rows(1, cx),
            "-" if keys.modifiers.secondary(cx) => self.resize_rows(-1, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn back(&self) -> Showing {
        match self.showing {
            Showing::Album(_) => Showing::Albums,
            Showing::Person(_) => Showing::People,
            _ => Showing::Timeline,
        }
    }

    /// Does something with all chosen photos, then shows how things are now.
    fn with_chosen<F>(&mut self, cx: &mut Context<Self>, call: impl Fn(Session, Uuid) -> F + Send + 'static)
    where
        F: Future<Output = Result<(), Error>> + Send,
    {
        let session = Account::session(cx);
        let chosen: Vec<Uuid> = self.chosen.drain().collect();
        let answer = online(cx, async move {
            for id in chosen {
                call(session.clone(), id).await?;
            }
            Ok(())
        });
        self.finish(answer, cx);
    }

    fn finish(&mut self, answer: Task<Result<(), Error>>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                // What did change is heard from the hub.
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn trash(&mut self, cx: &mut Context<Self>) {
        self.with_chosen(cx, |session, id| async move { session.move_to_trash(id).await });
    }

    fn move_chosen(&mut self, space: Space, cx: &mut Context<Self>) {
        self.with_chosen(cx, move |session, id| async move {
            let change = ChangeFile { move_to: Some(Destination { space, parent: None }), ..Default::default() };
            session.change_file(id, &change).await.map(drop)
        });
    }

    fn header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let tab = match self.showing {
            Showing::Albums | Showing::Album(_) => 1,
            Showing::People | Showing::Person(_) => 2,
            _ => 0,
        };
        let this = cx.entity().downgrade();
        let tabs = Segmented::new("photo-tabs", TABS, tab, move |index, window, cx| {
            let to = [Showing::Timeline, Showing::Albums, Showing::People][index].clone();
            let _ = this.update(cx, |this, cx| this.go(to, window, cx));
        });
        let uploads = self.uploads.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(20.))
            .h(px(76.))
            .px(px(EDGE))
            .child(div().text_title(&style).child("Photos"))
            .child(tabs)
            .child(div().flex_1())
            .child(
                div()
                    .w(px(340.))
                    .flex_shrink(1.)
                    .min_w(px(160.))
                    .child(Field::new(&self.search, "Search").bare().icon(Icon::Search)),
            )
            .child(pick::upload_button(uploads))
    }

    /// The name of the place, when it is not one of the tabs.
    fn heading(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let count = self.shown.as_ref().map(|shown| shown.len());
        let (title, text): (SharedString, SharedString) = match &self.showing {
            Showing::Timeline | Showing::Albums | Showing::People => return None,
            Showing::Album(id) => {
                let album = self.albums.ready()?.iter().find(|album| album.id == *id)?;
                (album.name.clone().into(), self.span()?)
            }
            Showing::Person(id) => {
                let person = self.people.ready()?.people.iter().find(|person| person.person.id == *id)?;
                (person.person.name.clone().into(), photos(count? as u64))
            }
            Showing::Memory(year) => (format!("Around this day in {year}").into(), photos(count? as u64)),
            Showing::Found(text) => (format!("“{text}”").into(), photos(count? as u64)),
        };
        let unseen = matches!(self.showing, Showing::Found(_)) && self.unseen > 0;
        let back = self.back();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(EDGE))
                .pt(px(4.))
                .pb(px(18.))
                .child(
                    Button::icon_only("back", Icon::Back, "Back")
                        .on_click(cx.listener(move |this, _, window, cx| this.go(back.clone(), window, cx))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_subtitle(&style).child(title))
                        .child(div().text_caption(&style).child(text)),
                )
                .when(unseen, |this| {
                    this.child(div().flex_1()).child(
                        div()
                            .text_caption(&style)
                            .child(format!("Your hub still has to look at {}", photos(self.unseen))),
                    )
                })
                .into_any_element(),
        )
    }

    /// The days the shown photos are from.
    fn span(&self) -> Option<SharedString> {
        let shown = self.shown.as_ref()?;
        let days = || shown.iter().map(|photo| day(photo.taken_at));
        let (first, last) = (days().min()?, days().max()?);
        let days = match (first == last, first.year() == last.year()) {
            (true, _) => last.strftime("%-d %B %Y").to_string(),
            (_, true) => format!("{} to {}", first.strftime("%-d %B"), last.strftime("%-d %B %Y")),
            _ => format!("{} to {}", first.strftime("%-d %B %Y"), last.strftime("%-d %B %Y")),
        };
        Some(format!("{days}, {}", photos(shown.len() as u64)).into())
    }

    fn card(&self, n: usize, card: Card, height: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let radius = px(16.);
        let cover = self.wall.ready().and_then(|wall| wall.iter().find(|photo| photo.id == card.cover)).cloned();
        let hovered = window.use_keyed_state(("card", n), cx, |_, _| false);
        let lift = crate::motion::spring(("card-lift", n), f32::from(*hovered.read(cx)), window, cx);
        let opens = card.opens;
        div()
            .id(("card", n))
            .role(Role::Button)
            .aria_label(card.title.clone())
            .relative()
            .flex_1()
            .min_w(px(120.))
            .h(height)
            .rounded(radius)
            .bg(style.colors.control_disabled)
            .cursor_pointer()
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                })
            })
            .on_click(cx.listener(move |this, _, window, cx| this.go(opens.clone(), window, cx)))
            .children(cover.map(|cover| photo(&cover, false, radius, mix(1., 1.05, lift), &self.pictures, window, cx)))
            .child(shade(radius, 0.72))
            .child(
                div()
                    .absolute()
                    .left(px(18.))
                    .right(px(18.))
                    .bottom(px(14.))
                    .child(
                        div().text_caption(&style).text_color(Hsla { a: 0.82, ..white() }).truncate().child(card.text),
                    )
                    .child(div().text_subtitle(&style).text_color(white()).truncate().child(card.title)),
            )
            .into_any_element()
    }

    fn cards(&self, cards: Vec<Card>, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const LEAST: f32 = 230.;
        let columns = ((width + 16.) / (LEAST + 16.)).floor().max(1.) as usize;
        let mut rows = Vec::new();
        let mut cards = cards.into_iter().enumerate().peekable();
        while cards.peek().is_some() {
            let mut row: Vec<AnyElement> =
                cards.by_ref().take(columns).map(|(n, card)| self.card(n, card, px(220.), window, cx)).collect();
            row.extend((row.len()..columns).map(|_| div().flex_1().min_w(px(120.)).into_any_element()));
            rows.push(div().flex().gap(px(16.)).children(row));
        }
        div().flex().flex_col().gap(px(16.)).px(px(EDGE)).pt(px(8.)).pb(px(48.)).children(rows).into_any_element()
    }

    fn strips(&self, shown: &Arc<Vec<WallPhoto>>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let view = self.scroll.bounds().size.height.max(px(400.)).as_f32();
        let top = -self.scroll.offset().y.as_f32() - self.lead();
        // Half a window more on either side, so that pictures are there when they come into view.
        let layout = self.layout.clone();
        let away = self.viewer.as_ref().map(|viewer| viewer.read(cx).current());
        let mut elements = Vec::new();
        for strip in layout.between(top - view / 2., top + view * 1.5) {
            match &strip.what {
                What::Month(month, count) => {
                    let heading = div()
                        .absolute()
                        .top(px(strip.top))
                        .left(px(EDGE))
                        .right(px(RAIL))
                        .h(px(strip.height - 14.))
                        .flex()
                        .items_end()
                        .gap(px(10.))
                        .child(div().text_title(&style).child(month.strftime("%B").to_string()))
                        .child(
                            div()
                                .text_title(&style)
                                .font_weight(gpui_kit::FontWeight::LIGHT)
                                .text_color(style.colors.text_tertiary)
                                .child(month.strftime("%Y").to_string()),
                        )
                        .child(div().flex_1())
                        .child(div().text_caption(&style).pb(px(6.)).child(photos(*count as u64)));
                    elements.push(heading.into_any_element());
                }
                What::Photos(cells) => {
                    for cell in cells {
                        let photo = &shown[cell.index];
                        let being = Being {
                            chosen: self.chosen.contains(&photo.id),
                            choosing: !self.chosen.is_empty(),
                            away: away == Some(photo.id),
                        };
                        let place = Bounds::new(
                            point(px(cell.left + EDGE), px(strip.top)),
                            size(px(cell.width), px(strip.height - GAP)),
                        );
                        let index = cell.index;
                        let this = cx.entity().downgrade();
                        let on_click = move |corner: bool,
                                             event: &gpui_kit::ClickEvent,
                                             window: &mut Window,
                                             cx: &mut gpui_kit::App| {
                            let keys = event.modifiers();
                            let _ = this.update(cx, |this, cx| {
                                if corner || being.choosing || keys.secondary(cx) || keys.shift {
                                    this.choose(index, keys.shift, cx);
                                } else {
                                    this.open(index, window, cx);
                                }
                            });
                        };
                        elements
                            .push(tile(photo, place, being, &self.pictures, on_click, window, cx).into_any_element());
                    }
                }
            }
        }
        elements
    }

    /// The years on the right. Dragging along them flies through time.
    fn rail(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let style = cx.style();
        let most = self.scroll.max_offset().y.as_f32();
        let track = self.scroll.bounds().size.height.as_f32() - 48.;
        if self.showing != Showing::Timeline || most < 600. || track < 200. {
            return None;
        }
        let (lead, total) = (self.lead(), self.layout.height + self.lead());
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
        let jump = move |this: &mut Self, y: Pixels, cx: &mut Context<Self>| {
            this.scroll_to((y.as_f32() - origin) / track * most);
            cx.notify();
        };
        Some(
            div()
                .id("years")
                .group("years")
                .absolute()
                .top(px(24.))
                .right_0()
                .w(px(RAIL + 8.))
                .h(px(track))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui_kit::MouseDownEvent, _, cx| {
                        this.dragging_rail = true;
                        jump(this, event.position.y, cx);
                    }),
                )
                .children(years.into_iter().map(|(year, y)| {
                    div().absolute().right(px(16.)).top(px(y)).text_caption(&style).child(year.to_string())
                }))
                .child(
                    div()
                        .absolute()
                        .right(px(6.))
                        .top(px(thumb - 16.))
                        .w(px(4.))
                        .h(px(32.))
                        .rounded_full()
                        .bg(if self.dragging_rail { style.colors.accent } else { style.colors.text_disabled }),
                )
                .children(month.filter(|_| self.dragging_rail).map(|month| {
                    div()
                        .absolute()
                        .right(px(22.))
                        .top(px(thumb - 18.))
                        .px(px(14.))
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .shadow_lg()
                        .bg(style.colors.accent)
                        .text_strong(&style)
                        .text_color(style.colors.on_accent)
                        .whitespace_nowrap()
                        .child(month.strftime("%B %Y").to_string())
                })),
        )
    }

    /// What can be done with the chosen photos.
    fn actions(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let style = cx.style();
        let up = crate::motion::spring("actions", f32::from(!self.chosen.is_empty()), window, cx);
        if up < 0.01 {
            return None;
        }
        let all_mine = self.shown.iter().flat_map(|shown| shown.iter()).filter(|p| self.chosen.contains(&p.id));
        let (private, shared): (Vec<_>, Vec<_>) = all_mine.partition(|photo| photo.space == Space::Private);
        let (to, words, icon) = if shared.is_empty() && !private.is_empty() {
            (Space::Household, "Share at home", Icon::People)
        } else {
            (Space::Private, "Only for me", Icon::Lock)
        };
        let this = cx.entity().downgrade();
        let into_album = pick::album(
            "chosen-album",
            pick::quiet("chosen-album-button", "Add to an album", Icon::Album),
            self.albums.ready().cloned().unwrap_or_default(),
            if shared.is_empty() { Space::Private } else { Space::Household },
            {
                let this = this.clone();
                move |album, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.with_chosen(cx, move |session, id| async move { session.add_to_album(album, id).await })
                    });
                }
            },
        );
        let people =
            self.people.ready().into_iter().flat_map(|all| &all.people).map(|person| person.person.clone()).collect();
        let person = pick::person(
            "chosen-person",
            pick::quiet("chosen-person-button", "Who is it?", Icon::Person),
            people,
            move |person, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.with_chosen(cx, move |session, id| {
                        let tag = NewTag { person: person.id, home: None, name: person.name.clone(), face: None };
                        async move { session.add_tag(id, &tag).await.map(drop) }
                    })
                });
            },
        );
        Some(
            div().absolute().left_0().right_0().bottom(px(24. - 80. * (1. - up))).flex().justify_center().child(
                div()
                    .id("actions")
                    .occlude()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(56.))
                    .pl(px(20.))
                    .pr(px(10.))
                    .rounded_full()
                    .border_1()
                    .border_color(style.colors.card_border)
                    .bg(style.colors.flyout)
                    .shadow_xl()
                    .child(div().text_strong(&style).pr(px(10.)).child(format!("{} chosen", self.chosen.len())))
                    .child(into_album)
                    .child(person)
                    .child(
                        Button::new("chosen-space", words)
                            .icon(icon)
                            .kind(Kind::Subtle)
                            .on_click(cx.listener(move |this, _, _, cx| this.move_chosen(to, cx))),
                    )
                    .child(
                        Button::icon_only("chosen-trash", Icon::Delete, "Move to the trash")
                            .on_click(cx.listener(|this, _, _, cx| this.trash(cx))),
                    )
                    .child(Button::icon_only("chosen-none", Icon::Close, "Choose nothing").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.chosen.clear();
                            cx.notify();
                        },
                    ))),
            ),
        )
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (icon, title, text) = match self.showing {
            Showing::Found(_) => (Icon::Search, "Nothing found", "Try other words, or the name of somebody at home."),
            Showing::Album(_) => (Icon::Album, "This album is empty", "Choose photos and put them in here."),
            Showing::Person(_) => (Icon::Person, "Not in any photo yet", "Open a photo to say who is in it."),
            _ => (Icon::Photos, "Your photos will live here", "Drop some into this window, or use the button above."),
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .pt(px(120.))
            .child(icon.size(px(40.)).text_color(style.colors.text_tertiary))
            .child(div().pt(px(8.)).text_subtitle(&style).child(title))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(text))
            .into_any_element()
    }

    fn content(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match &self.showing {
            Showing::Albums => {
                let cards: Vec<Card> = self.albums.ready().into_iter().flatten().filter_map(album_card).collect();
                return self.cards(cards, width - 2. * EDGE, window, cx);
            }
            Showing::People => return self.everybody(window, cx),
            _ => {}
        }
        let Some(shown) = self.shown.clone() else {
            return match &self.wall {
                Loaded::Failed(words) => div()
                    .px(px(EDGE))
                    .child(Notice::new(Tone::Critical, "Your photos could not be loaded").text(words.clone()))
                    .into_any_element(),
                _ => div()
                    .flex()
                    .justify_center()
                    .pt(px(120.))
                    .child(progress_ring("loading", px(28.), cx))
                    .into_any_element(),
            };
        };
        if shown.is_empty() {
            return self.nothing(cx);
        }
        let timeline = self.showing == Showing::Timeline;
        let inner = width - 2. * EDGE - if timeline { RAIL - EDGE } else { 0. };
        let row = ROWS[self.row];
        if self.laid_out != Some((inner, row)) {
            self.layout = Rc::new(Wall::new(&shown, inner, row, timeline, &TimeZone::system()));
            self.laid_out = Some((inner, row));
        }
        let memories = if timeline { self.memories() } else { Vec::new() };
        let lead = (!memories.is_empty()).then(|| {
            let cards: Vec<AnyElement> = memories
                .into_iter()
                .enumerate()
                .map(|(n, card)| self.card(n, card, px(MEMORIES - 12.), window, cx))
                .collect();
            div().h(px(MEMORIES)).pl(px(EDGE)).pr(px(RAIL)).flex().gap(px(16.)).children(cards)
        });
        let strips = self.strips(&shown, window, cx);
        div().children(lead).child(div().relative().h(px(self.layout.height + 60.)).children(strips)).into_any_element()
    }

    fn everybody(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let wall = self.wall.ready().cloned().unwrap_or_default();
        let people: Vec<_> = self.people.ready().into_iter().flat_map(|all| &all.people).cloned().collect();
        let people: Vec<AnyElement> = people
            .into_iter()
            .map(|person| {
                let id = person.person.id;
                let cover = self
                    .people
                    .ready()
                    .and_then(|all| all.faces.get(&id))
                    .and_then(|face| wall.iter().find(|photo| photo.id == *face));
                let ring = px(148.);
                let portrait = match cover {
                    Some(cover) => div()
                        .relative()
                        .size(ring)
                        .child(photo(cover, false, ring / 2., 1., &self.pictures, window, cx))
                        .child(
                            div()
                                .absolute()
                                .right_0()
                                .bottom_0()
                                .rounded_full()
                                .border_4()
                                .border_color(style.colors.flyout)
                                .child(Avatar::new(person.person.name.clone()).size(px(44.))),
                        ),
                    None => div().child(Avatar::new(person.person.name.clone()).size(ring)),
                };
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(person.person.name.clone())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .p(px(18.))
                    .rounded(px(20.))
                    .cursor_pointer()
                    .hover(|this| this.bg(style.colors.subtle_hover))
                    .active(|this| this.bg(style.colors.subtle_pressed))
                    .on_click(cx.listener(move |this, _, window, cx| this.go(Showing::Person(id), window, cx)))
                    .child(portrait)
                    .child(div().text_strong(&style).child(person.person.name))
                    .into_any_element()
            })
            .collect();
        div().flex().flex_wrap().gap(px(12.)).px(px(EDGE - 18.)).pb(px(48.)).children(people).into_any_element()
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

async fn wall(session: Session) -> Result<Arc<Vec<WallPhoto>>, Error> {
    session.wall().await.map(Arc::new)
}

async fn albums(session: Session) -> Result<Vec<Album>, Error> {
    session.albums().await
}

/// Everybody, with the newest photo of each.
async fn everybody(session: Session) -> Result<Everybody, Error> {
    let people = session.people().await?;
    let mut faces = HashMap::new();
    for person in &people {
        if let Some(photo) = session.photos_of(person.person.id, 0).await?.first() {
            faces.insert(person.person.id, photo.id);
        }
    }
    Ok(Everybody { people, faces })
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

fn years_ago(years: i16) -> SharedString {
    const WORDS: [&str; 9] = ["Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten"];
    match years {
        1 => "One year ago".into(),
        2..=10 => format!("{} years ago", WORDS[years as usize - 2]).into(),
        _ => format!("{years} years ago").into(),
    }
}

fn day(moment: Timestamp) -> Date {
    moment.to_zoned_datetime(TimeZone::system()).date()
}

/// Whether a day of `year` is within three days of today's anniversary.
fn is_memory(day: Date, today: Date, year: i16) -> bool {
    let anniversary = today.with().year(year).build().or_else(|_| Date::new(year, 2, 28));
    anniversary
        .is_ok_and(|anniversary| (day - anniversary).get_days().abs() <= 3 && (day - anniversary).get_months() == 0)
}

fn album_card(album: &Album) -> Option<Card> {
    let text = if album.space == Space::Private {
        format!("Only you, {}", photos(album.count))
    } else {
        photos(album.count).to_string()
    };
    Some(Card {
        title: album.name.clone().into(),
        text: text.into(),
        cover: album.cover?,
        opens: Showing::Album(album.id),
    })
}

fn photos(count: u64) -> SharedString {
    if count == 1 { "1 photo".into() } else { format!("{count} photos").into() }
}

impl Render for Photos {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The first time round the page has not been measured yet.
        let width = match self.scroll.bounds().size.width.as_f32() {
            0. => {
                window.request_animation_frame();
                800.
            }
            width => width,
        };
        let arrived = self.arrived.at(window, cx);
        let content = self.content(width, window, cx);
        let heading = self.heading(cx);
        let page = div()
            .id("photos-page")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(|this, event: &gpui_kit::MouseMoveEvent, _, cx| {
                if this.dragging_rail {
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.dragging_rail = false;
                    } else {
                        let view = this.scroll.bounds();
                        let share = (event.position.y - view.origin.y - px(24.)) / (view.size.height - px(48.));
                        this.scroll_to(share * this.scroll.max_offset().y.as_f32());
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging_rail = false;
                    cx.notify();
                }),
            )
            .child(self.header(cx))
            .children(self.trouble.clone().map(|words| {
                div().px(px(EDGE)).pb(px(12.)).child(Notice::new(Tone::Critical, "That did not work").text(words))
            }))
            .children(heading)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("wall")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                                if event.modifiers.secondary(cx) {
                                    let up = event.delta.pixel_delta(px(20.)).y > px(0.);
                                    this.resize_rows(if up { 1 } else { -1 }, cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .child(div().opacity(arrived).mt(px(14. * (1. - arrived))).child(content)),
                    )
                    .children(self.rail(cx)),
            )
            .children(self.actions(window, cx));
        let page = page.child(self.uploads.clone()).children(self.viewer.clone());
        drop_zone(page, self.uploads.clone(), None, true, cx)
    }
}
