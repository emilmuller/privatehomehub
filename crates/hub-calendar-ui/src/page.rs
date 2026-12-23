use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Global, KeyBinding, Pixels, Point, ScrollHandle,
    SharedString, Task, WeakEntity, Window, actions, canvas, div, px,
};
use hub_app::{Account, failure, on_change, online};
use hub_client::protocol::{Person, calendar::*};
use hub_ui::{
    ActiveStyle, Button, Icon, Notice, Segmented, StyledText, Tone, motion::Rise, nav_is_narrow, passing, region,
};
use jiff::{
    ToSpan, ZonedDateTime,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use uuid::Uuid;

use crate::{
    TOPICS,
    details::{self, Details},
    drag::Landing,
    editor::Editor,
    layout,
    motion::slide_in,
    next,
    pull::Pull,
    quick::{Quick, QuickEvent},
    sky::Days,
    tint::Tint,
    words,
};

actions!(calendar, [GoToday, GoBack, GoOn, ShowDay, ShowWeek, ShowMonth, ShowAgenda, NewEvent, Undo]);

const KEYS: &str = "Calendar";

/// Long enough to notice and to reach.
const UNDO_SHOWN: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    Day,
    Week,
    #[default]
    Month,
    Agenda,
}

const VIEWS: [View; 4] = [View::Day, View::Week, View::Month, View::Agenda];
const VIEW_NAMES: &[&str] = &["Day", "Week", "Month", "Agenda"];

/// How somebody left the calendar. Only for as long as the app runs, and only for that person: others may use the
/// same computer.
#[derive(Clone, Default)]
struct Kept {
    user: Uuid,
    view: View,
    hidden: HashSet<Uuid>,
    only: Option<Uuid>,
}

impl Global for Kept {}

/// What dialogs take along from the page, because they outlive the moment they were opened in.
#[derive(Clone)]
pub struct Known {
    pub page: WeakEntity<CalendarPage>,
    pub calendars: Rc<Vec<Calendar>>,
    pub people: Rc<Vec<Person>>,
    pub today: Date,
    pub zone: TimeZone,
}

impl Known {
    pub fn name(&self, person: Uuid) -> Option<String> {
        self.people.iter().find(|known| known.id == person).map(|known| known.name.clone())
    }
}

/// The calendar: what is on, and everything people can do with it.
pub struct CalendarPage {
    pub view: View,
    /// The day everything else is around.
    pub day: Date,
    pub today: Date,
    pub now: DateTime,
    pub zone: TimeZone,
    pub calendars: Rc<Vec<Calendar>>,
    pub people: Rc<Vec<Person>>,
    pub occurrences: Rc<Vec<Occurrence>>,
    /// Calendars somebody switched off.
    pub hidden: HashSet<Uuid>,
    /// Shows a single calendar, usually one that combines others.
    pub only: Option<Uuid>,
    /// The month the small calendar shows.
    pub small: Date,
    pub hours: ScrollHandle,
    pub sky: Days,
    /// How much room there was for the days when they were last drawn.
    pub room: Rc<Cell<(f32, f32)>>,
    /// What somebody is drawing over the hours.
    pub pull: Option<Pull>,
    pub landing: Option<Landing>,
    /// Where the button of the mouse went down on an event.
    pub pressed: Rc<Cell<Point<Pixels>>>,
    /// The last change that can be taken back: its name, what it was, and when it stops being shown.
    undo: Option<(Uuid, SharedString, Task<()>)>,
    /// Whether the panel is over the days, in a window without room for both next to each other.
    panel_open: bool,
    quick: Entity<Quick>,
    focus: FocusHandle,
    loaded: bool,
    trouble: Option<SharedString>,
    /// Why an event did not go where it was dragged.
    not_moved: Option<SharedString>,
    /// Goes up with every request, so that a late answer never replaces a newer one.
    asked: u64,
    /// Where the view came from last, and how many times it moved.
    moved: (f32, usize),
    _clock: Task<()>,
}

/// An occurrence that somebody wants to see from elsewhere in the app. The page takes it.
#[derive(Default)]
struct Wanted(Option<Occurrence>);

impl Global for Wanted {}

/// Shows an occurrence as soon as the page is there and knows its calendars.
pub fn show_soon(occurrence: Occurrence, cx: &mut App) {
    cx.set_global(Wanted(Some(occurrence)));
}

impl CalendarPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_keys(cx);
        let user = cx.global::<Account>().me.user_id;
        let kept = cx.try_global::<Kept>().filter(|kept| kept.user == user).cloned().unwrap_or_default();
        let now = ZonedDateTime::now();
        let quick = cx.new(|cx| Quick::new(window, cx));
        cx.subscribe_in(&quick, window, |this, _, event, window, cx| match event {
            QuickEvent::Added(event) => this.go(event.details.when.start().date(), cx),
            QuickEvent::Edit(details) => this.edit_new(*details.clone(), window, cx),
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        // Somewhere in the morning, or a bit above the current time.
        let hours = ScrollHandle::new();
        let first_hour = if now.hour() < 13 { 7.25 } else { f32::from(now.hour()) - 5. };
        hours.set_offset(gpui_kit::point(px(0.), px(-first_hour * crate::week::HOUR)));

        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(30)).await;
                if this.update(cx, |this: &mut Self, cx| this.tick(cx)).is_err() {
                    return;
                }
            }
        });
        let wanted = cx.default_global::<Wanted>().0.as_ref().map(|occurrence| occurrence.when.start().date());
        let day = wanted.unwrap_or(now.date());
        let mut page = Self {
            view: kept.view,
            day,
            today: now.date(),
            now: now.datetime(),
            zone: now.time_zone().clone(),
            calendars: Rc::default(),
            people: Rc::default(),
            occurrences: Rc::default(),
            hidden: kept.hidden,
            only: kept.only,
            small: day.first_of_month(),
            hours,
            sky: Days::default(),
            room: Rc::new(Cell::new((620., 520.))),
            pull: None,
            landing: None,
            pressed: Rc::default(),
            undo: None,
            panel_open: false,
            quick,
            focus,
            loaded: false,
            trouble: None,
            not_moved: None,
            asked: 0,
            moved: (0., 0),
            _clock: clock,
        };
        page.load_calendars(cx);
        page.load(cx);
        on_change(cx, TOPICS, |this, cx| {
            this.load(cx);
            this.load_calendars(cx);
        });
        page
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let now = ZonedDateTime::now();
        self.now = now.datetime();
        self.today = now.date();
        // Nothing says when a view that the AI made shows something else.
        let is_made = |calendar: &Calendar| matches!(&calendar.details.content, CalendarContent::Live { view } if view != "calendar_birthdays");
        if self.calendars.iter().any(is_made) {
            self.load(cx);
        }
        cx.notify();
    }

    /// The first day that is shown, and the first one that is not.
    pub fn range(&self) -> (Date, Date) {
        match self.view {
            View::Day => (self.day, words::days_after(self.day, 1)),
            View::Week => {
                let start = layout::week_start(self.day, region().first_weekday);
                (start, words::days_after(start, 7))
            }
            View::Month => {
                let weeks = layout::month_weeks(self.day, region().first_weekday);
                (weeks[0], words::days_after(weeks[weeks.len() - 1], 7))
            }
            View::Agenda => (self.day, words::days_after(self.day, 42)),
        }
    }

    pub fn load_calendars(&mut self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let call = online(cx, async move { tokio::try_join!(session.calendars(), session.people()) });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok((calendars, people)) => {
                        this.calendars = Rc::new(calendars);
                        this.people = Rc::new(people.into_iter().map(|person| person.person).collect());
                        if this.only.is_some_and(|only| this.calendar(only).is_none()) {
                            this.only = None;
                        }
                        let (calendars, zone) = (this.calendars.clone(), this.zone.clone());
                        this.quick.update(cx, |quick, cx| quick.set_calendars(calendars, zone, cx));
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Fetches what is on, with as much again before and after it, so that going there takes no time.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let (from, to) = self.range();
        let around = (to - from).get_days().max(7);
        let request = AgendaRequest {
            from: words::days_after(from, -around),
            to: words::days_after(to, around),
            time_zone: hub_client::time_zone(),
            calendars: vec![],
        };
        let session = Account::session(cx);
        let call = online(cx, async move { session.agenda(&request).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.loaded = true;
                match answer {
                    Ok(agenda) => {
                        this.occurrences = Rc::new(agenda.occurrences);
                        this.trouble = agenda.problems.first().map(|problem| {
                            let name = this.calendar(problem.calendar).map_or("A calendar", |c| &c.details.name);
                            format!("{name}: {}", problem.reason).into()
                        });
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
    }

    pub fn calendar(&self, id: Uuid) -> Option<&Calendar> {
        self.calendars.iter().find(|calendar| calendar.id == id)
    }

    /// The calendars whose events are shown.
    pub fn shown(&self) -> HashSet<Uuid> {
        let Some(only) = self.only else {
            return self.calendars.iter().map(|calendar| calendar.id).filter(|id| !self.hidden.contains(id)).collect();
        };
        let (mut found, mut open) = (HashSet::new(), vec![only]);
        while let Some(id) = open.pop() {
            if found.insert(id)
                && let Some(CalendarContent::Combined { calendars }) = self.calendar(id).map(|c| &c.details.content)
            {
                open.extend(calendars);
            }
        }
        found
    }

    /// What is on and not switched off.
    pub fn visible(&self) -> Vec<Occurrence> {
        let shown = self.shown();
        self.occurrences.iter().filter(|occurrence| shown.contains(&occurrence.calendar)).cloned().collect()
    }

    /// The colour of every calendar.
    pub fn tints(&self, cx: &App) -> Tints {
        let style = cx.style();
        let of = |calendar: &Calendar| (calendar.id, Tint::of(&calendar.details.color, &style));
        Tints { calendars: self.calendars.iter().map(of).collect(), other: Tint::of("#7A8794", &style) }
    }

    /// Whether people can change what is in it.
    pub fn is_editable(&self, occurrence: &Occurrence) -> bool {
        occurrence.event.is_some()
            && self.calendar(occurrence.calendar).is_some_and(|c| c.details.content == CalendarContent::Events)
    }

    pub fn keep(&self, cx: &mut Context<Self>) {
        let user = cx.global::<Account>().me.user_id;
        cx.set_global(Kept { user, view: self.view, hidden: self.hidden.clone(), only: self.only });
    }

    pub fn go(&mut self, day: Date, cx: &mut Context<Self>) {
        let before = self.range();
        let direction = if day < self.day { -1. } else { 1. };
        self.day = day;
        self.small = day.first_of_month();
        if self.range() != before {
            self.moved = (direction, self.moved.1 + 1);
            self.load(cx);
        }
        cx.notify();
    }

    fn step(&mut self, by: i32, cx: &mut Context<Self>) {
        let day = match self.view {
            View::Day => words::days_after(self.day, by),
            View::Week => words::days_after(self.day, by * 7),
            View::Month => self.day.first_of_month().saturating_add(by.months()),
            View::Agenda => words::days_after(self.day, by * 28),
        };
        self.go(day, cx);
    }

    pub fn show(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view != view {
            self.view = view;
            self.moved = (0., self.moved.1 + 1);
            self.keep(cx);
            self.load(cx);
            cx.notify();
        }
    }

    /// Opens a day by itself, from the month or the small calendar.
    pub fn open_day(&mut self, day: Date, cx: &mut Context<Self>) {
        self.go(day, cx);
        self.show(View::Day, cx);
    }

    /// Where a new event goes: the first shown calendar of the family that takes events.
    pub fn default_calendar(&self) -> Option<Uuid> {
        let takes_events = |calendar: &&Calendar| calendar.details.content == CalendarContent::Events;
        let shown = self.shown();
        let mut all = self.calendars.iter().filter(takes_events);
        all.clone().find(|calendar| shown.contains(&calendar.id)).or_else(|| all.next()).map(|calendar| calendar.id)
    }

    /// Opens an empty event at this time, or for the whole day.
    pub fn new_event(&mut self, at: DateTime, whole_day: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(calendar) = self.default_calendar() else { return };
        let when = if whole_day {
            When::Days { first: at.date(), last: at.date() }
        } else {
            let end = at.saturating_add(1.hour());
            When::Times { start: at, end, time_zone: hub_client::time_zone(), end_time_zone: None }
        };
        self.edit_new(crate::editor::empty(calendar, when), window, cx);
    }

    /// Opens an empty event for the time that was drawn.
    pub fn new_event_until(&mut self, start: DateTime, end: DateTime, window: &mut Window, cx: &mut Context<Self>) {
        let Some(calendar) = self.default_calendar() else { return };
        let when = When::Times { start, end, time_zone: hub_client::time_zone(), end_time_zone: None };
        self.edit_new(crate::editor::empty(calendar, when), window, cx);
    }

    fn new_event_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hour = if self.day == self.today { (self.now.hour() + 1).min(23) } else { 9 };
        self.new_event(self.day.at(hour, 0, 0, 0), false, window, cx);
    }

    fn edit_new(&mut self, details: EventDetails, window: &mut Window, cx: &mut Context<Self>) {
        Editor::open(details, None, self.known(cx), window, cx);
    }

    pub fn open(&mut self, occurrence: &Occurrence, window: &mut Window, cx: &mut Context<Self>) {
        Details::open(occurrence.clone(), self.is_editable(occurrence), self.known(cx), window, cx);
    }

    /// Moves an event to another day or time, as if it had been edited.
    pub fn move_to(&mut self, moved: &Occurrence, start: DateTime, window: &mut Window, cx: &mut Context<Self>) {
        let when = moved_when(moved, start, &self.zone);
        self.change_when(moved, when, window, cx);
    }

    pub fn change_when(&mut self, moved: &Occurrence, when: When, window: &mut Window, cx: &mut Context<Self>) {
        if when == moved.when {
            return;
        }
        if moved.original.is_some() {
            details::ask_which_to_move(moved.clone(), when, self.known(cx), window, cx);
        } else {
            self.save_move(moved.clone(), when, Scope::All, cx);
        }
    }

    pub fn save_move(&mut self, moved: Occurrence, when: When, scope: Scope, cx: &mut Context<Self>) {
        let Some(id) = moved.event else { return };
        self.not_moved = None;
        // Shown where it was dropped right away. The hub has the last word.
        let mut occurrences = (*self.occurrences).clone();
        if let Some(found) = occurrences.iter_mut().find(|o| o.event == moved.event && o.original == moved.original) {
            place(found, &when, &self.zone);
        }
        self.occurrences = Rc::new(occurrences);
        self.asked += 1;

        let undo = Uuid::now_v7();
        let words = format!("{}: {}", moved.title, words::when(&when, self.today));
        let session = Account::session(cx);
        let call = online(cx, async move {
            let event = session.event(id).await?;
            let details = EventDetails { when, ..event.details };
            let edit = EditEvent { version: event.version, scope, original: moved.original, undo: Some(undo), details };
            session.change_event(id, &edit).await
        });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(_) => this.can_undo(undo, words, cx),
                    Err(error) => {
                        this.not_moved = Some(failure(&error, cx));
                        // Back to where it was.
                        this.load(cx);
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Offers to take a change back that was just made.
    pub fn can_undo(&mut self, undo: Uuid, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        let passes = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_SHOWN).await;
            let _ = this.update(cx, |this, cx| {
                this.undo = None;
                cx.notify();
            });
        });
        self.undo = Some((undo, words.into(), passes));
        cx.notify();
    }

    pub fn focus_days(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some((undo, ..)) = self.undo.take() else { return };
        self.not_moved = None;
        let session = Account::session(cx);
        let call = online(cx, async move { session.undo_event_change(undo).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(()) => this.load(cx),
                    Err(error) => this.not_moved = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// What dialogs need to know.
    pub fn known(&self, cx: &mut Context<Self>) -> Known {
        Known {
            page: cx.weak_entity(),
            calendars: self.calendars.clone(),
            people: self.people.clone(),
            today: self.today,
            zone: self.zone.clone(),
        }
    }

    fn heading(&self) -> (String, String) {
        match self.view {
            View::Day => (self.day.strftime("%-d %B").to_string(), self.day.strftime("%A").to_string()),
            View::Month => (self.day.strftime("%B").to_string(), self.day.strftime(" %Y").to_string()),
            View::Week => {
                let (from, to) = self.range();
                words::span(from, words::days_after(to, -1))
            }
            View::Agenda => ("Coming up".into(), String::new()),
        }
    }

    fn header(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let (heading, year) = self.heading();
        let view = VIEWS.iter().position(|view| *view == self.view).unwrap_or_default();
        let pick = cx.listener(|this, index: &usize, _, cx| this.show(VIEWS[*index], cx));
        let arrow = |id, icon, name, by| {
            Button::icon_only(id, icon, name).on_click(cx.listener(move |this, _, _, cx| this.step(by, cx)))
        };
        let title = div()
            .flex()
            .items_baseline()
            .heading(&style, px(if narrow { 32. } else { 38. }))
            .child(div().min_w_0().truncate().child(heading))
            .child(
                div()
                    .flex_none()
                    .pl(px(10.))
                    .font_weight(gpui_kit::FontWeight::LIGHT)
                    .text_color(style.colors.text_secondary)
                    .child(year.trim().to_owned()),
            );
        let next = self.next_up(cx).map(|(color, words)| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_body(&style)
                .text_color(style.colors.text_secondary)
                .child(div().flex_none().size(px(8.)).rounded_full().bg(color))
                .child(div().min_w_0().truncate().child(words))
        });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(4.))
                    .child(
                        div().flex().flex_col().flex_1().min_w_0().gap(px(6.)).mt(px(-3.)).child(title).children(next),
                    )
                    .child(arrow("back", Icon::ChevronLeft, "Earlier", -1))
                    .child(
                        Button::new("today", "Today").on_click(cx.listener(|this, _, _, cx| this.go(this.today, cx))),
                    )
                    .child(arrow("on", Icon::ChevronRight, "Later", 1))
                    .child(div().w(px(6.)))
                    .child(
                        Button::new("new", "New event")
                            .primary()
                            .icon(Icon::Add)
                            .on_click(cx.listener(|this, _, window, cx| this.new_event_now(window, cx))),
                    )
                    .when(narrow, |this| {
                        this.child(
                            Button::icon_only("panel", Icon::Panel, "Calendars").selected(self.panel_open).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.panel_open = !this.panel_open;
                                    cx.notify();
                                }),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().flex_1().min_w_0().child(self.quick.clone()))
                    .child(Segmented::new("view", VIEW_NAMES, view, move |index, window, cx| pick(&index, window, cx))),
            )
    }

    /// What is on now or comes next, in a few words, and the colour that goes with it.
    fn next_up(&self, cx: &App) -> Option<(gpui_kit::Hsla, String)> {
        let now = self.zone.to_timestamp(self.now).ok()?;
        let visible = self.visible();
        let next = next::next(&visible, now)?;
        // The agenda of another month may be here instead of what is really next.
        if self.range().0 > self.today
            || layout::is_bar(next)
            || next.starts_at.as_second() - now.as_second() > 6 * 86_400
        {
            return None;
        }
        let label = if next.starts_at <= now { "Now" } else { "Next" };
        let words = format!("{label}: {}, {}", next.title, next::when(next, now, &self.zone));
        Some((self.tints(cx).of(next, cx).solid, words))
    }

    /// Notices how much room the days have. If that changed, they are drawn once more to fit.
    fn measure(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (room, page) = (self.room.clone(), cx.entity());
        canvas(
            move |bounds: Bounds<Pixels>, _, cx| {
                let now = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                if room.replace(now) != now {
                    cx.defer(move |cx| page.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, (), _, _| (),
        )
        .absolute()
        .size_full()
    }
}

impl Render for CalendarPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Its details need the names and colors of the calendars.
        if !self.calendars.is_empty()
            && let Some(wanted) = cx.default_global::<Wanted>().0.take()
        {
            cx.defer_in(window, move |this, window, cx| this.open(&wanted, window, cx));
        }
        let content: AnyElement = match self.view {
            View::Month => crate::month::draw(self, cx),
            View::Week | View::Day => crate::week::draw(self, window, cx),
            View::Agenda => crate::agenda::draw(self, cx),
        };
        let (from, count) = self.moved;
        let undo = self.undo.as_ref().map(|(id, words, _)| {
            let button =
                Button::new("undo", "Undo").icon(Icon::Undo).on_click(cx.listener(|this, _, _, cx| this.undo(cx)));
            passing(*id, words.clone(), button, cx)
        });
        let narrow = nav_is_narrow(window);
        // Over the days it starts below the button that opened it.
        let panel = (!narrow || self.panel_open).then(|| crate::side::draw(self, cx));
        let panel = panel.map(|panel| if narrow { side_over(panel).into_any_element() } else { panel });
        div()
            .size_full()
            .relative()
            .flex()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .relative()
                    .gap(px(14.))
                    .pl(px(24.))
                    .pr(px(20.))
                    .pt(px(16.))
                    .pb(px(20.))
                    .child(self.header(narrow, cx))
                    .children(
                        self.not_moved.clone().or(self.trouble.clone()).map(|words| Notice::new(Tone::Caution, words)),
                    )
                    .child(
                        div()
                            .id("calendar-grid")
                            .track_focus(&self.focus)
                            .key_context(KEYS)
                            .on_action(cx.listener(|this, _: &GoToday, _, cx| this.go(this.today, cx)))
                            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.step(-1, cx)))
                            .on_action(cx.listener(|this, _: &GoOn, _, cx| this.step(1, cx)))
                            .on_action(cx.listener(|this, _: &ShowDay, _, cx| this.show(View::Day, cx)))
                            .on_action(cx.listener(|this, _: &ShowWeek, _, cx| this.show(View::Week, cx)))
                            .on_action(cx.listener(|this, _: &ShowMonth, _, cx| this.show(View::Month, cx)))
                            .on_action(cx.listener(|this, _: &ShowAgenda, _, cx| this.show(View::Agenda, cx)))
                            .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo(cx)))
                            .on_action(cx.listener(|this, _: &NewEvent, window, cx| this.new_event_now(window, cx)))
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .overflow_hidden()
                            .child(self.measure(cx))
                            .child(slide_in(("view", count), from, content))
                            .children(undo),
                    ),
            )
            .children(panel)
    }
}

fn side_over(panel: AnyElement) -> impl IntoElement {
    div()
        .absolute()
        .top(px(58.))
        .right_0()
        .bottom_0()
        .occlude()
        .child(div().h_full().child(panel).rise("panel-over", 0))
}

fn bind_keys(cx: &mut App) {
    struct Bound;
    impl Global for Bound {}
    if cx.has_global::<Bound>() {
        return;
    }
    cx.set_global(Bound);
    cx.bind_keys([
        KeyBinding::new("t", GoToday, Some(KEYS)),
        KeyBinding::new("left", GoBack, Some(KEYS)),
        KeyBinding::new("right", GoOn, Some(KEYS)),
        KeyBinding::new("d", ShowDay, Some(KEYS)),
        KeyBinding::new("w", ShowWeek, Some(KEYS)),
        KeyBinding::new("m", ShowMonth, Some(KEYS)),
        KeyBinding::new("a", ShowAgenda, Some(KEYS)),
        KeyBinding::new("n", NewEvent, Some(KEYS)),
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" }, Undo, Some(KEYS)),
    ]);
}

/// The colour of every calendar.
#[derive(Clone)]
pub struct Tints {
    calendars: HashMap<Uuid, Tint>,
    other: Tint,
}

impl Tints {
    pub fn of(&self, occurrence: &Occurrence, cx: &App) -> Tint {
        match &occurrence.color {
            Some(color) => Tint::of(color, &cx.style()),
            None => self.calendars.get(&occurrence.calendar).copied().unwrap_or(self.other),
        }
    }
}

/// When it is after it was moved so that it starts at `start`, as clocks show it here.
fn moved_when(moved: &Occurrence, start: DateTime, zone: &TimeZone) -> When {
    match &moved.when {
        When::Days { first, last } => {
            When::Days { first: start.date(), last: start.date().saturating_add(*last - *first) }
        }
        When::Times { start: before, end, time_zone, end_time_zone } => {
            let there = TimeZone::get(time_zone).unwrap_or_else(|_| zone.clone());
            let start = match zone.to_timestamp(start) {
                Ok(moment) => there.to_datetime(moment),
                Err(_) => start,
            };
            When::Times {
                start,
                end: end.saturating_add(start - *before),
                time_zone: time_zone.clone(),
                end_time_zone: end_time_zone.clone(),
            }
        }
    }
}

fn place(occurrence: &mut Occurrence, when: &When, zone: &TimeZone) {
    let moment = |clock: DateTime, there: &TimeZone, otherwise| there.to_timestamp(clock).unwrap_or(otherwise);
    let (starts_at, ends_at) = (occurrence.starts_at, occurrence.ends_at);
    (occurrence.starts_at, occurrence.ends_at) = match when {
        When::Days { first, last } => {
            let after = words::days_after(*last, 1);
            let midnight = |day: Date| day.to_datetime(jiff::civil::Time::midnight());
            (moment(midnight(*first), zone, starts_at), moment(midnight(after), zone, ends_at))
        }
        When::Times { start, end, time_zone, end_time_zone } => {
            let named = |name: &str| TimeZone::get(name).unwrap_or_else(|_| zone.clone());
            let there = named(end_time_zone.as_ref().unwrap_or(time_zone));
            (moment(*start, &named(time_zone), starts_at), moment(*end, &there, ends_at))
        }
    };
    occurrence.when = when.clone();
}
