//! One field for everything. It finds places, what can be made and everything that the hub keeps, it adds what somebody
//! types to a calendar (see [`add`]), and it asks the assistant.
//!
//! What the hub keeps comes from its own search, in one order, whatever it is. A section only adds what the hub cannot
//! find, see [`hub_app::Section::finds`]: devices, where people are, and what is written in chats, which only this
//! computer can read. If it says how good something is, that stands among the rest, see [`Hit::good`].
//!
//! It is a small window over whatever somebody does, and gone with the next click. As long as nothing is typed, it has every
//! app with its icon, what can be made, and the account. What can go wrong if nobody does anything stands above the apps.
//!
//! Where there is no Home, it also is a window that stays, which comes when somebody opens the app itself. That one has a
//! picture behind it and looks different until somebody types, see [`start`].

mod add;
mod apps;
pub mod start;

use std::{cmp::Ordering, collections::BTreeSet, time::Duration};

use gpui_kit::component::{
    WindowExt,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyWindowHandle, App, Context, Div, Entity, EntityInputHandler, FocusHandle, KeyBinding,
    KeyDownEvent, Pixels, ScrollHandle, SharedString, Stateful, Task, Window, actions, div, px, size,
};
use hub_app::{
    Account, AskHub, Hit, HomePeople, OpenSearch, SEARCH_ADD_ASK, Section, TO_DO, all_names, bring_back, gather,
    go_to_and, keep_half_written, meant, new_task, on_badges, online, open_window_set, show_twice, shown_in,
    window_count, window_sets,
};
use hub_calendar_ui::ToAdd;
use hub_client::protocol::{
    contacts::Contacts,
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
    leads, open_profile,
    sections::{all_places, creates, on_places, sections},
};
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, Button, FLOATING_SHADOW, Follows, Icon, Kind, Menu, Profile, Reachable, Scrolls, Style, StyledText,
    high, progress_ring, shortcut, smooth,
};
use hub_views::{
    called::{Fit, Typed},
    people::{by_name, relations},
    search::{FILTERS, in_order, is_said_to_somebody, names_photos},
};
use hub_widgets_ui::{Offer, show_gallery};

use crate::{
    assistant_panel, desk,
    floating::{self, Stand},
    leaves,
    single::Ask,
    window_menu,
};
use apps::Grid;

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
/// So many people can be meant by a name.
const PEOPLE: u32 = 4;

/// How many photos there are next to each other.
const PICTURES: usize = 5;
/// How large the icons of the apps are.
const ICON: Pixels = px(44.);
/// How high the field is, and the line with the kinds under it.
const HEAD: f32 = 54.;
const FILTERS_HIGH: Pixels = px(35.);
/// The line at the bottom with the account.
const FOOT: Pixels = px(48.);
/// Left and right of everything in the list.
const BESIDE: f32 = 6.;

/// What is not on a page, with what else people call it.
const PROFILE: (&str, &str) = (
    "Your profile",
    "profile picture, photo of me, my photo, my name, change my name, my birthday, my phone number, profilbilde",
);
const SWITCH_USER: (&str, &str) = ("Switch user", "another user, sign in as someone else, change account, bytt bruker");
const SIGN_OUT: (&str, &str) = ("Sign out", "log out, logout, logg ut");
const SHORTCUTS: (&str, &str) = ("Keyboard shortcuts", "hotkeys, keys, hurtigtaster");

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
    /// The best for `typed`, if that is something else than the words themselves.
    by_name: Vec<Found>,
    /// The best people alone, see [`in_order`].
    people: Vec<Found>,
    /// What somebody typed when they came, with names for what people are, see [`by_name`].
    typed: String,
    /// How many there are on all pages.
    total: u32,
    is_loading: bool,
}

struct Finder {
    words: Entity<InputState>,
    /// Has the keyboard after a click on nothing.
    page: FocusHandle,
    /// What is behind it if it is the start window, which stays.
    behind: Option<Entity<Behind>>,
    /// How high the start window is, and how many apps it was made for.
    high: Option<Pixels>,
    app_count: usize,
    /// Where somebody was when they began to search.
    from: Option<AnyWindowHandle>,
    /// Which of the [`FILTERS`].
    filter: usize,
    /// What needs somebody.
    attention: Option<Hit>,
    /// Widgets that somebody may not know of yet. Only the start window has them.
    offers: Vec<Offer>,
    /// What there is to make, for the button in the start window.
    can_be_made: Vec<Hit>,
    /// Everybody who uses this computer.
    leaves: Leaves,
    /// All of them, or none once somebody types something.
    apps: Vec<Entry>,
    /// Where to go and what to make, as far as it fits what is typed.
    known: Vec<Group>,
    /// How good the first of them is, next to what the hub finds.
    good: f32,
    /// Where else they could want to go, and how good each of these is next to what the hub finds.
    meant: Vec<(Hit, f32)>,
    results: Results,
    /// What others are to whoever searches, such as their grandmother.
    contacts: Contacts,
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
        Self::learn_relations(cx);
        let fit = start::fit(window, cx);
        if stays {
            Offer::when_known(cx, move |this, cx| {
                this.offers = Offer::some(fit, cx);
                this.change(cx, Self::offer);
            });
        }
        let mut this = Self {
            words,
            page: cx.focus_handle(),
            behind,
            high: None,
            app_count: 0,
            from,
            filter: 0,
            attention: attention(cx),
            offers: if stays { Offer::some(fit, cx) } else { Vec::new() },
            can_be_made: Vec::new(),
            leaves: leaves::all(),
            apps: Vec::new(),
            known: Vec::new(),
            good: 0.0,
            meant: Vec::new(),
            results: Results::default(),
            contacts: Contacts::default(),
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

    fn learn_relations(cx: &mut Context<Self>) {
        let session = Account::session(cx);
        cx.ask(async move { session.contacts().await }, |this, contacts, _| {
            // Without them, only names find people.
            this.contacts = contacts.unwrap_or_default();
        })
        .detach();
    }

    /// Whether it is the start window.
    fn stays(&self) -> bool {
        self.behind.is_some()
    }

    /// Looks for what somebody typed, everywhere at once.
    fn look(&mut self, cx: &mut Context<Self>) {
        let words = self.words.read(cx).value().trim().to_owned();
        let (small, typed) = (words.to_lowercase(), Typed::new(&words));
        (self.chosen, self.has_moved, self.opens_to_add, self.takes_when_read) = (0, false, false, false);
        self.scroll.scroll_to_item(0);
        self.asking.clear();
        self.meant.clear();
        self.to_add.update(cx, |to_add, cx| to_add.read(&words, cx));
        cx.notify();
        if words.is_empty() {
            (self.filter, self.results) = (0, Results::default());
            self.sections.clear();
            return self.offer(cx);
        }
        let known_hits = [places(cx), can_be_made(cx), more(self.from, cx), settings_and_hidden(cx)];
        let known_hits = known_hits.into_iter().flat_map(|group| group.hits);
        let (mut known, mut others) = (Vec::new(), Vec::new());
        for hit in known_hits {
            match typed.fits(&hit.title, &hit.also) {
                Some(fit) => known.push((fit, hit)),
                None => others.push(hit),
            }
        }
        known.sort_by_key(|(fit, _)| *fit);
        known.truncate(PLACES);
        self.good = known.first().map_or(0.0, |(fit, _)| fit.good());
        let known = known.into_iter().map(|(_, hit)| hit).collect();
        self.apps.clear();
        self.known = if self.filter == 0 { vec![Group::new("Go to", known)] } else { Vec::new() };
        self.ask_hub(cx);
        if self.filter == 0 && self.good < Fit::Means.good() {
            self.ask_what_is_meant(others, cx);
        }

        let before = std::mem::take(&mut self.sections);
        let (is_all, page) = (self.filter == 0, FILTERS[self.filter].page);
        for section in sections().filter(|section| (is_all || page == Some(section.id)) && section.is_for_me(cx)) {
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

    /// Asks which of the others somebody can mean, if none has a name or a known word that fits.
    fn ask_what_is_meant(&mut self, others: Vec<Hit>, cx: &mut Context<Self>) {
        let words = self.words.read(cx).value().to_string();
        let meant = meant(&words, others.iter().map(|hit| all_names(&hit.title, &hit.also)).collect(), cx);
        self.asking.push(cx.spawn(async move |this, cx| {
            let meant = meant.await;
            let _ = this.update(cx, |this, cx| {
                let hits = meant.into_iter().filter_map(|(index, good)| Some((others.get(index)?.clone(), good)));
                this.change(cx, |this, _| this.meant = hits.take(PLACES).collect());
            });
        }));
    }

    /// Everything there is, for somebody who has not typed anything.
    fn offer(&mut self, cx: &mut Context<Self>) {
        self.apps = apps::all(cx);
        let attention = self.attention.iter().map(|hit| Group::new("", vec![hit.clone()]));
        let (places, can_be_made) = (places(cx), can_be_made(cx));
        self.known = if self.stays() {
            self.can_be_made = can_be_made.hits;
            std::iter::once(places).chain(self.offered()).chain(attention).collect()
        } else {
            attention.chain([places, can_be_made, more(self.from, cx)]).collect()
        };
    }

    /// Something else may need somebody now.
    fn attend(&mut self, cx: &mut Context<Self>) {
        let now = attention(cx);
        let says = |hit: &Option<Hit>| hit.as_ref().map(|hit| (hit.text.clone(), hit.note.clone()));
        // The apps in the small one would move under the pointer if it came or went.
        let moves_apps = !self.stays() && now.is_some() != self.attention.is_some();
        if says(&now) != says(&self.attention) && !moves_apps {
            self.attention = now;
            self.look_again(cx);
        }
    }

    /// What Enter opens. A window that stays only shows that once somebody goes through it.
    fn marked(&self) -> Option<usize> {
        (!self.stays() || self.has_moved || self.apps.is_empty()).then_some(self.chosen)
    }

    /// The room that the list has from left to right.
    fn room(&self) -> Pixels {
        if self.stays() { start::ROOM } else { WIDTH - px(BESIDE * 2.) }
    }

    fn grid(&self) -> Grid {
        Grid::of(self.apps.len(), self.room(), if self.stays() { start::ICON } else { ICON })
    }

    /// How many things of a group are next to each other.
    fn shape(&self, group: &Group) -> Shape {
        let count = group.hits.len();
        let columns = match group.look {
            Look::Lines | Look::Add => 1,
            Look::Photos => PICTURES,
            Look::Apps => self.grid().columns,
            Look::Widgets => count.max(1),
        };
        Shape { count, columns }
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
        if FILTERS[self.filter].page.is_some() {
            self.results = Results::default();
            return;
        }
        let session = Account::session(cx);
        let kinds = FILTERS[self.filter].kinds();
        let text = self.words.read(cx).value().trim().to_owned();
        // Whoever is named in the words may not be among the best of everything, and hardly at all with other words around
        // that name.
        let home = HomePeople::all(cx);
        let relations = relations(home, &self.contacts);
        self.results.typed = by_name(&text, &relations);
        let typed = Typed::new(&self.results.typed);
        let names = home.iter().map(|person| person.name.as_str()).chain(relations.iter().map(|(name, _)| *name));
        let named = names.filter(|name| typed.has_first_name(name));
        let named: BTreeSet<&str> = named.collect();
        let people = (self.filter == 0).then(|| Find {
            text: if named.is_empty() { text.clone() } else { named.into_iter().collect::<Vec<_>>().join(" ") },
            kinds: vec!["person".into()],
            most: PEOPLE,
            is_typing: true,
            ..Find::default()
        });
        let by_name = Some(self.results.typed.clone()).filter(|typed| *typed != text);
        let quick = Find { text, kinds, most: AT_FIRST, is_typing: true, ..Find::default() };
        self.results.is_loading = true;
        self.asking.push(cx.spawn(async move |this, cx| {
            for (pause, is_typing) in [(PAUSE, true), (THOUGHT, false)] {
                cx.background_executor().timer(pause).await;
                let (session, find) = (session.clone(), Find { is_typing, ..quick.clone() });
                let people = people.clone().filter(|_| is_typing);
                let by_name = by_name.clone();
                let ask = async move {
                    let named = async {
                        match &people {
                            Some(people) => session.find(people).await.map(|found| Some(found.finds)),
                            None => Ok(None),
                        }
                    };
                    let by_name = async {
                        match by_name.map(|text| Find { text, ..find.clone() }) {
                            Some(find) => session.find(&find).await.map(|found| found.finds),
                            None => Ok(Vec::new()),
                        }
                    };
                    futures::try_join!(session.find(&find), by_name, named)
                };
                let answer = cx.update(|cx| online(cx, ask)).await;
                let is_there = this.update(cx, |this, cx| {
                    this.change(cx, |this, _| {
                        this.results.is_loading = is_typing;
                        if let Ok((finds, by_name, people)) = answer {
                            this.results.by_name = by_name;
                            (this.results.finds, this.results.total) = (finds.finds, finds.total);
                            this.results.people = people.unwrap_or(std::mem::take(&mut this.results.people));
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
    /// whole sentence that is not the name of something, because that is what Enter does.
    fn groups(&self, cx: &App) -> Vec<Group> {
        let words = self.words.read(cx).value().trim().to_owned();
        let mut groups = self.known.clone();
        if words.is_empty() {
            return groups;
        }
        // What a page has found by itself stands among the rest, as far as it says how good it is.
        let most = if self.filter == 0 { FROM_SECTION } else { usize::MAX };
        let (mut mine, mut others) = (Vec::new(), Vec::new());
        for group in &self.sections {
            let (mut good, rest): (Vec<Hit>, Vec<Hit>) = group.hits.iter().cloned().partition(|hit| hit.good.is_some());
            good.sort_by(|a, b| b.good.partial_cmp(&a.good).unwrap_or(Ordering::Equal));
            mine.extend(good.into_iter().take(most));
            others.push(Group::new(group.name.clone(), rest.into_iter().take(most).collect()));
        }
        mine.sort_by(|a, b| b.good.partial_cmp(&a.good).unwrap_or(Ordering::Equal));
        let mut mine = mine.into_iter().peekable();
        let (mut results, mut best) = (Vec::new(), mine.peek().and_then(|hit| hit.good).unwrap_or_default());
        let typed = Typed::new(&self.results.typed);
        // What an app shows in the calendar, such as the tasks, has a calendar with its name. The app itself is found already.
        let places = groups.iter().flat_map(|group| &group.hits);
        let is_an_app = |found: &Found| found.kind == "calendar" && places.clone().any(|hit| hit.title == found.title);
        let finds = in_order(&self.results.finds, &self.results.by_name, &self.results.people, &typed);
        for (good, found) in finds.into_iter().filter(|(_, found)| !is_an_app(found)) {
            results.extend(std::iter::from_fn(|| mine.next_if(|hit| hit.good > Some(good))));
            results.push(hit(found, cx));
            best = best.max(good);
        }
        results.extend(mine);
        // The hub can have found the same as a page.
        let is_there = |hit: &Hit| results.iter().any(|one| (&one.title, &one.note) == (&hit.title, &hit.note));
        others.iter_mut().for_each(|group| group.hits.retain(|hit| !is_there(hit)));
        // "Fill in the form for school" is a sentence, and somebody can have a task with that name.
        let is_named = results.first().is_some_and(|hit| typed.names(&hit.title));
        // People know a photo when they see it. The photos come first if the best result is one, or if somebody says so.
        let photos_first = names_photos(&words) || results.first().is_some_and(|hit| hit.picture.is_some());
        let (photos, results): (Vec<Hit>, Vec<Hit>) = results.into_iter().partition(|hit| hit.picture.is_some());
        let photos = Group { look: Look::Photos, is_from_hub: true, ..Group::new("Photos", photos) };
        let results = Group { is_from_hub: true, ..Group::new(RESULTS, results) };
        groups.extend(if photos_first { [photos, results] } else { [results, photos] });
        groups.extend(others);
        // Most people look for something of their own. A page only comes before that if it fits better.
        let meant = self.meant.first().map_or(0.0, |(_, good)| *good);
        let is_called = self.good > best && self.filter == 0;
        // A page about phone numbers fits “rose phone number”, but knows nothing about Rose.
        let names_somebody = self.results.people.iter().any(|person| typed.has_first_name(&person.title));
        if self.filter == 0 {
            let pages = &mut groups[0].hits;
            let at = if meant > self.good { 0 } else { pages.len() };
            pages.splice(at..at, self.meant.iter().map(|(hit, _)| hit.clone()));
            pages.truncate(PLACES);
            groups.rotate_left(usize::from(!is_called && (meant <= best || names_somebody)));
        }
        groups.retain(|group| !group.hits.is_empty());

        let is_first = is_said_to_somebody(&words) && !is_called && !is_named;
        let at = if is_first { 0 } else { groups.len() };
        let mut ask = Hit::new(Icon::Assistant, format!("Ask your assistant: {words}"), "", |_, _| {});
        ask.is_accent = true;
        groups.insert(at, Group { question: Some(words), ..Group::new("", vec![ask]) });
        // What it adds stands right beside that. The filters are for whoever looks for something.
        if let Some((add, goes_first)) = self.to_add(cx).filter(|_| self.filter == 0) {
            // The name of something can sound like a time, such as "quiet at night" for the quiet hours.
            let place = if goes_first { usize::from(is_called) } else { at + usize::from(is_first) };
            groups.insert(place.min(groups.len()), add);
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
        let shapes: Vec<Shape> = self.groups(cx).iter().map(|group| self.shape(group)).collect();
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
        // The words over each group are lines in the list too, and so are those under photos. The start window has none.
        let has_names = !self.stays() || self.has_words(cx);
        let mut left = chosen;
        let mut line = 0;
        for group in self.groups(cx) {
            let columns = self.shape(&group).columns;
            line += usize::from(has_names && !group.name.is_empty());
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
        if self.stays() {
            // It is done with that when somebody comes back.
            if self.has_words(cx) {
                self.begin_again(window, cx);
            }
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
                let grid = self.grid();
                let rows = self.apps.chunks(grid.columns).enumerate().map(|(row, entries)| {
                    let entries = entries.iter().zip(first + row * grid.columns..);
                    let apps = entries.map(|(entry, index)| {
                        let tile = apps::tile(entry, grid, marked == Some(index), self.leave(), cx);
                        self.answers(tile, index, cx)
                    });
                    let apps: Vec<_> = apps.collect();
                    let apps = div().flex().flex_none().w(grid.width()).children(apps);
                    div().flex().flex_none().justify_center().child(apps).into_any_element()
                });
                rows.collect()
            }
            Look::Widgets => vec![self.widgets_to_add(first, cx)],
        }
    }

    /// Who is here.
    fn account(&self, cx: &App) -> Menu {
        let me = cx.global::<Account>().me.person.clone();
        let me = Profile::new("me", me.name, me.id).named();
        account_menu(&self.leaves, me, Anchor::BottomLeft, self.leave(), cx)
    }

    /// The way to everything on the desktop.
    fn edit_widgets(&self) -> Button {
        let leave = self.leave();
        let button = Button::new("widgets", "Edit widgets").icon(Icon::Named("large-icons"));
        button.on_click(move |_, window, cx| {
            leave(window, cx);
            show_gallery(cx);
        })
    }

    /// The line at the bottom of the small one. A computer with Home has both there.
    fn foot(&self, cx: &App) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(FOOT)
            .px(px(BESIDE))
            .border_t_1()
            .border_color(cx.style().colors.divider)
            .child(self.account(cx))
            .child(self.edit_widgets().kind(Kind::Subtle))
    }

    fn photos(&self, group: &Group, first: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (shelf, chosen) = (&self.shelf, self.chosen);
        let gaps = PICTURE_GAP * (PICTURES - 1) as f32;
        let side = ((self.room().as_f32() - 12. - gaps) / PICTURES as f32).floor();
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
            .announced("Show more")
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
            .announced(name)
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
    Some(Hit { text: first.unwrap_or_default().into(), is_accent: true, ..hit })
}

/// Every place to go.
fn places(cx: &mut App) -> Group {
    let hits = apps::all(cx).into_iter().enumerate().map(|(index, entry)| {
        // The first ones have a number. The others say what they are for.
        let also = match hub_pages_ui::sections::section(&entry.key) {
            Some(section) => called(section),
            None => entry.about.clone(),
        };
        let note = if index < 9 { shortcut(&format!("Ctrl+{}", index + 1)).into() } else { entry.about };
        let key = entry.key;
        Hit::apart(entry.icon, entry.name, note, move |cx| leads::open(&key, cx)).place().also(also)
    });
    Group { look: Look::Apps, ..Group::new("Apps", hits.collect()) }
}

/// Everything new that somebody can make, in the order in which they have the apps.
fn can_be_made(cx: &mut App) -> Group {
    let apps = apps::all(cx);
    let mut made = Vec::new();
    for section in my_sections(cx) {
        let Some(first) = creates(section, cx) else { continue };
        let place = apps.iter().position(|app| app.key == section.id).unwrap_or(apps.len());
        for one in std::iter::once(first).chain(section.more.iter().copied()) {
            let id = section.id;
            let make = move |cx: &mut App| go_to_and(id, move |window, cx| (one.make)(window, cx), cx);
            let hit = Hit::apart(section.icon, one.name, section.name_here(cx), make);
            made.push((place, hit.place().also(one.also)));
        }
    }
    if let Some(place) = apps.iter().position(|app| app.name == TO_DO) {
        let also = "add a task, chore, reminder, something to do, errand, ny oppgave, huskelapp";
        made.push((place, Hit::apart(apps[place].icon, "New task", TO_DO, new_task).place().also(also)));
    }
    made.sort_by_key(|(place, _)| *place);
    Group::new("Create", made.into_iter().map(|(_, hit)| hit).collect())
}

/// What people call a page, and what it is for.
fn called(section: &Section) -> SharedString {
    format!("{}, {}", section.also, section.about).into()
}

fn my_sections(cx: &App) -> Vec<&'static Section> {
    sections().filter(|section| section.is_for_me(cx)).collect()
}

/// What else can be done from everywhere.
fn more(from: Option<AnyWindowHandle>, cx: &mut App) -> Group {
    let mut more = Vec::new();
    for section in my_sections(cx).into_iter().filter(|section| section.unlisted) {
        let id = section.id;
        let go = move |cx: &mut App| hub_app::go_to(id, cx);
        more.push(Hit::apart(section.icon, section.name, "", go).place().also(called(section)));
    }
    for name in window_sets(cx) {
        let title = format!("Open “{name}”");
        let open = move |cx: &mut App| open_window_set(&name, cx);
        more.push(Hit::apart(Icon::Named("window-set"), title, "Saved layout", open));
    }
    let mut command = |icon, title: &'static str, keys: &str, also: &'static str, open: fn(&mut Window, &mut App)| {
        more.push(Hit::new(icon, title, shortcut(keys), open).also(also));
    };
    if from.is_some_and(|window| shown_in(window.window_id(), cx).is_some()) {
        command(Icon::Window, "Duplicate window", "Ctrl+Shift+N", "", show_twice);
    }
    command(Icon::Undo, "Reopen closed tab", "Ctrl+Shift+T", "", |_, cx| bring_back(cx));
    if window_count(cx) > 0 && from.is_some() {
        command(Icon::Panel, "Merge all windows", "", "too many windows", gather);
        command(Icon::Named("window-set"), "Save window layout", "", "", window_menu::remember);
    }
    command(Icon::Named("keyboard"), SHORTCUTS.0, "Ctrl+/", SHORTCUTS.1, crate::shortcuts::show);
    command(Icon::SignOut, SIGN_OUT.0, "", SIGN_OUT.1, |_, cx| desk::sign_out(cx));
    Group::new("More", more)
}

/// The parts of pages, what is hidden, and what the menu of the account has too. They are only for somebody who types a
/// name, so that nobody has to go through them before that.
fn settings_and_hidden(cx: &mut App) -> Group {
    let mine = my_sections(cx);
    let profile = Hit::new(Icon::Person, PROFILE.0, "", |_, cx| open_profile(cx)).also(PROFILE.1);
    let another = Hit::new(Icon::PersonAdd, SWITCH_USER.0, "", leaves::switch_user).also(SWITCH_USER.1);
    let mut parts = vec![profile, another];
    if leaves::can_lock(cx) {
        parts.push(Hit::new(Icon::Lock, "Lock", "", |_, cx| desk::lock(cx)));
    }
    for section in mine.iter().filter(|section| section.setting) {
        let id = section.id;
        let go = move |cx: &mut App| hub_app::go_to(id, cx);
        parts.push(Hit::apart(section.icon, section.name, "Settings", go).place().also(called(section)));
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
            parts.push(Hit::apart(part.icon, part.name, place, go).also(part.also));
        }
    }
    for place in all_places(cx).into_iter().filter(|place| place.is_hidden) {
        let key = place.key;
        parts.push(Hit::apart(place.icon, place.name, "Hidden", move |cx| leads::open(&key, cx)).place());
    }
    Group::new("Settings", parts)
}

/// What stands over a group.
fn group_name(name: SharedString, cx: &App) -> Div {
    let style = cx.style();
    div().flex_none().text_caption(&style).text_color(style.colors.text_tertiary).child(name)
}

impl Finder {
    /// Everything in the list, with the names of its groups.
    fn list(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // The one that stays says it somewhere else.
        if let Some(said) = self.said.clone().filter(|_| !self.stays()) {
            return vec![add::saved(said, cx).p(px(12.)).into_any_element()];
        }
        let mut lines = Vec::new();
        let mut index = 0;
        let groups = self.groups(cx);
        let last_from_hub = groups.iter().rposition(|group| group.is_from_hub);
        for (at, group) in groups.iter().enumerate() {
            if !group.name.is_empty() {
                let name = group_name(group.name.clone(), cx).px(px(12.)).pb(px(4.));
                lines.push(name.pt(px(if index == 0 { 4. } else { 12. })).into_any_element());
            }
            lines.extend(self.lines(group, index, cx));
            index += group.hits.len();
            let left = self.results.total.saturating_sub(self.results.finds.len() as u32);
            if last_from_hub == Some(at) && left > 0 {
                lines.push(self.more(left, cx));
            }
        }
        lines
    }

    fn has_words(&self, cx: &App) -> bool {
        !self.words.read(cx).value().trim().is_empty()
    }

    /// The kinds of things to look for.
    fn filters(&self, cx: &mut Context<Self>) -> Div {
        let names = FILTERS.iter().enumerate().map(|(at, filter)| self.filter_named(at, filter.name, cx));
        let names: Vec<_> = names.collect();
        div().flex().flex_none().items_end().gap(px(4.)).h(FILTERS_HIGH).px(px(12.)).children(names)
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

    /// Whoever types begins to search, also after a click next to the field or with the keyboard on a button.
    fn type_from_anywhere(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let is_shortcut = keys.modifiers.control != keys.modifiers.alt || keys.modifiers.platform;
        let typed = keys.key_char.as_deref().filter(|typed| !typed.contains(|c: char| c.is_control() || c == ' '));
        let Some(typed) = typed.filter(|_| !is_shortcut && !window.has_focused_input(cx)) else { return };
        self.words.update(cx, |words, cx| {
            words.focus(window, cx);
            words.replace_text_in_range(None, typed, window, cx);
        });
        cx.stop_propagation();
    }

    /// What the keys do in either window.
    fn with_keys(&self, whole: Div, cx: &mut Context<Self>) -> Div {
        let has_words = self.has_words(cx);
        whole
            .track_focus(&self.page)
            .key_context(CONTEXT)
            .on_key_down(cx.listener(Self::type_from_anywhere))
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
            .child(smooth("filters").children(has_words.then(|| self.filters(cx))))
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

    /// Everything that the search knows by a name, with what else people call it. What the AI made is not among them, such
    /// as the to-do lists.
    fn all_named() -> Vec<(&'static str, String)> {
        hub_pages_ui::is_on(crate::device::this());
        let named = sections().flat_map(|section| {
            let page = (section.name, format!("{}, {}", section.also, section.about));
            let creates = section.create.iter().chain(section.more).map(|one| (one.name, one.also.to_owned()));
            let parts = section.parts_for(true).map(|part| (part.name, part.also.to_owned()));
            std::iter::once(page).chain(creates).chain(parts).collect::<Vec<_>>()
        });
        let others = [PROFILE, SWITCH_USER, SIGN_OUT, SHORTCUTS].map(|(name, also)| (name, also.to_owned()));
        named.chain(others).collect()
    }

    /// How many of these phrases lead to what somebody means among the first ones, in percent.
    fn score(name: &str, phrases: &str) -> usize {
        let named = all_named();
        let phrases: Vec<_> = phrases.lines().filter_map(|line| line.split_once(" | ")).collect();
        let is_found = |(typed, wanted): &&(&str, &str)| {
            let query = Typed::new(typed);
            let mut found: Vec<_> =
                named.iter().filter_map(|(name, also)| Some((query.fits(name, also)?, *name))).collect();
            found.sort_by_key(|(fit, _)| *fit);
            let shown: Vec<_> = found.iter().take(PLACES).map(|(_, name)| *name).collect();
            let is_there = wanted.split(", ").any(|wanted| shown.contains(&wanted));
            if !is_there {
                println!("{name}: {typed:?} finds {shown:?}, not {wanted}");
            }
            is_there
        };
        let right = phrases.iter().filter(is_found).count();
        println!("{name}: {right} of {}\n", phrases.len());
        100 * right / phrases.len()
    }

    /// What people look for among their own things is not a page, even if one of its words is in what that is called.
    #[test]
    fn their_own_things_come_first() {
        let named = all_named();
        let own: Vec<_> = include_str!("search/own_things.txt").lines().filter(|line| !line.starts_with('#')).collect();
        let is_taken = |typed: &&&str| {
            let query = Typed::new(typed);
            let page = named.iter().filter_map(|(name, also)| Some((query.fits(name, also)?, *name))).min();
            let page = page.filter(|(fit, _)| fit.good() > 0.7);
            page.inspect(|(fit, name)| println!("{typed:?} leads to {name}: {fit:?}")).is_some()
        };
        let taken = own.iter().filter(is_taken).count();
        assert!(taken * 100 <= own.len() * 3, "{taken} of {}", own.len());
    }

    /// Prints what is not found: `cargo test -p hub-desktop people_find -- --nocapture`.
    #[test]
    fn people_find_things_by_their_own_words() {
        let practice = score("practice", include_str!("search/practice.txt"));
        let held_back = score("held back", include_str!("search/held_back.txt"));
        // Words that nobody has written down are for the hub, which knows what they mean. Raise these when the score goes
        // up, so that it never goes down again.
        assert!(practice >= 98 && held_back >= 23, "{practice} % and {held_back} %");
    }
}
