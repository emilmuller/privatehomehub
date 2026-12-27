//! Asks for something that the hub keeps, or for a page on the web.

use std::{rc::Rc, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, KeyBinding, Pixels, ScrollHandle, SharedString, Task, Window, actions,
    div, px,
};
use hub_app::{Account, AskHub, Hit, failure, online};
use hub_client::{
    Error,
    protocol::{
        Audience,
        search::{Find, Finds, Found},
    },
};
use hub_files_ui::Shelf;
use hub_ui::{
    ActiveStyle, Asked, Button, Field, Icon, Kind, Notice, Scrolls, Segmented, StyledText, Tone, close_dialog, high,
    open_dialog, progress_ring, smooth,
};
use hub_views::search::{Filter, SOURCES, is_address};
use jiff::Timestamp;

use crate::line;

actions!(choosing, [Up, Down]);

/// Where the keys count.
const CONTEXT: &str = "Choosing";
const WIDTH: Pixels = px(620.);
/// It stays as high as it is, whatever is found.
const HEIGHT: f32 = 340.;
/// Between the last letter and the question to the hub, and until it also looks for the meaning.
const PAUSES: [(Duration, bool); 2] = [(Duration::from_millis(120), true), (Duration::from_millis(250), false)];
const AT_FIRST: u32 = 20;
const MORE: u32 = 30;

pub fn init(cx: &mut App) {
    let keys = format!("{CONTEXT} > Input");
    cx.bind_keys([KeyBinding::new("up", Up, Some(&keys)), KeyBinding::new("down", Down, Some(&keys))]);
}

/// What somebody chose.
#[derive(Debug, Clone, PartialEq)]
pub enum Chosen {
    Thing(Found),
    /// The address of a page on the web, as they typed it.
    Web(String),
}

type Take = Rc<dyn Fn(Chosen, &mut App) -> Task<Result<(), Error>>>;

/// What somebody can choose from, and what for.
#[derive(Clone, Copy)]
pub struct Choice {
    /// The title of the dialog.
    pub title: &'static str,
    /// What they can look for alone.
    pub filters: &'static [Filter],
    /// Only what a page of the wiki can be based on that these people read.
    pub source_for: Option<Audience>,
}

/// Asks for a source for a page of the wiki that these people read.
pub fn choose_source(
    page: Audience,
    take: impl Fn(Chosen, &mut App) -> Task<Result<(), Error>> + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    choose(Choice { title: "Add source", filters: &SOURCES, source_for: Some(page) }, take, window, cx);
}

/// Asks for one thing. The dialog stays until `take` is done with it, and says what went wrong.
pub fn choose(
    from: Choice,
    take: impl Fn(Chosen, &mut App) -> Task<Result<(), Error>> + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let take: Take = Rc::new(take);
    let make = move |window: &mut Window, cx: &mut App| {
        let choosing = cx.new(|cx| Choosing::new(from, take, window, cx));
        let focus = choosing.read(cx).words.focus_handle(cx);
        Asked::focused(choosing, focus)
    };
    open_dialog(from.title, WIDTH, make, window, cx);
}

struct Choosing {
    from: Choice,
    take: Take,
    words: Entity<InputState>,
    /// Which of the filters.
    filter: usize,
    found: Finds,
    is_loading: bool,
    /// Which line the keys are at.
    at: usize,
    asking: Option<Task<()>>,
    /// The line that the hub is adding.
    taking: Option<(usize, Task<()>)>,
    trouble: Option<SharedString>,
    shelf: Shelf,
    scroll: ScrollHandle,
}

impl Choosing {
    fn new(from: Choice, take: Take, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search, or paste a web address"));
        cx.subscribe_in(&words, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.look(cx),
            InputEvent::PressEnter { .. } => this.choose(this.at, window, cx),
            _ => {}
        })
        .detach();
        let mut this = Self {
            from,
            take,
            words,
            filter: 0,
            found: Finds::default(),
            is_loading: true,
            at: 0,
            asking: None,
            taking: None,
            trouble: None,
            shelf: Shelf::new(cx),
            scroll: ScrollHandle::new(),
        };
        this.look(cx);
        this
    }

    fn typed(&self, cx: &App) -> String {
        self.words.read(cx).value().trim().to_owned()
    }

    fn question(&self, cx: &App) -> Find {
        let text = self.typed(cx);
        // Without any words, the last things that came in are the likeliest ones, if somebody could also look for them alone.
        let is_empty = text.is_empty();
        let kinds = self.from.filters[self.filter].kinds();
        let kinds = match is_empty && kinds.is_empty() {
            true => self.from.filters.iter().flat_map(Filter::kinds).collect(),
            false => kinds,
        };
        Find {
            text,
            kinds,
            until: is_empty.then(Timestamp::now),
            is_newest_first: is_empty,
            most: AT_FIRST,
            source_for: self.from.source_for,
            ..Find::default()
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        (self.at, self.trouble, self.is_loading) = (0, None, true);
        self.scroll.scroll_to_item(0);
        let (session, find) = (Account::session(cx), self.question(cx));
        self.asking = Some(cx.spawn(async move |this, cx| {
            for (pause, is_typing) in PAUSES {
                cx.background_executor().timer(pause).await;
                let (session, find) = (session.clone(), Find { is_typing, ..find.clone() });
                let answer = cx.update(|cx| online(cx, async move { session.find(&find).await })).await;
                let is_there = this.update(cx, |this, cx| {
                    this.is_loading = is_typing;
                    match answer {
                        Ok(found) => this.found = found,
                        Err(error) if !is_typing => this.trouble = Some(failure(&error, cx)),
                        Err(_) => {}
                    }
                    cx.notify();
                });
                if is_there.is_err() {
                    return;
                }
            }
        }));
        cx.notify();
    }

    fn find_more(&mut self, cx: &mut Context<Self>) {
        if self.is_loading {
            return;
        }
        self.is_loading = true;
        let session = Account::session(cx);
        let find = Find { skip: self.found.finds.len() as u32, most: MORE, ..self.question(cx) };
        self.asking = Some(cx.ask(async move { session.find(&find).await }, |this, answer, cx| {
            this.is_loading = false;
            match answer {
                Ok(found) => {
                    this.found.finds.extend(found.finds);
                    this.found.total = found.total;
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        }));
        cx.notify();
    }

    /// Everything in the list, in its order. An address comes first, unless it may just as well be the name of a file.
    fn all(&self, cx: &App) -> Vec<Chosen> {
        let mut all: Vec<Chosen> = self.found.finds.iter().cloned().map(Chosen::Thing).collect();
        let typed = self.typed(cx);
        match is_address(&typed) {
            Some(true) => all.insert(0, Chosen::Web(typed)),
            Some(false) => all.push(Chosen::Web(typed)),
            None => {}
        }
        all
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.all(cx).len() as isize;
        if count > 0 {
            self.at = (self.at as isize + by).rem_euclid(count) as usize;
            self.scroll.scroll_to_item(self.at);
            cx.notify();
        }
    }

    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = self.all(cx).into_iter().nth(at).filter(|_| self.taking.is_none()) else { return };
        let taken = (self.take)(chosen, cx);
        let waiting = cx.spawn_in(window, async move |this, cx| {
            let taken = taken.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match taken {
                    Ok(()) => close_dialog(window, cx),
                    Err(error) => (this.taking, this.trouble) = (None, Some(failure(&error, cx))),
                }
                cx.notify();
            });
        });
        (self.at, self.taking, self.trouble) = (at, Some((at, waiting)), None);
        cx.notify();
    }

    fn line(&self, at: usize, chosen: &Chosen, cx: &mut Context<Self>) -> AnyElement {
        let mut hit = match chosen {
            Chosen::Thing(found) => crate::hit(found, cx),
            Chosen::Web(address) => Hit::new(Icon::Globe, address.clone(), "Web page", |_, _| {}),
        };
        let is_taken = self.taking.as_ref().is_some_and(|(taken, _)| *taken == at);
        if is_taken {
            hit.note = "Adding…".into();
        }
        line(("thing", at), &hit, self.at == at, &self.shelf, cx)
            .cursor_pointer()
            .when(self.taking.is_some() && !is_taken, |this| this.opacity(0.5))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.at != at && this.taking.is_none() {
                    this.at = at;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.choose(at, window, cx)))
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let all = self.all(cx);
        if all.is_empty() {
            let middle = div().h(high(HEIGHT)).flex().items_center().justify_center();
            return match self.is_loading {
                true => middle.child(progress_ring("looking", px(24.), cx)),
                false => middle.text_note(&style).child("No results"),
            }
            .into_any_element();
        }
        let lines: Vec<AnyElement> = all.iter().enumerate().map(|(at, chosen)| self.line(at, chosen, cx)).collect();
        let left = self.found.total.saturating_sub(self.found.finds.len() as u32);
        let more = (left > 0).then(|| {
            let words = if self.is_loading { "Loading…".into() } else { format!("Show more ({left})") };
            let more = Button::new("more", words).kind(Kind::Subtle).small();
            div()
                .flex()
                .flex_none()
                .justify_center()
                .py(px(6.))
                .child(more.disabled(self.is_loading).on_click(cx.listener(|this, _, _, cx| this.find_more(cx))))
        });
        div()
            .id("things")
            .h(high(HEIGHT))
            .mx(px(-12.))
            .flex()
            .flex_col()
            .scrolls()
            .track_scroll(&self.scroll)
            .children(lines)
            .children(more)
            .into_any_element()
    }
}

impl Render for Choosing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let names = self.from.filters.iter().map(|filter| filter.name.into()).collect();
        let filters = Segmented::of("kinds", names, self.filter, move |filter, _, cx| {
            let _ = this.update(cx, |this, cx| {
                (this.filter, this.found) = (filter, Finds::default());
                this.look(cx);
            });
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, words));
        div()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Field::new(&self.words, "Search").bare().icon(Icon::Search))
            .child(div().flex().child(filters))
            .child(smooth("choose-trouble").in_gap(px(12.)).children(trouble))
            .child(self.list(cx))
    }
}
