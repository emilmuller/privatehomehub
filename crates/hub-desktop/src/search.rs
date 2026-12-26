//! One field for everything. It finds places, what can be made and everything that the hub keeps, it adds what somebody
//! types to a calendar (see [`add`]), and it asks the assistant.
//!
//! What the hub keeps comes from its own search, in one order, whatever it is. A section only adds what the hub cannot
//! find, see [`hub_app::Section::finds`]: devices, where people are, and what is written in chats, which only this
//! computer can read.
//!
//! As long as nothing is typed, it is where everything starts: every app with its icon, what can be made, and the account.
//! What can go wrong if nobody does anything stands above the apps.
//!
//! It is a small window over whatever somebody does, and gone with the next click. Where there is no Home, it also is a
//! window that stays, which comes when somebody opens the app itself, see [`start`].

mod add;
mod apps;
pub mod start;

use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyWindowHandle, App, Context, Div, Entity, KeyBinding, Pixels, Role, ScrollHandle,
    SharedString, Stateful, Task, Window, actions, div, px, size,
};
use hub_app::{
    Account, Hit, OpenSearch, SEARCH_ADD_ASK, bring_back, gather, go_to_and, keep_half_written, on_badges, online,
    open_window_set, show_twice, shown_in, window_count, window_sets,
};
use hub_calendar_ui::ToAdd;
use hub_client::protocol::{
    notices::Weight,
    search::{Find, Found},
};
use hub_day_ui::{ATTENTION, Today};
use hub_files_ui::Shelf;
use hub_find_ui::{PICTURE_GAP, hit};
use hub_pages_ui::{
    Leaves, account_menu,
    behind::Behind,
    dock::Entry,
    leads,
    sections::{all_places, creates, on_places, sections},
};
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, Button, FLOATING_SHADOW, Follows, Icon, Kind, Profile, Scrolls, Style, StyledText, TILE_RADIUS,
    clear_glass, high, progress_ring, shortcut, smooth,
};
use hub_views::search::{FILTERS, fits, is_said_to_somebody, names_photos};
use hub_widgets_ui::{Offer, offer_no_more, show_gallery};

use crate::{
    assistant_panel, desk,
    floating::{self, Stand},
    leaves,
    single::Ask,
    window_menu,
};

actions!(finder, [Up, Down, Left, Right, Take, Leave, NextFilter, LastFilter]);

/// Where the keys of the search count.
const CONTEXT: &str = "Finder";
/// Which one of the [`floating`] windows it is.
const SEARCH: &str = "search";
const WIDTH: Pixels = px(640.);
/// As high as it gets: with all apps, and with what was found.
const APPS_HIGH: Pixels = px(580.);
const RESULTS_HIGH: Pixels = px(500.);
/// Between the last letter and the question to the hub.
const PAUSE: Duration = Duration::from_millis(100);
/// After this somebody has probably typed what they mean. Then the hub also looks for the meaning, which takes longer.
const THOUGHT: Duration = Duration::from_millis(250);
/// How many places and commands come before what is in them.
const PLACES: usize = 4;
/// How many a section adds.
const FROM_SECTION: usize = 4;
/// How many there are at first, and how many more each time.
const AT_FIRST: u32 = 10;
const MORE: u32 = 20;

/// How many photos there are next to each other, and how many apps.
const PICTURES: usize = 5;
const APPS: usize = 6;
/// How high the field is, and the line with the kinds under it.
const HEAD: f32 = 54.;
const FILTERS_HIGH: Pixels = px(35.);
/// The line at the bottom with the account.
const FOOT: Pixels = px(48.);
/// Left and right of everything in the list.
const BESIDE: f32 = 6.;

/// What stands over everything that the hub found.
const RESULTS: &str = "Results";

pub fn init(cx: &mut App) {
    let keys = format!("{CONTEXT} > Input");
    cx.bind_keys([
        KeyBinding::new("up", Up, Some(&keys)),
        KeyBinding::new("down", Down, Some(&keys)),
        KeyBinding::new("left", Left, Some(&keys)),
        KeyBinding::new("right", Right, Some(&keys)),
        KeyBinding::new("enter", Take, Some(&keys)),
        KeyBinding::new("escape", Leave, Some(&keys)),
        KeyBinding::new("tab", NextFilter, Some(&keys)),
        KeyBinding::new("shift-tab", LastFilter, Some(&keys)),
    ]);
    cx.set_global(OpenSearch(open));
}

/// Opens it over the window that is in front, or closes it again.
pub fn open(cx: &mut App) {
    if !Account::is_in(cx) {
        return desk::does(Ask::Search, cx);
    }
    // The start window has the same field already.
    if !start::go_to_field(cx) {
        floating::toggle(SEARCH, size(WIDTH, APPS_HIGH), Finder::passing, cx);
    }
}

/// How the things of a group are drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Look {
    Lines,
    /// What was understood of what they type, or one line about it.
    Add,
    /// Next to each other, with a line under them about the one that is chosen.
    Photos,
    /// Next to each other, each with its name.
    Apps,
    /// All in one line, each as it will be on the desktop.
    Widgets,
}

impl Look {
    fn columns(self) -> usize {
        match self {
            Self::Lines | Self::Add => 1,
            Self::Photos => PICTURES,
            Self::Apps => APPS,
            // Never more than there are apps, as each is at least as wide.
            Self::Widgets => APPS,
        }
    }
}

/// What was found in one section.
#[derive(Clone)]
struct Group {
    name: SharedString,
    hits: Vec<Hit>,
    look: Look,
    /// More of the same comes with the next page of the hub.
    is_from_hub: bool,
    /// What somebody can ask the assistant. The answer comes right here.
    question: Option<String>,
}

impl Group {
    fn new(name: impl Into<SharedString>, hits: Vec<Hit>) -> Self {
        Self { name: name.into(), hits, look: Look::Lines, is_from_hub: false, question: None }
    }

    fn shape(&self) -> Shape {
        Shape { count: self.hits.len(), columns: self.look.columns() }
    }
}

/// How the things of one group stand.
#[derive(Debug, Clone, Copy)]
struct Shape {
    count: usize,
    columns: usize,
}

/// Which one is above or below another one, counted through all groups. After the last line comes the first one again.
fn next_line(shapes: &[Shape], chosen: usize, down: bool) -> usize {
    let lines: Vec<(usize, usize)> = {
        let mut first = 0;
        let mut lines = Vec::new();
        for Shape { count, columns } in shapes {
            lines.extend((0..*count).step_by(*columns).map(|at| (first + at, (*columns).min(count - at))));
            first += count;
        }
        lines
    };
    let Some(now) = lines.iter().position(|(first, count)| (*first..first + count).contains(&chosen)) else { return 0 };
    let next = if down { (now + 1) % lines.len() } else { (now + lines.len() - 1) % lines.len() };
    let (first, count) = lines[next];
    first + (chosen - lines[now].0).min(count - 1)
}

/// What the hub found, the best first.
#[derive(Default)]
struct Results {
    finds: Vec<Found>,
    /// How many there are on all pages.
    total: u32,
    is_loading: bool,
}

struct Finder {
    words: Entity<InputState>,
    /// What is behind it if it is the start window, which stays.
    behind: Option<Entity<Behind>>,
    /// Where somebody was when they began to search.
    from: Option<AnyWindowHandle>,
    /// Which of the [`FILTERS`].
    filter: usize,
    /// What needs somebody. It neither comes nor goes under the pointer, because the apps move with it.
    attention: Option<Hit>,
    is_under_pointer: bool,
    /// Widgets that somebody may not know of yet. Only the start window has them.
    offers: Vec<Offer>,
    /// Everybody who uses this computer.
    leaves: Leaves,
    /// All of them, or none once somebody types something.
    apps: Vec<Entry>,
    /// Where to go and what to make, as far as it fits what is typed.
    known: Vec<Group>,
    results: Results,
    to_add: Entity<ToAdd>,
    /// Somebody chose the line that adds something, and sees all of that now.
    opens_to_add: bool,
    /// Somebody pressed Enter before it was clear whether there is something to add.
    takes_when_read: bool,
    /// What was just added.
    said: Option<SharedString>,
    /// In a fixed order, so that nothing jumps when one section is faster than another.
    sections: Vec<Group>,
    chosen: usize,
    /// They went through the list. What they chose stays chosen when more is found.
    has_moved: bool,
    asking: Vec<Task<()>>,
    shelf: Shelf,
    scroll: ScrollHandle,
    _follows: Follows,
}

impl Finder {
    /// One that is gone with the next click elsewhere.
    fn passing(from: Option<AnyWindowHandle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(from, None, window, cx)
    }

    fn new(
        from: Option<AnyWindowHandle>,
        behind: Option<Entity<Behind>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stays = behind.is_some();
        let words = cx.new(|cx| InputState::new(window, cx));
        words.update(cx, |words, cx| words.focus(window, cx));
        cx.subscribe_in(&words, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.look(cx);
            }
        })
        .detach();
        let to_add = cx.new(ToAdd::new);
        cx.subscribe_in(&to_add, window, Self::hear).detach();
        cx.observe_in(&to_add, window, |this, to_add, window, cx| {
            this.change(cx, |this, cx| this.keep_begun(cx));
            if !to_add.read(cx).is_reading() && std::mem::take(&mut this.takes_when_read) {
                this.take_marked(window, cx);
            }
        })
        .detach();
        on_places(cx, Self::look_again);
        on_badges(cx, Self::look_again);
        let today = Today::of(cx);
        cx.observe(&today, |this, _, cx| this.attend(cx)).detach();
        if stays {
            Offer::when_known(cx, |this, cx| {
                this.offers = Offer::some(apps::fit, cx);
                this.change(cx, Self::offer);
            });
        }
        let mut this = Self {
            words,
            behind,
            from,
            filter: 0,
            attention: attention(cx),
            // The small one is only there for a moment, and stays as it opened.
            is_under_pointer: !stays,
            offers: if stays { Offer::some(apps::fit, cx) } else { Vec::new() },
            leaves: leaves::all(),
            apps: Vec::new(),
            known: Vec::new(),
            results: Results::default(),
            to_add,
            opens_to_add: false,
            takes_when_read: false,
            said: None,
            sections: Vec::new(),
            chosen: 0,
            has_moved: false,
            asking: Vec::new(),
            shelf: Shelf::new(cx),
            scroll: ScrollHandle::new(),
            _follows: Style::follow_system(window, cx),
        };
        this.look(cx);
        if !stays {
            this.go_on_with_begun(window, cx);
        }
        this
    }

    /// Whether it is the start window.
    fn stays(&self) -> bool {
        self.behind.is_some()
    }

    /// Looks for what somebody typed, everywhere at once.
    fn look(&mut self, cx: &mut Context<Self>) {
        let words = self.words.read(cx).value().trim().to_owned();
        let small = words.to_lowercase();
        (self.chosen, self.has_moved, self.opens_to_add, self.takes_when_read) = (0, false, false, false);
        self.scroll.scroll_to_item(0);
        self.asking.clear();
        self.to_add.update(cx, |to_add, cx| to_add.read(&words, cx));
        cx.notify();
        if words.is_empty() {
            (self.filter, self.results) = (0, Results::default());
            self.sections.clear();
            return self.offer(cx);
        }
        let mut known: Vec<Hit> = known(true, self.from, cx).into_iter().flat_map(|group| group.hits).collect();
        known.retain(|hit| fits(&hit.title, &small).is_some());
        known.sort_by_key(|hit| fits(&hit.title, &small));
        known.truncate(PLACES);
        self.apps.clear();
        self.known = if self.filter == 0 { vec![Group::new("Go to", known)] } else { Vec::new() };
        self.ask_hub(cx);

        let before = std::mem::take(&mut self.sections);
        for section in sections().filter(|section| self.filter == 0 && section.is_for_me(cx)) {
            let Some(find) = section.find else { continue };
            // Until the answer is there, the last one stays, so that nothing flickers.
            let name = section.name_here(cx);
            let hits = before.iter().find(|group| group.name == name).map(|group| group.hits.clone());
            let at = self.sections.len();
            self.sections.push(Group::new(name, hits.unwrap_or_default()));
            let words = small.clone();
            self.asking.push(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let found = cx.update(|cx| find(&words, cx)).await;
                let _ = this.update(cx, |this, cx| this.change(cx, |this, _| this.sections[at].hits = found));
            }));
        }
    }

    /// Everything there is, for somebody who has not typed anything.
    fn offer(&mut self, cx: &mut Context<Self>) {
        self.apps = apps::all(cx);
        let attention = self.attention.iter().map(|hit| Group::new("", vec![hit.clone()]));
        self.known = attention.chain(known(false, self.from, cx)).collect();
        if !self.offers.is_empty() {
            // Right after the apps, where somebody sees them.
            let at = self.known.iter().position(|group| group.look == Look::Apps).map_or(0, |apps| apps + 1);
            let hits = self.offers.iter().map(|offer| Hit::apart(Icon::Add, offer.name.clone(), "Widget", |_| {}));
            let widgets = Group { look: Look::Widgets, ..Group::new("Add widgets to your desktop", hits.collect()) };
            self.known.insert(at, widgets);
        }
    }

    /// Something else may need somebody now.
    fn attend(&mut self, cx: &mut Context<Self>) {
        let now = attention(cx);
        let says = |hit: &Option<Hit>| hit.as_ref().map(|hit| (hit.text.clone(), hit.note.clone()));
        let moves_apps = now.is_some() != self.attention.is_some();
        if says(&now) != says(&self.attention) && !(moves_apps && self.is_under_pointer) {
            self.attention = now;
            self.look_again(cx);
        }
    }

    /// The pointer has left the start window.
    fn pointer_leaves(&mut self, cx: &mut Context<Self>) {
        self.is_under_pointer = false;
        self.attend(cx);
        if !self.apps.is_empty() {
            (self.chosen, self.has_moved) = (0, false);
        }
        cx.notify();
    }

    /// What Enter opens. A window that stays only shows that once somebody goes through it.
    fn marked(&self) -> Option<usize> {
        (!self.stays() || self.has_moved || self.apps.is_empty()).then_some(self.chosen)
    }

    /// Makes room for what opens now, unless this window stays.
    fn leave(&self) -> fn(&mut Window, &mut App) {
        if self.stays() { |_, _| () } else { |window, cx| floating::close(SEARCH, window, cx) }
    }

    /// Something is new in an app, there is another app, or somebody put them in another order.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        if !self.apps.is_empty() {
            self.change(cx, Self::offer);
        }
    }

    /// Asks for the words first, and for what they mean as soon as somebody stops typing.
    fn ask_hub(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let kinds = FILTERS[self.filter].kinds();
        let text = self.words.read(cx).value().trim().to_owned();
        let quick = Find { text, kinds, most: AT_FIRST, is_typing: true, ..Find::default() };
        self.results.is_loading = true;
        self.asking.push(cx.spawn(async move |this, cx| {
            for (pause, is_typing) in [(PAUSE, true), (THOUGHT, false)] {
                cx.background_executor().timer(pause).await;
                let (session, find) = (session.clone(), Find { is_typing, ..quick.clone() });
                let answer = cx.update(|cx| online(cx, async move { session.find(&find).await })).await;
                let is_there = this.update(cx, |this, cx| {
                    this.change(cx, |this, _| {
                        this.results.is_loading = is_typing;
                        if let Ok(finds) = answer {
                            (this.results.finds, this.results.total) = (finds.finds, finds.total);
                        }
                    });
                });
                if is_there.is_err() {
                    return;
                }
            }
        }));
    }

    /// The next page.
    fn find_more(&mut self, cx: &mut Context<Self>) {
        if self.results.is_loading {
            return;
        }
        self.results.is_loading = true;
        let session = Account::session(cx);
        let find = Find {
            text: self.words.read(cx).value().trim().to_owned(),
            kinds: FILTERS[self.filter].kinds(),
            skip: self.results.finds.len() as u32,
            most: MORE,
            ..Find::default()
        };
        let answer = online(cx, async move { session.find(&find).await });
        self.asking.push(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.change(cx, |this, _| {
                    this.results.is_loading = false;
                    if let Ok(finds) = answer {
                        this.results.finds.extend(finds.finds);
                        this.results.total = finds.total;
                    }
                });
            });
        }));
        cx.notify();
    }

    /// Changes what is in the list. What somebody chose stays chosen, wherever it is then.
    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Self, &mut Context<Self>)) {
        let before = self.hits(cx).into_iter().nth(self.chosen).filter(|_| self.has_moved);
        change(self, cx);
        let hits = self.hits(cx);
        let is_same =
            |hit: &Hit| before.as_ref().is_some_and(|before| (&before.title, &before.note) == (&hit.title, &hit.note));
        self.chosen = hits.iter().position(is_same).unwrap_or_else(|| self.chosen.min(hits.len().saturating_sub(1)));
        cx.notify();
    }

    fn turn_to(&mut self, filter: usize, cx: &mut Context<Self>) {
        if self.words.read(cx).value().trim().is_empty() {
            return;
        }
        if self.filter != filter {
            // What was found of the last kind is none of this one.
            (self.filter, self.results) = (filter, Results::default());
            self.sections.clear();
            self.look(cx);
        }
    }

    /// Everything in the list, in its order. To ask comes last if somebody looks for something, and first if they say a
    /// whole sentence, because that is what Enter does.
    fn groups(&self, cx: &App) -> Vec<Group> {
        let words = self.words.read(cx).value().trim().to_owned();
        let mut groups = self.known.clone();
        if words.is_empty() {
            return groups;
        }
        let results: Vec<Hit> = self.results.finds.iter().map(|found| hit(found, cx)).collect();
        // People know a photo when they see it. The photos come first if the best result is one, or if somebody says so.
        let photos_first = names_photos(&words) || results.first().is_some_and(|hit| hit.picture.is_some());
        let (photos, results): (Vec<Hit>, Vec<Hit>) = results.into_iter().partition(|hit| hit.picture.is_some());
        let photos = Group { look: Look::Photos, is_from_hub: true, ..Group::new("Photos", photos) };
        let results = Group { is_from_hub: true, ..Group::new(RESULTS, results) };
        let others = self.sections.iter().map(|group| {
            let hits = group.hits.iter().take(FROM_SECTION).cloned().collect();
            Group::new(group.name.clone(), hits)
        });
        groups.extend(if photos_first { [photos, results] } else { [results, photos] });
        groups.extend(others);
        groups.retain(|group| !group.hits.is_empty());

        let mut known = self.known.iter().flat_map(|group| &group.hits);
        let is_place = known.any(|hit| hit.title.to_lowercase() == words.to_lowercase());
        let is_first = is_said_to_somebody(&words) && !is_place;
        let at = if is_first { 0 } else { groups.len() };
        let mut ask = Hit::new(Icon::Assistant, format!("Ask your assistant: {words}"), "", |_, _| {});
        ask.is_accent = true;
        groups.insert(at, Group { question: Some(words), ..Group::new("", vec![ask]) });
        // What it adds stands right beside that. The filters are for whoever looks for something.
        if let Some((add, goes_first)) = self.to_add(cx).filter(|_| self.filter == 0) {
            groups.insert(if goes_first { 0 } else { at + usize::from(is_first) }, add);
        }
        groups
    }

    /// The group that something is in, and which one of that it is.
    fn group_at(&self, index: usize, cx: &App) -> Option<(Group, usize)> {
        let mut at = index;
        self.groups(cx).into_iter().find_map(|group| {
            let count = group.hits.len();
            if at < count {
                return Some((group, at));
            }
            at -= count;
            None
        })
    }

    fn hits(&self, cx: &App) -> Vec<Hit> {
        self.groups(cx).into_iter().flat_map(|group| group.hits).collect()
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let shapes: Vec<Shape> = self.groups(cx).iter().map(Group::shape).collect();
        self.choose(self.marked().map_or(0, |marked| next_line(&shapes, marked, down)), cx);
    }

    /// Goes to the next photo or app in a line. Anywhere else these keys are for the words that somebody types.
    fn step_aside(&mut self, by: isize, cx: &mut Context<Self>) {
        let looks = self.groups(cx).into_iter().flat_map(|group| vec![group.look; group.hits.len()]);
        let looks: Vec<Look> = looks.collect();
        let look = looks.get(self.chosen).copied();
        let is_beside = match look {
            Some(Look::Photos) => self.has_moved,
            Some(Look::Apps | Look::Widgets) => self.marked().is_some(),
            Some(Look::Lines | Look::Add) | None => false,
        };
        if !is_beside {
            return cx.propagate();
        }
        let next = self.chosen.checked_add_signed(by);
        if let Some(next) = next.filter(|next| looks.get(*next).copied() == look) {
            self.choose(next, cx);
        }
    }

    fn choose(&mut self, chosen: usize, cx: &mut Context<Self>) {
        (self.chosen, self.has_moved) = (chosen, true);
        if self.is_in_parts(cx) {
            let shapes = self.groups(cx).into_iter().map(|group| group.hits.len());
            let ends = shapes.scan(0, |end, count| Some(*end += count).map(|()| *end));
            let part = ends.take_while(|end| *end <= chosen).count();
            self.scroll.scroll_to_item(part + usize::from(self.said.is_some()));
            return cx.notify();
        }
        // The words over each group are lines in the list too, and so are those under photos.
        let mut left = chosen;
        let mut line = 0;
        for group in self.groups(cx) {
            let columns = group.look.columns();
            line += usize::from(!group.name.is_empty());
            if left < group.hits.len() {
                line += left / columns;
                break;
            }
            left -= group.hits.len();
            line += group.hits.len().div_ceil(columns) + usize::from(group.look == Look::Photos);
        }
        // With the name of the first group.
        self.scroll.scroll_to_item(if line <= 1 { 0 } else { line });
        cx.notify();
    }

    fn take(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((Group { mut hits, question, look, .. }, at)) = self.group_at(index, cx) else { return };
        if look == Look::Add {
            return self.take_to_add(index, cx);
        }
        if look == Look::Widgets {
            return self.offers[at].press(cx);
        }
        let hit = hits.swap_remove(at);
        if self.stays() && !self.apps.is_empty() {
            // It is done with that when somebody comes back.
            (self.chosen, self.has_moved) = (0, false);
            cx.notify();
        }
        if let Some(question) = question {
            let stand = if self.stays() { Stand::Over } else { Stand::InPlaceOf(SEARCH) };
            return assistant_panel::answer(question, stand, cx);
        }
        let from = self.from.filter(|from| cx.windows().contains(from));
        let Some(from) = from else {
            // They searched from another program. What opens now stands where the search was, and not in it.
            (hit.open)(window, cx);
            return self.leave()(window, cx);
        };
        self.leave()(window, cx);
        if !hit.needs_window {
            return (hit.open)(window, cx);
        }
        cx.defer(move |cx| drop(from.update(cx, |_, window, cx| (hit.open)(window, cx))));
    }

    /// What Enter does. It waits until it is clear whether what they typed is something to add, because that would go
    /// first.
    fn take_marked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.said.is_some() {
            return;
        }
        if !self.has_moved && self.filter == 0 && self.to_add.read(cx).is_reading() {
            self.takes_when_read = true;
        } else if let Some(marked) = self.marked() {
            self.take(marked, window, cx);
        }
    }

    /// The lines of a group of which the first thing is `first` among all.
    fn lines(&self, group: &Group, first: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (shelf, marked) = (&self.shelf, self.marked());
        match group.look {
            Look::Add if self.shows_all_to_add(cx) => vec![self.card_to_add(first, cx)],
            Look::Lines | Look::Add => {
                let lines = group.hits.iter().zip(first..).map(|(hit, index)| {
                    let line = hub_find_ui::line(("hit", index), hit, marked == Some(index), shelf, cx);
                    self.answers(line, index, cx).into_any_element()
                });
                lines.collect()
            }
            Look::Photos => self.photos(group, first, cx),
            Look::Apps => {
                let behind = self.behind.as_ref().map(|behind| behind.read(cx)).filter(|behind| behind.is_picture());
                let backdrop = behind.map(|behind| behind.backdrop().clone());
                let rows = self.apps.chunks(APPS).enumerate().map(|(row, entries)| {
                    let entries = entries.iter().zip(first + row * APPS..);
                    let apps: Vec<_> = entries
                        .map(|(entry, index)| {
                            let tile = apps::tile(entry, marked == Some(index), backdrop.as_ref(), self.leave(), cx);
                            self.answers(tile, index, cx)
                        })
                        .collect();
                    div().flex().flex_none().children(apps).into_any_element()
                });
                rows.collect()
            }
            Look::Widgets => {
                let offers = self.offers.iter().zip(first..).map(|(offer, index)| {
                    div()
                        .id(("offer", index))
                        .flex()
                        .flex_none()
                        .justify_center()
                        .w(apps::columns(offer.width()) as f32 * apps::column())
                        .py(px(10.))
                        .rounded(cx.style().metrics.control_radius)
                        .when(marked == Some(index), |this| this.bg(cx.style().colors.selected))
                        .child(offer.draw(cx))
                });
                let offers: Vec<_> = offers.collect();
                vec![div().flex().flex_none().children(offers).into_any_element()]
            }
        }
    }

    /// Who is here, and the way to everything on the desktop. A computer with Home has both there.
    fn foot(&self, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let me = cx.global::<Account>().me.person.clone();
        let leave = self.leave();
        let me = Profile::new("me", me.name, me.id).named();
        let widgets = Button::new("widgets", "Edit widgets").icon(Icon::Named("large-icons")).kind(Kind::Subtle);
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(FOOT)
            .px(px(BESIDE))
            .map(|this| match style.on_photo {
                true => this.m(px(BESIDE)).mt_0().child(clear_glass(TILE_RADIUS)),
                false => this.border_t_1().border_color(style.colors.divider),
            })
            .child(account_menu(&self.leaves, me, Anchor::BottomLeft, leave, cx))
            .child(widgets.on_click(move |_, window, cx| {
                leave(window, cx);
                show_gallery(cx);
            }))
    }

    /// Somebody wants no widgets, or knows where to find them.
    fn hide_offers(&mut self, cx: &mut Context<Self>) {
        offer_no_more(cx);
        self.offers.clear();
        self.change(cx, Self::offer);
    }

    fn photos(&self, group: &Group, first: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (shelf, chosen) = (&self.shelf, self.chosen);
        let gaps = PICTURE_GAP * (PICTURES - 1) as f32;
        let side = ((WIDTH.as_f32() - 2. * BESIDE - 12. - gaps) / PICTURES as f32).floor();
        let mut lines = Vec::new();
        for (row, hits) in group.hits.chunks(PICTURES).enumerate() {
            let pictures = hits.iter().zip(first + row * PICTURES..).filter_map(|(hit, index)| {
                let picture = hub_find_ui::picture(("hit", index), hit, side, index == chosen, shelf, cx)?;
                Some(self.answers(picture, index, cx))
            });
            lines.push(hub_find_ui::picture_line(pictures.collect()).into_any_element());
        }
        let about = chosen.checked_sub(first).and_then(|at| group.hits.get(at)).or(group.hits.first());
        lines.extend(about.map(|hit| hub_find_ui::about_picture(hit, cx).into_any_element()));
        lines
    }

    fn answers(&self, element: Stateful<Div>, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        element
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.point_at(index, cx)))
            .on_click(cx.listener(move |this, _, window, cx| this.take(index, window, cx)))
    }

    /// What is under the pointer is chosen.
    fn point_at(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.chosen != index {
            (self.chosen, self.has_moved) = (index, true);
            cx.notify();
        }
    }

    /// Fetches the next page, and leaves the list as it is.
    fn more(&self, left: u32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .id("more")
            .role(Role::Button)
            .flex()
            .flex_none()
            .items_center()
            .h(high(32.))
            .pl(px(52.))
            .rounded(style.metrics.control_radius)
            .cursor_pointer()
            .text_caption(&style)
            .text_color(c.accent_text)
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(|this, _, _, cx| this.find_more(cx)))
            .child(if self.results.is_loading { "Searching…".into() } else { format!("Show more ({left})") })
            .into_any_element()
    }

    fn filter_named(&self, at: usize, name: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_on = self.filter == at;
        div()
            .id(("filter", at))
            .role(Role::Button)
            .aria_label(name)
            .px(px(9.))
            .py(px(3.))
            .rounded_full()
            .cursor_pointer()
            .text_caption(&style)
            .text_color(if is_on { c.accent_text } else { c.text_secondary })
            .when(is_on, |this| this.bg(c.selected))
            .when(!is_on, |this| this.hover(|this| this.bg(c.subtle_hover)))
            .on_click(cx.listener(move |this, _, _, cx| this.turn_to(at, cx)))
            .child(name)
            .into_any_element()
    }
}

/// The first thing that goes wrong if nobody does anything, and how many of those there are. Others can see this screen, so
/// it does not say what the private ones are.
fn attention(cx: &mut App) -> Option<Hit> {
    let today = Today::of(cx);
    let all = today.read(cx).notices();
    let all: Vec<_> = all.into_iter().filter(|notice| notice.weight > Weight::Note).collect();
    let first = all.iter().find(|notice| !notice.private).map(|notice| notice.title.clone());
    let count = match all.len() {
        0 => return None,
        1 => "1 item".to_owned(),
        count => format!("{count} items"),
    };
    let hit = Hit::apart(ATTENTION.icon, ATTENTION.name, count, |cx| hub_app::go_to(ATTENTION.id, cx));
    Some(Hit { text: first.unwrap_or_else(|| "Private".into()).into(), is_accent: true, ..hit })
}

/// Every place to go and everything that can be made, whoever looks for it. The parts of pages and what is hidden are
/// only for somebody who types a name, so that nobody has to go through them before that.
fn known(is_typing: bool, from: Option<AnyWindowHandle>, cx: &mut App) -> Vec<Group> {
    let entries = apps::all(cx);
    let hits = entries.into_iter().enumerate().map(|(index, entry)| {
        // The first ones have a number. The others say what they are for.
        let note = if index < 9 { shortcut(&format!("Ctrl+{}", index + 1)).into() } else { entry.about };
        let key = entry.key;
        Hit::apart(entry.icon, entry.name, note, move |cx| leads::open(&key, cx)).place()
    });
    let apps = Group { look: Look::Apps, ..Group::new("Apps", hits.collect()) };

    let mine: Vec<_> = sections().filter(|section| section.is_for_me(cx)).collect();
    let mut create = Vec::new();
    for section in &mine {
        let Some(first) = creates(section, cx) else { continue };
        for one in std::iter::once(first).chain(section.more.iter().copied()) {
            let id = section.id;
            let make = move |cx: &mut App| go_to_and(id, move |window, cx| (one.make)(window, cx), cx);
            create.push(Hit::apart(Icon::Add, one.name, section.name_here(cx), make));
        }
    }

    let mut more = Vec::new();
    for section in mine.iter().filter(|section| section.unlisted) {
        let id = section.id;
        let go = move |cx: &mut App| hub_app::go_to(id, cx);
        more.push(Hit::apart(section.icon, section.name, "", go).place());
    }
    for name in window_sets(cx) {
        let title = format!("Open “{name}”");
        let open = move |cx: &mut App| open_window_set(&name, cx);
        more.push(Hit::apart(Icon::Named("window-set"), title, "Saved layout", open));
    }
    let mut command = |icon, title: &'static str, keys: &str, open: fn(&mut Window, &mut App)| {
        more.push(Hit::new(icon, title, shortcut(keys), open));
    };
    if from.is_some_and(|window| shown_in(window.window_id(), cx).is_some()) {
        command(Icon::Window, "Duplicate window", "Ctrl+Shift+N", show_twice);
    }
    command(Icon::Undo, "Reopen closed tab", "Ctrl+Shift+T", |_, cx| bring_back(cx));
    if window_count(cx) > 0 && from.is_some() {
        command(Icon::Panel, "Merge all windows", "", gather);
        command(Icon::Named("window-set"), "Save window layout", "", window_menu::remember);
    }
    command(Icon::Named("keyboard"), "Keyboard shortcuts", "Ctrl+/", crate::shortcuts::show);
    command(Icon::SignOut, "Sign out", "", |_, cx| desk::sign_out(cx));

    let mut groups = vec![apps, Group::new("Create", create), Group::new("More", more)];
    if !is_typing {
        return groups;
    }
    let mut parts = Vec::new();
    for section in mine.iter().filter(|section| section.setting) {
        let id = section.id;
        let go = move |cx: &mut App| hub_app::go_to(id, cx);
        parts.push(Hit::apart(section.icon, section.name, "Settings", go).place());
    }
    let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
    for section in &mine {
        // What stands in for a page has parts of its own.
        let is_ours = Screens::all(cx).read(cx).instead_of(section.id).is_none();
        for part in section.parts_for(is_in_charge).filter(|_| is_ours) {
            let id = section.id;
            let go = move |cx: &mut App| hub_app::go_to_part(id, part.name, cx);
            let place = match section.setting {
                true => format!("Settings › {}", section.name).into(),
                false => section.name_here(cx),
            };
            parts.push(Hit::apart(part.icon, part.name, place, go));
        }
    }
    for place in all_places(cx).into_iter().filter(|place| place.is_hidden) {
        let key = place.key;
        parts.push(Hit::apart(place.icon, place.name, "Hidden", move |cx| leads::open(&key, cx)).place());
    }
    groups.push(Group::new("Settings", parts));
    groups
}

impl Finder {
    /// Everything in the list, with the names of its groups.
    fn list(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.parts(cx).into_iter().flat_map(|(_, lines)| lines).collect()
    }

    /// The same, with the lines of each group together.
    fn parts(&self, cx: &mut Context<Self>) -> Vec<(Look, Vec<AnyElement>)> {
        let style = cx.style();
        let c = &style.colors;
        let said = self.said.clone().map(|said| (Look::Add, vec![add::saved(said, cx)]));
        let mut parts: Vec<_> = said.into_iter().collect();
        if !parts.is_empty() && !self.stays() {
            return parts;
        }
        let mut index = 0;
        let groups = self.groups(cx);
        let last_from_hub = groups.iter().rposition(|group| group.is_from_hub);
        for (at, group) in groups.iter().enumerate() {
            let mut lines = Vec::new();
            // Apps that lie right on a picture speak for themselves.
            let has_name = !group.name.is_empty() && !(group.look == Look::Apps && self.is_in_parts(cx));
            let name = has_name.then(|| {
                let hide = (group.look == Look::Widgets).then(|| {
                    let hide = Button::new("hide-offers", "Hide").kind(Kind::Subtle).small();
                    let hide = hide.on_click(cx.listener(|this, _, _, cx| this.hide_offers(cx)));
                    // Its word ends where everything else does.
                    div().mr(px(-10.)).child(hide)
                });
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px(px(12.))
                    .pt(px(if index == 0 { 4. } else { 12. }))
                    .pb(px(4.))
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(group.name.clone())
                    .children(hide)
                    .into_any_element()
            });
            lines.extend(name);
            lines.extend(self.lines(group, index, cx));
            index += group.hits.len();
            let left = self.results.total.saturating_sub(self.results.finds.len() as u32);
            if last_from_hub == Some(at) && left > 0 {
                lines.push(self.more(left, cx));
            }
            parts.push((group.look, lines));
        }
        parts
    }

    fn has_words(&self, cx: &App) -> bool {
        !self.words.read(cx).value().trim().is_empty()
    }

    /// The kinds, as long as there is something to filter.
    fn filters(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filters = self.has_words(cx).then(|| {
            let names = FILTERS.iter().enumerate().map(|(at, filter)| self.filter_named(at, filter.name, cx));
            let names: Vec<_> = names.collect();
            div().flex().flex_none().items_end().gap(px(4.)).h(FILTERS_HIGH).px(px(12.)).children(names)
        });
        smooth("filters").children(filters)
    }

    /// Where somebody types.
    fn field(&self, cx: &App) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let field = Input::new(&self.words).appearance(false).bordered(false).focus_bordered(false).text_color(c.text);
        // The one of the field itself would be gray on a picture, too.
        let is_empty = self.words.read(cx).value().is_empty();
        let hint = is_empty.then(|| div().absolute().left_0().text_color(c.text_tertiary).child(SEARCH_ADD_ASK));
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(12.))
            .child(match self.to_add.read(cx).is_saving() {
                true => progress_ring("saving", px(16.), cx).into_any_element(),
                false => {
                    let icon = Icon::Search.size(px(16.)).flex_none();
                    icon.text_color(style.colors.text_secondary).into_any_element()
                }
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .letters(style.metrics.subtitle)
                    .children(hint)
                    .child(field.aria_label(SEARCH_ADD_ASK).px(px(0.)).letters(style.metrics.subtitle)),
            )
    }

    /// What the keys do in either window.
    fn with_keys(&self, whole: Div, cx: &mut Context<Self>) -> Div {
        let has_words = self.has_words(cx);
        whole
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &Left, _, cx| this.step_aside(-1, cx)))
            .on_action(cx.listener(|this, _: &Right, _, cx| this.step_aside(1, cx)))
            .on_action(cx.listener(|this, _: &Take, window, cx| this.take_marked(window, cx)))
            .on_action(cx.listener(|this, _: &Leave, window, cx| {
                // Whoever closes it with Escape does not want the text back.
                keep_half_written(SEARCH, "", cx);
                match this.stays() {
                    true => this.step_back(window, cx),
                    false => floating::close(SEARCH, window, cx),
                }
            }))
            // Without words there is nothing to filter, and these keys go where they always go.
            .on_action(cx.listener(move |this, _: &NextFilter, window, cx| match has_words {
                true if this.is_at_add(cx) => this.to_add.update(cx, |to_add, cx| to_add.turn_to_next(true, cx)),
                true => this.turn_to((this.filter + 1) % FILTERS.len(), cx),
                false => window.focus_next(cx),
            }))
            .on_action(cx.listener(move |this, _: &LastFilter, window, cx| match has_words {
                true if this.is_at_add(cx) => this.to_add.update(cx, |to_add, cx| to_add.turn_to_next(false, cx)),
                true => this.turn_to((this.filter + FILTERS.len() - 1) % FILTERS.len(), cx),
                false => window.focus_prev(cx),
            }))
    }
}

impl Render for Finder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(behind) = self.behind.clone() {
            return self.whole_window(&behind, window, cx).into_any_element();
        }
        let has_words = self.has_words(cx);
        let foot = (!has_words && !desk::has_home(cx)).then(|| self.foot(cx));
        let screen = window.viewport_size().height - FLOATING_SHADOW * 2.;
        let height = if has_words { RESULTS_HIGH } else { APPS_HIGH }.min(screen);
        let around = [foot.as_ref().map(|_| FOOT), has_words.then_some(FILTERS_HIGH)];
        let room = height - high(HEAD) - around.into_iter().flatten().sum::<Pixels>();
        let lines = self.list(cx);
        let head = self.field(cx).flex_none().h(high(HEAD)).px(px(12.)).border_b_1();
        let card = floating::card(size(WIDTH, height), cx)
            .child(head.border_color(cx.style().colors.divider))
            .child(self.filters(cx))
            // It gets higher and lower with what is found, and glides there.
            .child(
                smooth("found").child(
                    div()
                        .id("hits")
                        .relative()
                        .flex()
                        .flex_col()
                        .max_h(room)
                        .p(px(BESIDE))
                        .scrolls()
                        .track_scroll(&self.scroll)
                        .children(lines),
                ),
            )
            .children(foot);
        self.with_keys(card, cx).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_go_through_photos_line_by_line() {
        // Two lines, seven photos next to each other in two lines, and one more line.
        let shapes = [(2, 1), (7, 5), (1, 1)].map(|(count, columns)| Shape { count, columns });
        let down = |chosen| next_line(&shapes, chosen, true);
        let up = |chosen| next_line(&shapes, chosen, false);
        assert_eq!([down(0), down(1), down(2), down(6), down(8), down(9)], [1, 2, 7, 8, 9, 0]);
        assert_eq!([up(0), up(1), up(4), up(8), up(9)], [9, 0, 1, 3, 7]);
        assert_eq!(next_line(&[], 0, true), 0);
    }
}
