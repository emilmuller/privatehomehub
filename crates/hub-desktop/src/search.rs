//! One search for everything: places, what can be made, everything that the hub keeps, and the AI if nothing else fits.
//!
//! What the hub keeps comes from its own search, in one order, whatever it is. A section only adds what the hub cannot
//! find, see [`hub_app::Section::finds`]: devices, where people are, and what is written in chats, which only this
//! computer can read.

use std::{ops::Range, time::Duration};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, AnyWindowHandle, App, Bounds, Context, Entity, FontWeight, Global,
    HighlightStyle, KeyBinding, MouseButton, Pixels, Role, ScrollHandle, SharedString, Subscription, Task, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, actions, div, point, px, size,
};
use hub_app::{
    Account, Hit, Reference, bring_back, gather, go_to_and, online, open_window_set, show_twice, window_sets,
    words::ago,
};
use hub_client::protocol::search::{Find, Found};
use hub_files_ui::Shelf;
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, FLOATING_SHADOW, Icon, Style, StyledText, floating_sheet, glides, high,
    motion::{PAGE, settle},
    pt, remove_system_shadow, see_through, shortcut,
};

use jiff::{Timestamp, ZonedDateTime, civil::Time, tz::TimeZone};
use uuid::Uuid;

use crate::{
    desk, dock,
    sections::{all_places, creates, sections},
    window_menu,
};

actions!(finder, [Up, Down, Take, Leave, NextFilter, LastFilter]);

/// Where the keys of the search count.
const CONTEXT: &str = "Finder";
const WIDTH: Pixels = px(640.);
const HEIGHT: Pixels = px(500.);
const LINE: f32 = 38.;
/// With the words around what was found.
const HIGH_LINE: f32 = 54.;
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

/// What stands over everything that the hub found.
const RESULTS: &str = "Results";

/// Something to look for alone.
struct Filter {
    name: &'static str,
    /// What the hub calls it. Nothing for everything.
    kinds: &'static [&'static str],
}

const FILTERS: &[Filter] = &[
    Filter { name: "All", kinds: &[] },
    Filter { name: "Files", kinds: &["file", "folder", "paper"] },
    Filter { name: "Photos", kinds: &["photo", "video", "picture", "album"] },
    Filter { name: "Mail", kinds: &["mail"] },
    Filter { name: "Events", kinds: &["event"] },
    Filter { name: "People", kinds: &["person"] },
    Filter { name: "Wiki", kinds: &["wiki", "memo"] },
    Filter { name: "Posts", kinds: &["post"] },
    Filter { name: "Assistant", kinds: &["conversation", "skill"] },
];

/// The window with the search, while it is open.
#[derive(Default)]
struct Open(Option<AnyWindowHandle>);

impl Global for Open {}

pub fn init(cx: &mut App) {
    let keys = format!("{CONTEXT} > Input");
    cx.bind_keys([
        KeyBinding::new("up", Up, Some(&keys)),
        KeyBinding::new("down", Down, Some(&keys)),
        KeyBinding::new("enter", Take, Some(&keys)),
        KeyBinding::new("escape", Leave, Some(&keys)),
        KeyBinding::new("tab", NextFilter, Some(&keys)),
        KeyBinding::new("shift-tab", LastFilter, Some(&keys)),
    ]);
}

/// Opens it over the window that is in front, or closes it again.
pub fn open(cx: &mut App) {
    if let Some(open) = cx.default_global::<Open>().0.take() {
        cx.defer(move |cx| drop(open.update(cx, |_, window, _| window.remove_window())));
        return;
    }
    if !Account::is_in(cx) {
        return desk::show_home(cx);
    }
    let from = cx.active_window();
    // The window in front may be the one that asks.
    cx.defer(move |cx| {
        let over = from.and_then(|from| from.update(cx, |_, window, cx| (window.bounds(), window.display(cx))).ok());
        let (over, display) = match over {
            Some((bounds, display)) => (Some(bounds), display),
            None => (None, cx.primary_display()),
        };
        let screen = display.as_ref().map_or_else(Bounds::default, |display| display.visible_bounds());
        let over = over.unwrap_or(screen);
        let whole = size(WIDTH + FLOATING_SHADOW * 2., HEIGHT + FLOATING_SHADOW * 2.);
        let mut origin = point(over.center().x - whole.width / 2., over.top() + over.size.height * 0.14);
        origin.x = origin.x.min(screen.right() - whole.width).max(screen.left());
        origin.y = origin.y.min(screen.bottom() - whole.height).max(screen.top());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size: whole })),
            titlebar: None,
            // X11 gives no keys to windows that pop up.
            kind: if cfg!(target_os = "linux") { WindowKind::Floating } else { WindowKind::PopUp },
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            display_id: display.map(|display| display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            remove_system_shadow(window);
            see_through(window, cx);
            cx.new(|cx| Finder::new(from, window, cx))
        });
        cx.spawn(async move |cx| match opening.await {
            Ok((window, _)) => cx.update(|cx| {
                cx.default_global::<Open>().0 = Some(window);
                let _ = window.update(cx, |_, window, _| window.activate_window());
            }),
            Err(error) => tracing::error!(%error, "the search could not be opened"),
        })
        .detach();
    });
}

/// What was found in one section.
#[derive(Clone)]
struct Group {
    name: SharedString,
    hits: Vec<Hit>,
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
    /// Where somebody was when they began to search.
    from: Option<AnyWindowHandle>,
    /// Which of the [`FILTERS`].
    filter: usize,
    known: Vec<Hit>,
    results: Results,
    /// In a fixed order, so that nothing jumps when one section is faster than another.
    sections: Vec<Group>,
    chosen: usize,
    /// They went through the list. What they chose stays chosen when more is found.
    has_moved: bool,
    asking: Vec<Task<()>>,
    shelf: Shelf,
    scroll: ScrollHandle,
    was_active: bool,
    _follows: [Subscription; 6],
}

impl Finder {
    fn new(from: Option<AnyWindowHandle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search or ask anything"));
        words.update(cx, |words, cx| words.focus(window, cx));
        cx.subscribe_in(&words, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.look(cx);
            }
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.was_active = true;
            } else if this.was_active {
                Self::close(window, cx);
            }
        })
        .detach();
        let mut this = Self {
            words,
            from,
            filter: 0,
            known: Vec::new(),
            results: Results::default(),
            sections: Vec::new(),
            chosen: 0,
            has_moved: false,
            asking: Vec::new(),
            shelf: Shelf::new(cx),
            scroll: ScrollHandle::new(),
            was_active: false,
            _follows: Style::follow_system(window, cx),
        };
        this.look(cx);
        this
    }

    fn close(window: &mut Window, cx: &mut Context<Self>) {
        cx.default_global::<Open>().0 = None;
        window.remove_window();
    }

    /// Looks for what somebody typed, everywhere at once.
    fn look(&mut self, cx: &mut Context<Self>) {
        let words = self.words.read(cx).value().trim().to_owned();
        let small = words.to_lowercase();
        (self.chosen, self.has_moved) = (0, false);
        self.scroll.scroll_to_item(0);
        self.asking.clear();
        cx.notify();
        let mut known = known(!words.is_empty(), cx);
        if words.is_empty() {
            (self.known, self.filter, self.results) = (known, 0, Results::default());
            self.sections.clear();
            return;
        }
        known.retain(|hit| fits(&hit.title, &small).is_some());
        known.sort_by_key(|hit| fits(&hit.title, &small));
        known.truncate(PLACES);
        self.known = if self.filter == 0 { known } else { Vec::new() };
        self.ask_hub(cx);

        let before = std::mem::take(&mut self.sections);
        for section in sections().filter(|section| self.filter == 0 && section.is_for_me(cx)) {
            let Some(find) = section.find else { continue };
            // Until the answer is there, the last one stays, so that nothing flickers.
            let name = section.name_here(cx);
            let hits = before.iter().find(|group| group.name == name).map(|group| group.hits.clone());
            let at = self.sections.len();
            self.sections.push(Group { name, hits: hits.unwrap_or_default() });
            let words = small.clone();
            self.asking.push(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let found = cx.update(|cx| find(&words, cx)).await;
                let _ = this.update(cx, |this, cx| this.change(cx, |this| this.sections[at].hits = found));
            }));
        }
    }

    /// Asks for the words first, and for what they mean as soon as somebody stops typing.
    fn ask_hub(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let kinds = FILTERS[self.filter].kinds.iter().map(|kind| kind.to_string()).collect();
        let text = self.words.read(cx).value().trim().to_owned();
        let quick = Find { text, kinds, most: AT_FIRST, is_typing: true, ..Find::default() };
        self.results.is_loading = true;
        self.asking.push(cx.spawn(async move |this, cx| {
            for (pause, is_typing) in [(PAUSE, true), (THOUGHT, false)] {
                cx.background_executor().timer(pause).await;
                let (session, find) = (session.clone(), Find { is_typing, ..quick.clone() });
                let answer = cx.update(|cx| online(cx, async move { session.find(&find).await })).await;
                let is_there = this.update(cx, |this, cx| {
                    this.change(cx, |this| {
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
            kinds: FILTERS[self.filter].kinds.iter().map(|kind| kind.to_string()).collect(),
            skip: self.results.finds.len() as u32,
            most: MORE,
            ..Find::default()
        };
        let answer = online(cx, async move { session.find(&find).await });
        self.asking.push(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.change(cx, |this| {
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
    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Self)) {
        let before = self.hits(cx).into_iter().nth(self.chosen).filter(|_| self.has_moved);
        change(self);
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
        let mut groups = vec![Group { name: "Go to".into(), hits: self.known.clone() }];
        if words.is_empty() {
            return groups;
        }
        let results = self.results.finds.iter().map(|found| hit(found, cx)).collect();
        let others = self.sections.iter().map(|group| {
            let hits = group.hits.iter().take(FROM_SECTION).cloned().collect();
            Group { name: group.name.clone(), hits }
        });
        groups.push(Group { name: RESULTS.into(), hits: results });
        groups.extend(others);
        groups.retain(|group| !group.hits.is_empty());

        let is_place = self.known.iter().any(|hit| hit.title.to_lowercase() == words.to_lowercase());
        let at = if is_said_to_somebody(&words) && !is_place { 0 } else { groups.len() };
        let mut ask = Hit::new(Icon::Assistant, format!("Ask your assistant: {words}"), "", move |_, cx| {
            hub_chat_ui::ask(words.clone(), cx);
        });
        ask.color = Some(cx.style().colors.accent_text);
        groups.insert(at, Group { name: "".into(), hits: vec![ask] });
        groups
    }

    fn hits(&self, cx: &App) -> Vec<Hit> {
        self.groups(cx).into_iter().flat_map(|group| group.hits).collect()
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.hits(cx).len() as isize;
        if count > 0 {
            self.has_moved = true;
            self.chosen = (self.chosen as isize + by).rem_euclid(count) as usize;
            // The words over each group are lines in the list too.
            let mut left = self.chosen;
            let mut line = 0;
            for group in self.groups(cx) {
                line += usize::from(!group.name.is_empty());
                if left < group.hits.len() {
                    break;
                }
                left -= group.hits.len();
                line += group.hits.len();
            }
            self.scroll.scroll_to_item(if self.chosen == 0 { 0 } else { line + left });
            cx.notify();
        }
    }

    fn take(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.hits(cx).into_iter().nth(index) else { return };
        let (from, here) = (self.from, window.window_handle());
        Self::close(window, cx);
        cx.defer(move |cx| {
            // Without another window, this one is still there for a moment.
            let there = from.is_some_and(|from| from.update(cx, |_, window, cx| (hit.open)(window, cx)).is_ok());
            if !there {
                let _ = here.update(cx, |_, window, cx| (hit.open)(window, cx));
            }
        });
    }

    fn line(&self, index: usize, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_chosen = index == self.chosen;
        let light =
            HighlightStyle { color: Some(c.text), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let text = (!hit.text.is_empty()).then(|| {
            let marks = hit.marks.iter().map(|range| (range.clone(), light));
            let text = gpui_kit::StyledText::new(hit.text.clone()).with_highlights(marks);
            div().truncate().text_caption(&style).text_color(c.text_secondary).child(text)
        });
        div()
            .id(("hit", index))
            .role(Role::ListItem)
            .aria_label(hit.title.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(high(if hit.text.is_empty() { LINE } else { HIGH_LINE }))
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .when(is_chosen, |this| this.bg(c.selected))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.chosen != index {
                    (this.chosen, this.has_moved) = (index, true);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.take(index, window, cx)))
            .child(div().flex_none().flex().justify_center().w(px(28.)).child(match hit.picture {
                Some(picture) => self.shelf.square(picture, px(28.), hit.icon, cx),
                None => {
                    let icon = hit.icon.size(px(16.)).text_color(hit.color.unwrap_or(c.text_secondary));
                    icon.into_any_element()
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_body(&style).child(hit.title.clone()))
                    .children(text),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(240.))
                    .truncate()
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(hit.note.clone()),
            )
            .into_any_element()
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

/// The photo to show for it.
fn picture(found: &Found) -> Option<Uuid> {
    matches!(found.kind.as_str(), "photo" | "video" | "picture").then_some(found.id)
}

/// Something that the hub found. What has no place of its own in the app, the assistant tells about.
fn hit(found: &Found, cx: &App) -> Hit {
    let thing = Reference::from(found);
    let title = if found.title.is_empty() { &found.text } else { &found.title };
    let mut note: Vec<String> = found.page.map(|page| format!("Page {page}")).into_iter().collect();
    note.extend(Some(&found.within).filter(|within| !within.is_empty()).cloned());
    note.extend(found.at.map(|at| if found.kind == "event" { on(at) } else { ago(at) }));
    let way = thing.way(cx);
    let asked = format!("Show me “{title}”");
    let mut hit = Hit::new(thing.icon(), title.clone(), note.join(" · "), move |window, cx| match &way {
        Some(way) => way(window, cx),
        None => hub_chat_ui::ask(asked.clone(), cx),
    });
    hit.picture = picture(found);
    // The words are often only the title once more. And what a database says about something is only worth reading if it
    // is what somebody looks for.
    let is_worth_it = !found.text.is_empty() && (found.source != "home" || !found.marks.is_empty());
    if *title != found.text && is_worth_it {
        let (text, marks) = plain(&found.text, &found.marks);
        (hit.text, hit.marks) = (text.into(), marks);
    }
    hit
}

/// The text without the signs of Markdown, and where the marks are in it then.
fn plain(text: &str, marks: &[(u32, u32)]) -> (String, Vec<Range<usize>>) {
    let mut plain = String::with_capacity(text.len());
    // Where each byte of the text has gone.
    let mut places = Vec::with_capacity(text.len() + 1);
    let mut rest = text.chars().peekable();
    while let Some(letter) = rest.next() {
        places.extend(std::iter::repeat_n(plain.len(), letter.len_utf8()));
        let is_after_space = plain.is_empty() || plain.ends_with(' ');
        // A dash between two spaces is one of a list, because the text is on one line.
        let is_sign = matches!(letter, '*' | '#' | '`' | '|')
            || is_after_space && (letter == ' ' || letter == '-' && rest.peek() == Some(&' '));
        if !is_sign {
            plain.push(letter);
        }
    }
    places.push(plain.len());
    let moved = |(from, to): &(u32, u32)| {
        let range = *places.get(*from as usize)?..*places.get(*to as usize)?;
        (!range.is_empty()).then_some(range)
    };
    let marks = marks.iter().filter_map(moved).collect();
    (plain, marks)
}

/// Such as `Fri 14 Feb 2027, 18:00`. The year is only there if it is another one, and the time if there is one.
fn on(at: Timestamp) -> String {
    let (at, now) = (at.to_zoned_datetime(TimeZone::system()), ZonedDateTime::now());
    let day = at.strftime(if at.year() == now.year() { "%a %-d %b" } else { "%a %-d %b %Y" });
    let time = if at.time() == Time::midnight() { String::new() } else { at.strftime(", %H:%M").to_string() };
    format!("{day}{time}")
}

/// How well a name fits what somebody typed, in small letters. The best is the least: it begins with that, has it
/// somewhere, or has all of the words in another order.
fn fits(name: &str, typed: &str) -> Option<u8> {
    let name = name.to_lowercase();
    let begins = |word: &str| name.split(|c: char| !c.is_alphanumeric()).any(|known| known.starts_with(word));
    match name.find(typed) {
        Some(0) => Some(0),
        Some(_) => Some(1),
        None => typed.split_whitespace().all(begins).then_some(2),
    }
}

/// Whether this is a question or something to do, and not a few words to look for. It goes by the form alone, so that it
/// works in every language.
fn is_said_to_somebody(words: &str) -> bool {
    const SENTENCE: usize = 4;
    words.ends_with(['?', '？', '؟']) || words.split_whitespace().count() >= SENTENCE
}

/// Every place to go and everything that can be made, whoever looks for it. The parts of pages are too many for a list
/// that nobody has asked anything of yet.
fn known(with_parts: bool, cx: &mut App) -> Vec<Hit> {
    let mut known = Vec::new();
    known.push(Hit::new(Icon::Home, "Home", shortcut("Ctrl+1"), |_, cx| desk::show_home(cx)));
    // What is pinned comes first and has a number. The others say what they are for.
    let pinned = dock::pinned(cx);
    let has_keys = |index: usize| index < pinned.len().min(8);
    let others = dock::all(cx).into_iter().filter(|entry| pinned.iter().all(|other| other.key != entry.key));
    for (index, entry) in pinned.iter().cloned().chain(others).enumerate() {
        let note = if has_keys(index) { shortcut(&format!("Ctrl+{}", index + 2)).into() } else { entry.about };
        let key = entry.key;
        known.push(Hit::new(entry.icon, entry.name, note, move |_, cx| desk::open(&key, cx)));
    }
    // What is hidden can still be found.
    for place in all_places(cx).into_iter().filter(|place| place.is_hidden) {
        let key = place.key;
        known.push(Hit::new(place.icon, place.name, "Hidden", move |_, cx| desk::open(&key, cx)));
    }
    let mine: Vec<_> = sections().filter(|section| section.is_for_me(cx)).collect();
    for section in mine.iter().filter(|section| section.unlisted) {
        let id = section.id;
        let go = move |_: &mut Window, cx: &mut App| hub_app::go_to(id, cx);
        known.push(Hit::new(section.icon, section.name, "", go));
    }
    for section in &mine {
        let Some(create) = creates(section, cx) else { continue };
        for create in std::iter::once(create).chain(section.more.iter().copied()) {
            let id = section.id;
            let make = move |_: &mut Window, cx: &mut App| {
                go_to_and(id, move |window, cx| (create.make)(window, cx), cx);
            };
            known.push(Hit::new(Icon::Add, create.name, section.name_here(cx), make));
        }
    }
    for section in mine.iter().filter(|_| with_parts) {
        // What stands in for a page has parts of its own.
        let is_ours = Screens::all(cx).read(cx).instead_of(section.id).is_none();
        for part in section.parts.iter().filter(|_| is_ours) {
            let id = section.id;
            let go = move |_: &mut Window, cx: &mut App| match part.enter {
                Some(enter) => go_to_and(id, enter, cx),
                None => hub_app::go_to(id, cx),
            };
            let place = match section.setting {
                true => format!("Settings › {}", section.name).into(),
                false => section.name_here(cx),
            };
            known.push(Hit::new(part.icon, part.name, place, go));
        }
    }
    for section in mine.iter().filter(|section| section.setting) {
        let id = section.id;
        let go = move |_: &mut Window, cx: &mut App| hub_app::go_to(id, cx);
        known.push(Hit::new(section.icon, section.name, "Settings", go));
    }
    for name in window_sets(cx) {
        let title = format!("Open “{name}”");
        let open = move |_: &mut Window, cx: &mut App| open_window_set(&name, cx);
        known.push(Hit::new(Icon::Named("window-set"), title, "Saved layout", open));
    }
    let mut command = |icon, title: &'static str, keys: &str, open: fn(&mut Window, &mut App)| {
        known.push(Hit::new(icon, title, shortcut(keys), open));
    };
    command(Icon::Window, "Duplicate window", "Ctrl+Shift+N", show_twice);
    command(Icon::Undo, "Reopen closed tab", "Ctrl+Shift+T", |_, cx| bring_back(cx));
    command(Icon::Panel, "Merge all windows", "", gather);
    command(Icon::Named("window-set"), "Save window layout", "", window_menu::remember);
    command(Icon::Named("keyboard"), "Keyboard shortcuts", "Ctrl+/", crate::shortcuts::show);
    known
}

impl Render for Finder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.card_radius;
        let mut lines = Vec::new();
        let mut index = 0;
        for group in self.groups(cx) {
            let name = (!group.name.is_empty()).then(|| {
                div()
                    .flex_none()
                    .px(px(12.))
                    .pt(px(if index == 0 { 4. } else { 12. }))
                    .pb(px(4.))
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(group.name.clone())
                    .into_any_element()
            });
            lines.extend(name);
            for hit in &group.hits {
                lines.push(self.line(index, hit, cx));
                index += 1;
            }
            let left = self.results.total.saturating_sub(self.results.finds.len() as u32);
            if group.name == RESULTS && left > 0 {
                lines.push(self.more(left, cx));
            }
        }
        let has_words = !self.words.read(cx).value().trim().is_empty();
        let filters = has_words.then(|| {
            let names = FILTERS.iter().enumerate().map(|(at, filter)| self.filter_named(at, filter.name, cx));
            let names: Vec<_> = names.collect();
            div().relative().flex().flex_none().gap(px(4.)).px(px(12.)).pt(px(8.)).children(names)
        });
        let card = div()
            .relative()
            .flex()
            .flex_col()
            .w(WIDTH)
            .max_h(HEIGHT)
            .rounded(radius)
            // What is next to the card is nothing, but a click in it is not for nothing.
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(floating_sheet(radius))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(high(54.))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(c.divider)
                    .gap(px(12.))
                    .child(Icon::Search.size(px(16.)).flex_none().text_color(c.text_secondary))
                    .child(
                        Input::new(&self.words)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false)
                            .aria_label("Search")
                            .px(px(0.))
                            .text_size(pt(17.))
                            .line_height(pt(26.)),
                    ),
            )
            .children(filters)
            .child(
                div()
                    .id("hits")
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .p(px(6.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(lines),
            );
        div()
            .key_context(CONTEXT)
            .size_full()
            .p(FLOATING_SHADOW)
            .font_family(style.text_font.clone())
            .text_body(&style)
            .text_color(c.text)
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Take, window, cx| this.take(this.chosen, window, cx)))
            .on_action(cx.listener(|_, _: &Leave, window, cx| Self::close(window, cx)))
            .on_action(cx.listener(|this, _: &NextFilter, _, cx| {
                this.turn_to((this.filter + 1) % FILTERS.len(), cx);
            }))
            .on_action(cx.listener(|this, _: &LastFilter, _, cx| {
                this.turn_to((this.filter + FILTERS.len() - 1) % FILTERS.len(), cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, window, cx| Self::close(window, cx)))
            .child(card)
            .child(glides())
            .with_animation("comes-in", Animation::new(PAGE).with_easing(settle), |this, t| {
                this.opacity(t).relative().top(px(-8. * (1. - t)))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signs_of_markdown_are_left_out() {
        let text = "… - To fill up the **boiler**, open the tap - *Blåser* # Ås";
        let at = |word: &str| text.find(word).map(|from| (from as u32, (from + word.len()) as u32)).unwrap();
        let (plain, marks) = plain(text, &[at("boiler"), at("Blåser"), at("Ås")]);
        assert_eq!(plain, "… To fill up the boiler, open the tap Blåser Ås");
        assert_eq!(marks.into_iter().map(|mark| &plain[mark]).collect::<Vec<_>>(), ["boiler", "Blåser", "Ås"]);
        assert_eq!(super::plain("well-known 5 - 3", &[]).0, "well-known 5 3");
    }

    #[test]
    fn what_begins_with_the_words_comes_first() {
        let fits = |typed| ["New meeting", "Merge all windows", "Start a new meeting"].map(|name| fits(name, typed));
        assert_eq!(fits("new meeting"), [Some(0), None, Some(1)]);
        assert_eq!(fits("meeting new"), [Some(2), None, Some(2)]);
        assert_eq!(fits("me"), [Some(1), Some(0), Some(1)]);
        assert_eq!(fits("new meetings of today"), [None; 3]);
    }

    #[test]
    fn a_sentence_is_for_the_ai_and_a_few_words_are_looked_for() {
        for words in ["What should we do this weekend?", "sunset?", "remind me to water the plants", "Når er det jul?"]
        {
            assert!(is_said_to_somebody(words), "{words}");
        }
        for words in ["dentist", "dentist with leo", "New event"] {
            assert!(!is_said_to_somebody(words), "{words}");
        }
    }
}
