use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, Context, Entity, FocusHandle, Global, KeyBinding, Pixels, Point, ScrollHandle,
    SharedString, Task, Window, actions, canvas, div, px,
};
use hub_app::{
    Account, Loaded, can_undo, did_not_work, failure, go_to_and, gone, keep_in, on_any_change, on_change, online,
    own_folder,
};
use hub_client::protocol::{
    Audience, Person,
    calendar::*,
    colors::{self, GRAY},
    weather::Forecast,
};
use hub_files_ui::Shelf;
use hub_ui::{
    ActiveStyle, AfterClick, Button, Icon, Menu, Notice, Picked, Picture, Segmented, Tone, Toolbar, Tools, apart,
    daylight::Days, list_folds, list_room, menu, motion::Slides, open_menu, page_width, region, screen, smooth,
    status_bar, wide, with_list,
};
use jiff::{
    ToSpan, ZonedDateTime,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use uuid::Uuid;

use crate::{
    CALENDAR, TOPICS,
    details::{self, Details},
    drag::Landing,
    editor::Editor,
    inviting, layout,
    manage::CalendarEditor,
    next,
    pull::Pull,
    quick::{Quick, QuickEvent},
    tasks::{self, done},
    ticks::Ticks,
    tint::Tint,
    words,
    world::Elsewhere,
};

actions!(calendar, [GoToday, GoBack, GoOn, ShowDay, ShowWeek, ShowMonth, ShowAgenda, ShowFamily, NewEvent]);

/// With less, the name of the month needs the room that the tools take.
const ROOM_FOR_VIEW: f32 = 460.;
/// With this much, all the views fit beside each other.
const ROOM_FOR_VIEWS: f32 = 860.;
/// News that come together are one reason to look again.
const SOON: Duration = Duration::from_millis(250);
const KEYS: &str = "Calendar";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    Day,
    Week,
    #[default]
    Month,
    Agenda,
    /// A day with a row for everyone.
    Family,
}

const VIEWS: [View; 5] = [View::Day, View::Week, View::Month, View::Agenda, View::Family];
const VIEW_NAMES: &[&str] = &["Day", "Week", "Month", "Agenda", "Family"];

/// How somebody left the calendar, only for that person: others may use the same computer. The view is still the same
/// when the app starts again.
#[derive(Clone, Default)]
struct Kept {
    user: Uuid,
    view: View,
    only: Option<Uuid>,
}

impl Global for Kept {}

impl Kept {
    fn of(user: Uuid, cx: &App) -> Self {
        let kept = cx.try_global::<Self>().filter(|kept| kept.user == user).cloned();
        kept.unwrap_or_else(|| {
            let name = Self::file(cx).and_then(|file| fs::read_to_string(file).ok());
            let view = name.and_then(|name| VIEW_NAMES.iter().position(|view| *view == name.trim()));
            Self { user, view: view.map(|index| VIEWS[index]).unwrap_or_default(), only: None }
        })
    }

    fn save(&self, cx: &App) {
        let Some(file) = Self::file(cx) else { return };
        let name = VIEWS.iter().zip(VIEW_NAMES).find(|(view, _)| **view == self.view).map(|(_, name)| *name);
        let saved = fs::create_dir_all(file.parent().expect("it is in the folder of the app"));
        if let Err(error) = saved.and_then(|()| fs::write(&file, name.unwrap_or_default())) {
            tracing::warn!(%error, "the view of the calendar could not be kept");
        }
    }

    fn file(cx: &App) -> Option<PathBuf> {
        Some(own_folder(cx)?.join("calendar-view"))
    }
}

/// What dialogs take along from the page, because they outlive the moment they were opened in.
#[derive(Clone)]
pub struct Known {
    pub calendars: Arc<Vec<Calendar>>,
    pub people: Arc<Vec<Person>>,
    pub today: Date,
    pub zone: TimeZone,
}

impl Known {
    pub fn person(&self, person: Uuid) -> Option<Person> {
        self.people.iter().find(|known| known.id == person).cloned()
    }

    pub fn calendar(&self, id: Uuid) -> Option<&Calendar> {
        self.calendars.iter().find(|calendar| calendar.id == id)
    }

    /// Whether people can change what is in it.
    pub fn is_editable(&self, occurrence: &Occurrence) -> bool {
        occurrence.event.is_some() && self.calendar(occurrence.calendar).is_some_and(|c| c.details.content.can_change())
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
    pub calendars: Arc<Vec<Calendar>>,
    pub people: Arc<Vec<Person>>,
    pub occurrences: Arc<Vec<Occurrence>>,
    /// The calendars that are switched on.
    ticks: Entity<Ticks>,
    ticked: HashSet<Uuid>,
    /// Shows a single calendar, usually one that combines others.
    pub only: Option<Uuid>,
    /// The month the small calendar shows.
    pub small: Date,
    pub hours: ScrollHandle,
    pub sky: Days,
    /// The weather at home, hour by hour.
    pub forecast: Loaded<Option<Forecast>>,
    pub shelf: Shelf,
    /// The places elsewhere whose hours are next to those here.
    pub elsewhere: Vec<Elsewhere>,
    /// How much room there is for the days.
    pub room: Cell<(f32, f32)>,
    /// How much of the height of the window was not for the days when they were last drawn.
    around: Rc<Cell<f32>>,
    /// What somebody is drawing over the hours.
    pub pull: Option<Pull>,
    pub landing: Option<Landing>,
    /// An event that somebody let go of a moment ago, and where if it wasn't drawn there already. Only the next frame
    /// needs it.
    pub dropped: Cell<Option<(Occurrence, Option<Point<Pixels>>)>>,
    /// Where the button of the mouse went down on an event.
    pub pressed: Rc<Cell<Point<Pixels>>>,
    /// The last change that can be taken back: its name, what it was, and when it stops being shown.
    /// Whether the calendars are next to the days, once somebody has said so. Otherwise it depends on the room.
    panel: Option<bool>,
    wanted: Option<Wanted>,
    pub quick: Entity<Quick>,
    focus: FocusHandle,
    loaded: bool,
    trouble: Option<SharedString>,
    /// Why a calendar is not complete, such as one that comes from the internet.
    pub problems: HashMap<Uuid, SharedString>,
    /// Why an event did not go where it was dragged.
    pub not_moved: Option<SharedString>,
    /// Goes up with every request, so that a late answer never replaces a newer one.
    pub asked: u64,
    /// Where the view came from last, and how many times it moved.
    moved: (f32, usize),
    /// Waits a moment, because news come in groups.
    _clock: Task<()>,
}

/// Something to show as soon as the page knows its calendars.
enum Wanted {
    Occurrence(Box<Occurrence>),
    New,
    /// The form for something new, with this in it already.
    Edit(Box<EventDetails>),
}

/// Lets people take a change back that they just made.
pub fn undoable(undo: Uuid, cx: &mut App) {
    can_undo(move |session| async move { session.undo_event_change(undo).await }, cx);
}

/// Deletes an event, or some occurrences of one that repeats. That can be undone. `done` hears about it before somebody is
/// asked whether its guests should.
pub fn delete(
    occurrence: &Occurrence,
    scope: Scope,
    done: impl FnOnce(Result<(), SharedString>, &mut App) + 'static,
    cx: &mut App,
) {
    let Some(id) = occurrence.event else { return };
    let undo = Uuid::now_v7();
    let delete = DeleteEvent { scope, original: occurrence.original, undo: Some(undo) };
    let (title, guests, day) = (occurrence.title.clone(), occurrence.guests.clone(), occurrence.when.start().date());
    let session = Account::session(cx);
    let has_guests = !guests.is_empty();
    let call = online(cx, async move {
        // Once it is gone, nobody can tell what it was a part of.
        let series = if has_guests { session.event(id).await?.series.map(|part| part.event) } else { None };
        session.delete_event(id, &delete).await?;
        Ok::<_, hub_client::Error>(series.into_iter().chain([id]).collect())
    });
    cx.spawn(async move |cx| {
        let answer = call.await;
        cx.update(|cx| match answer {
            Ok(events) => {
                let words = format!("Deleted {title}");
                gone(words, move |session| async move { session.undo_event_change(undo).await }, cx);
                done(Ok(()), cx);
                inviting::ask(events, title, &guests, day, cx);
            }
            Err(error) => {
                let why = failure(&error, cx);
                done(Err(why), cx);
            }
        });
    })
    .detach();
}

/// Shows an occurrence, from anywhere in the app.
pub fn show(occurrence: Occurrence, cx: &mut App) {
    let day = occurrence.when.start().date();
    show_wanted(day, Wanted::Occurrence(Box::new(occurrence)), cx);
}

/// Opens the form for a new event, with this in it already.
pub fn fill_in(details: EventDetails, cx: &mut App) {
    show_wanted(details.when.start().date(), Wanted::Edit(Box::new(details)), cx);
}

/// Opens the form for a new event that a group sees. If the group has no calendar yet, it gets one with its name.
pub fn new_event_for(audience: Audience, name: String, cx: &mut App) {
    let session = Account::session(cx);
    let found = online(cx, async move {
        let all = session.calendars().await?;
        let is_theirs = |calendar: &&Calendar| calendar.audience == audience && calendar.details.content.can_change();
        if let Some(calendar) = all.iter().find(is_theirs) {
            return Ok(calendar.id);
        }
        let details = CalendarDetails {
            name,
            description: String::new(),
            color: colors::free(all.iter().map(|calendar| calendar.details.color.as_str())).into(),
            icon: None,
            people: Vec::new(),
            content: CalendarContent::Events,
        };
        Ok::<_, hub_client::Error>(session.add_calendar(&NewCalendar { audience, details }).await?.id)
    });
    cx.spawn(async move |cx| {
        let found = found.await;
        cx.update(|cx| match found {
            Ok(calendar) => {
                let now = ZonedDateTime::now();
                let start = now.date().at((now.hour() + 1).min(23), 0, 0, 0);
                let end = start.saturating_add(1.hour());
                let when = When::Times { start, end, time_zone: hub_client::time_zone(), end_time_zone: None };
                fill_in(crate::editor::empty(calendar, when), cx);
            }
            Err(error) => did_not_work("Couldn't add an event.", &error, cx),
        });
    })
    .detach();
}

/// Goes to a day in the calendar.
pub fn show_day(day: Date, cx: &mut App) {
    go_to_and(CALENDAR.id, move |window, cx| CalendarPage::of(window, cx).update(cx, |page, cx| page.go(day, cx)), cx);
}

/// Goes to a day of everyone at home, with a row for each of them.
pub fn show_family(day: Date, cx: &mut App) {
    go_to_and(CALENDAR.id, move |window, cx| enter_family(day, window, cx), cx);
}

pub(crate) fn enter_family(day: Date, window: &mut Window, cx: &mut App) {
    CalendarPage::of(window, cx).update(cx, |page, cx| {
        page.go(day, cx);
        page.show(View::Family, cx);
    });
}

fn show_wanted(day: Date, wanted: Wanted, cx: &mut App) {
    let show = move |window: &mut Window, cx: &mut App| {
        CalendarPage::of(window, cx).update(cx, |page, cx| {
            page.wanted = Some(wanted);
            page.go(day, cx);
        });
    };
    go_to_and(CALENDAR.id, show, cx);
}

impl CalendarPage {
    /// The page in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_keys(cx);
        let user = cx.global::<Account>().me.user_id;
        let kept = Kept::of(user, cx);
        let now = ZonedDateTime::now();
        let quick = cx.new(|cx| Quick::new(window, cx));
        cx.subscribe_in(&quick, window, |this, _, event, window, cx| match event {
            QuickEvent::Added(event) => this.go(event.details.when.start().date(), cx),
            QuickEvent::Planned { day, .. } => this.go(*day, cx),
            QuickEvent::Edit(details) => this.edit_new(*details.clone(), window, cx),
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        // Somewhere in the morning, or a bit above the current time.
        let hours = ScrollHandle::new();
        let first_hour = if now.hour() < 13 { 7.25 } else { f32::from(now.hour()) - 5. };
        hours.set_offset(gpui_kit::point(px(0.), px(-first_hour * crate::week::hour_high())));

        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(30)).await;
                if this.update(cx, |this: &mut Self, cx| this.tick(cx)).is_err() {
                    return;
                }
            }
        });
        let day = now.date();
        let ticks = Ticks::of(cx);
        cx.observe(&ticks, |this: &mut Self, _, cx| {
            this.look_at_ticks(cx);
            cx.notify();
        })
        .detach();
        let mut page = Self {
            view: kept.view,
            day,
            today: now.date(),
            now: now.datetime(),
            zone: now.time_zone().clone(),
            calendars: Arc::default(),
            people: Arc::default(),
            occurrences: Arc::default(),
            ticks,
            ticked: HashSet::new(),
            only: kept.only,
            small: day.first_of_month(),
            hours,
            sky: Days::default(),
            forecast: Loaded::Loading,
            shelf: Shelf::new(cx),
            elsewhere: Vec::new(),
            room: Cell::default(),
            around: Rc::new(Cell::new(100.)),
            pull: None,
            landing: None,
            dropped: Cell::default(),
            pressed: Rc::default(),
            panel: None,
            wanted: None,
            quick,
            focus,
            loaded: false,
            trouble: None,
            problems: HashMap::new(),
            not_moved: None,
            asked: 0,
            moved: (0., 0),
            _clock: clock,
        };
        page.load_calendars(cx);
        page.load(cx);
        page.load_elsewhere(cx);
        Loaded::follow(
            cx,
            &["weather", "places"],
            |this: &mut Self| &mut this.forecast,
            |session| async move { session.forecast(None).await },
        );
        on_change(cx, &["world_places"], |this, cx| this.load_elsewhere(cx));
        on_change(cx, TOPICS, |this, cx| {
            this.load(cx);
            this.load_calendars(cx);
        });
        // What the AI made can show anything, so nobody knows which news matter to it.
        on_any_change(cx, |this, cx| {
            if !this.shows_what_ai_made() {
                return Task::ready(());
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SOON).await;
                let _ = this.update(cx, |this, cx| this.load(cx));
            })
        });
        page
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let now = ZonedDateTime::now();
        self.now = now.datetime();
        self.today = now.date();
        if self.shows_what_ai_made() {
            self.load(cx);
        }
        cx.notify();
    }

    fn shows_what_ai_made(&self) -> bool {
        tasks::shows_what_ai_made(&self.calendars)
    }

    /// The first day that is shown, and the first one that is not.
    pub fn range(&self) -> (Date, Date) {
        match self.view {
            View::Day | View::Family => (self.day, words::days_after(self.day, 1)),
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
                        this.calendars = Arc::new(calendars);
                        this.look_at_ticks(cx);
                        this.people = Arc::new(people.into_iter().map(|person| person.person).collect());
                        if this.only.is_some_and(|only| this.calendar(only).is_none()) {
                            this.only = None;
                        }
                        let (calendars, people) = (this.calendars.clone(), this.people.clone());
                        this.quick.update(cx, |quick, cx| quick.set_known(calendars, people, cx));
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
                        this.occurrences = Arc::new(agenda.occurrences);
                        this.trouble = None;
                        let problems = agenda.problems.into_iter();
                        this.problems = problems.map(|it| (it.calendar, it.reason.into())).collect();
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

    fn look_at_ticks(&mut self, cx: &App) {
        let ticks = self.ticks.read(cx);
        self.ticked = self.calendars.iter().filter(|it| ticks.is_on(it)).map(|it| it.id).collect();
    }

    /// Switches a calendar on or off. Picking among all calendars ends looking at a single one.
    pub fn tick_calendar(&mut self, calendar: Uuid, cx: &mut Context<Self>) {
        self.only = None;
        let on = !self.ticked.contains(&calendar);
        self.ticks.update(cx, |ticks, cx| ticks.set(calendar, on, cx));
    }

    /// The calendars whose events are shown.
    pub fn shown(&self) -> HashSet<Uuid> {
        let Some(only) = self.only else {
            return self.ticked.clone();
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

    /// Every event and everything to do that is on and not switched off.
    pub fn visible(&self) -> Vec<Occurrence> {
        let shown = self.shown();
        let is_visible = |o: &&Occurrence| o.look.is_happening() && shown.contains(&o.calendar);
        self.occurrences.iter().filter(is_visible).cloned().collect()
    }

    /// What belongs next to a date and not among the events, such as the weather. There is not
    /// always room for all of them, so flag days come first, and then what is there on every day.
    pub fn marks(&self, day: Date) -> Vec<Occurrence> {
        let shown = self.shown();
        let is_there = |o: &&Occurrence| {
            let (first, last) = layout::days(o, &self.zone);
            o.look == Look::Mark && first <= day && day <= last && shown.contains(&o.calendar)
        };
        let mut marks: Vec<_> = self.occurrences.iter().filter(is_there).cloned().collect();
        let place = |id| self.calendars.iter().position(|calendar| calendar.id == id);
        let goes_on =
            |id| self.calendar(id).is_some_and(|it| matches!(it.details.content, CalendarContent::Provided { .. }));
        marks.sort_by_key(|mark| (goes_on(mark.calendar), place(mark.calendar)));
        marks
    }

    /// The colour of every calendar.
    pub fn tints(&self, cx: &App) -> Tints {
        let style = cx.style();
        let of = |calendar: &Calendar| (calendar.id, Tint::of(&calendar.details.color, &style));
        Tints { calendars: self.calendars.iter().map(of).collect(), other: Tint::of(GRAY, &style) }
    }

    /// The icon of an event or of its calendar, in this size, if one of them has any.
    pub fn icon(&self, occurrence: &Occurrence, size: f32) -> Option<Picture> {
        let of_calendar = || self.calendar(occurrence.calendar)?.details.icon.as_ref();
        occurrence.icon.as_ref().or_else(of_calendar).map(|icon| Picture::new(icon).size(px(size)))
    }

    pub fn is_editable(&self, occurrence: &Occurrence) -> bool {
        self.known().is_editable(occurrence)
    }

    /// Changes what is drawn before the hub has answered.
    pub fn change_shown(&mut self, occurrence: &Occurrence, change: impl FnOnce(&mut Occurrence)) {
        let mut occurrences = (*self.occurrences).clone();
        if let Some(found) = occurrences.iter_mut().find(|known| *known == occurrence) {
            change(found);
        }
        self.occurrences = Arc::new(occurrences);
    }

    pub fn keep(&self, cx: &mut Context<Self>) {
        let user = cx.global::<Account>().me.user_id;
        let kept = Kept { user, view: self.view, only: self.only };
        kept.save(cx);
        cx.set_global(kept);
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
            View::Day | View::Family => words::days_after(self.day, by),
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
        let takes_events = |calendar: &&Calendar| calendar.details.content.can_change();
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

    /// Opens an empty event for somebody, or for everyone.
    pub fn new_event_with(&mut self, person: Option<Uuid>, at: DateTime, window: &mut Window, cx: &mut Context<Self>) {
        let Some(calendar) = self.default_calendar() else { return };
        let end = at.saturating_add(1.hour());
        let when = When::Times { start: at, end, time_zone: hub_client::time_zone(), end_time_zone: None };
        let mut details = crate::editor::empty(calendar, when);
        details.people = person.map(|person| Participant { person, reply: Reply::Waiting }).into_iter().collect();
        self.edit_new(details, window, cx);
    }

    /// Opens an empty event for the time that was drawn.
    pub fn new_event_until(&mut self, start: DateTime, end: DateTime, window: &mut Window, cx: &mut Context<Self>) {
        let Some(calendar) = self.default_calendar() else { return };
        let when = When::Times { start, end, time_zone: hub_client::time_zone(), end_time_zone: None };
        self.edit_new(crate::editor::empty(calendar, when), window, cx);
    }

    pub fn add_calendar(&self, window: &mut Window, cx: &mut Context<Self>) {
        CalendarEditor::open(None, self.known(), window, cx);
    }

    /// Opens the form for a calendar that somebody has the link of.
    pub fn follow(&self, link: String, window: &mut Window, cx: &mut Context<Self>) {
        CalendarEditor::open_with_link(link, self.known(), window, cx);
    }

    /// Opens an empty event as soon as that is possible.
    pub fn new_event_soon(&mut self, cx: &mut Context<Self>) {
        self.wanted = Some(Wanted::New);
        cx.notify();
    }

    fn new_event_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hour = if self.day == self.today { (self.now.hour() + 1).min(23) } else { 9 };
        self.new_event(self.day.at(hour, 0, 0, 0), false, window, cx);
    }

    fn edit_new(&mut self, details: EventDetails, window: &mut Window, cx: &mut Context<Self>) {
        Editor::open(details, None, self.known(), window, cx);
    }

    pub fn open(&mut self, occurrence: &Occurrence, window: &mut Window, cx: &mut Context<Self>) {
        Details::open(occurrence.clone(), self.is_editable(occurrence), self.known(), window, cx);
    }

    /// What can be done with an event without opening it.
    pub fn event_menu(&self, occurrence: &Occurrence, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        enum Do {
            Tick,
            Open,
            ShowDay,
            Delete,
        }
        let mut options = vec![];
        if let Some(done) = done(occurrence).filter(|_| occurrence.check.is_some()) {
            let words = if done { "Mark as not done" } else { "Mark as done" };
            options.push((Do::Tick, Picked::from(words).icon(Icon::Check)));
        }
        options.push((Do::Open, Picked::from("Open").icon(Icon::Calendar)));
        if !matches!(self.view, View::Day | View::Family) {
            options.push((Do::ShowDay, Picked::from("Go to this day").icon(Icon::Clock)));
        }
        if self.is_editable(occurrence) {
            options.push((Do::Delete, Picked::from("Delete").icon(Icon::Delete).divided()));
        }
        let (does, options): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let (this, occurrence) = (cx.weak_entity(), occurrence.clone());
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match does[index] {
                Do::Tick => this.tick_off(&occurrence, cx),
                Do::Open => this.open(&occurrence, window, cx),
                Do::ShowDay => this.open_day(this.zone.to_datetime(occurrence.starts_at).date(), cx),
                Do::Delete if occurrence.original.is_some() => {
                    Details::open_to_delete(occurrence.clone(), this.known(), window, cx);
                }
                Do::Delete => this.delete(&occurrence, cx),
            });
        };
        open_menu(at, options, pick, window, cx);
    }

    /// What can be done with an empty day or hour.
    pub fn empty_menu(
        &self,
        time: DateTime,
        whole_day: bool,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = vec![Picked::from("New event").icon(Icon::Add), Picked::from("Go to this day").icon(Icon::Clock)];
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match index {
                0 => this.new_event(time, whole_day, window, cx),
                _ => this.open_day(time.date(), cx),
            });
        };
        open_menu(at, options, pick, window, cx);
    }

    fn delete(&mut self, occurrence: &Occurrence, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let done = move |answer: Result<(), SharedString>, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.not_moved = answer.err();
                cx.notify();
            });
        };
        delete(occurrence, Scope::All, done, cx);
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
        if moved.to_move.is_some() {
            self.move_task(moved, when, cx);
        } else if moved.original.is_some() {
            details::ask_which_to_move(moved.clone(), when, cx.weak_entity(), window, cx);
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
        self.occurrences = Arc::new(occurrences);
        self.asked += 1;

        let undo = Uuid::now_v7();
        let (day, original) = (when.start().date(), moved.original);
        let session = Account::session(cx);
        let call = online(cx, async move {
            let event = session.event(id).await?;
            let details = EventDetails { when, ..event.details };
            let edit = EditEvent { version: event.version, scope, original, undo: Some(undo), details };
            session.change_event(id, &edit).await
        });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(saved) => {
                        undoable(undo, cx);
                        // What became of a part of a series is an event of its own.
                        let mut events = vec![id, saved.id];
                        events.dedup();
                        inviting::ask(events, moved.title, &moved.guests, day, cx);
                    }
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

    pub fn focus_days(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    /// What dialogs need to know.
    pub fn known(&self) -> Known {
        Known {
            calendars: self.calendars.clone(),
            people: self.people.clone(),
            today: self.today,
            zone: self.zone.clone(),
        }
    }

    fn heading(&self) -> (String, String) {
        match self.view {
            View::Day | View::Family => (self.day.strftime("%-d %B").to_string(), self.day.strftime("%A").to_string()),
            View::Month => (self.day.strftime("%B").to_string(), self.day.strftime("%Y").to_string()),
            View::Week => {
                let (from, to) = self.range();
                words::span(from, words::days_after(to, -1))
            }
            View::Agenda => ("Upcoming".into(), String::new()),
        }
    }

    fn toolbar(&self, shows_panel: bool, folds: bool, room: Pixels, cx: &mut Context<Self>) -> Toolbar {
        let (mut heading, detail) = self.heading();
        if folds && self.view != View::Agenda {
            // There is only room for a short name of the month, and which day it is stands below it.
            heading = self.day.strftime("%b").to_string();
        }
        let view = VIEWS.iter().position(|view| *view == self.view).unwrap_or_default();
        let pick = cx.listener(|this, index: &usize, _, cx| this.show(VIEWS[*index], cx));
        let arrow = |id, icon, name, by| {
            Button::icon_only(id, icon, name).on_click(cx.listener(move |this, _, _, cx| this.step(by, cx)))
        };
        let panel = Button::icon_only("panel", Icon::Panel, if shows_panel { "Hide calendars" } else { "Calendars" })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.panel = Some(!shows_panel);
                cx.notify();
            }));
        let mut toolbar = Toolbar::new(heading);
        if !folds {
            toolbar = toolbar.goes_on(detail.trim().to_owned()).lead(div().ml(px(-8.)).occlude().child(panel));
        }
        let today = Button::new("today", "Today").on_click(cx.listener(|this, _, _, cx| this.go(this.today, cx)));
        let steps = Tools::new().tool(arrow("back", Icon::ChevronLeft, "Previous", -1));
        let steps = if folds { steps } else { steps.tool(today) };
        let steps = steps.tool(arrow("on", Icon::ChevronRight, "Next", 1));
        // Otherwise it is on the panel.
        if !shows_panel && room > px(960.) {
            let width = (room - px(820.)).clamp(px(170.), px(320.));
            toolbar = toolbar.right(div().w(width).pr(px(4.)).child(self.quick.clone()));
        }
        let views = Segmented::new("view", VIEW_NAMES, view, move |index, window, cx| pick(&index, window, cx));
        let new = cx.listener(|this, _, window, cx| this.new_event_now(window, cx));
        let new = Button::icon_only("new", Icon::Add, "New event").primary().on_click(new);
        toolbar = match folds {
            true if room < px(ROOM_FOR_VIEW) => toolbar.right(steps).right(self.view_menu(view, true, cx)),
            _ if folds || room < px(ROOM_FOR_VIEWS) => {
                toolbar.right(self.view_menu(view, false, cx)).right(steps).right(new)
            }
            _ => toolbar.middle(views).right(steps).right(new),
        };
        if shows_panel { toolbar.inner() } else { toolbar }
    }

    /// The same as a menu, where there is no room for all of it. `is_all` has everything else in it as well.
    fn view_menu(&self, view: usize, is_all: bool, cx: &mut Context<Self>) -> Menu {
        let mut options: Vec<Picked> = VIEW_NAMES.iter().map(|name| Picked::from(*name)).collect();
        options[view] = options[view].clone().chosen(true);
        options.push(Picked::from("Go to today").icon(Icon::Calendar).divided());
        let trigger = match is_all {
            true => {
                options.push(Picked::from("New event").icon(Icon::Add));
                Button::icon_only("view-button", Icon::More, "More")
            }
            false => Button::new("view-button", VIEW_NAMES[view]),
        };
        let this = cx.weak_entity();
        menu("view-menu", trigger, Anchor::TopRight, options, move |index, window, cx| {
            let _ = this.update(cx, |this, cx| match VIEWS.get(index) {
                Some(view) => this.show(*view, cx),
                None if index == VIEWS.len() => this.go(this.today, cx),
                None => this.new_event_now(window, cx),
            });
        })
    }

    /// What is next, and how much there is.
    fn status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let next = self.next_up(cx).map(|(color, words)| {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(7.))
                .child(div().flex_none().size(px(7.)).rounded_full().bg(color))
                .child(div().min_w_0().truncate().child(words))
        });
        let (from, to) = self.range();
        let is_in = |occurrence: &Occurrence| {
            let (first, last) = layout::days(occurrence, &self.zone);
            last >= from && first < to
        };
        let count = match self.visible().iter().filter(|o| o.look.is_event() && is_in(o)).count() {
            // Nobody knows yet.
            0 if !self.loaded => String::new(),
            0 => "No events".to_owned(),
            1 => "1 event".to_owned(),
            count => format!("{count} events"),
        };
        status_bar(cx).children(next).child(div().flex_1()).child(div().flex_none().child(count))
    }

    /// What is on now or comes next, in a few words, and the colour that goes with it.
    fn next_up(&self, cx: &App) -> Option<(gpui_kit::Hsla, String)> {
        let now = self.zone.to_timestamp(self.now).ok()?;
        let mut visible = self.visible();
        visible.retain(|occurrence| occurrence.look.is_event());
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

    fn days(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.view {
            View::Month => crate::month::draw(self, window, cx),
            View::Week | View::Day => crate::week::draw(self, window, cx),
            View::Agenda => crate::agenda::draw(self, window, cx),
            View::Family => crate::family::draw(self, window, cx),
        }
    }

    /// Notices how much is above and below the days. If that changed, they are drawn once more to fit.
    fn measure(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (around, page) = (self.around.clone(), cx.entity());
        canvas(
            move |bounds: Bounds<Pixels>, window, cx| {
                let now = f32::from(window.viewport_size().height - bounds.size.height);
                if (around.replace(now) - now).abs() > 0.1 {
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
        if !self.calendars.is_empty() && self.loaded {
            match self.wanted.take() {
                Some(Wanted::Occurrence(wanted)) => {
                    cx.defer_in(window, move |this, window, cx| this.open(&wanted, window, cx));
                }
                // It is in a calendar that somebody has only just made.
                Some(Wanted::Edit(details)) if self.calendars.iter().all(|one| one.id != details.calendar) => {
                    self.wanted = Some(Wanted::Edit(details));
                }
                Some(Wanted::New) => cx.defer_in(window, |this, window, cx| this.new_event_now(window, cx)),
                Some(Wanted::Edit(details)) => {
                    cx.defer_in(window, move |this, window, cx| this.edit_new(*details, window, cx));
                }
                None => {}
            }
        }
        let room = page_width(window, cx);
        let folds = list_folds(window, cx);
        let shows_panel = folds || self.panel.unwrap_or(room > wide(820.));
        let taken = if shows_panel { list_room(crate::side::NAME, crate::side::WIDTH, window, cx) } else { 0. };
        let room = room - px(taken);
        // The days are laid out for the room there is now. What was measured last would be one frame behind while someone
        // makes the window or the list beside them wider.
        self.room.set((f32::from(room), f32::from(window.viewport_size().height) - self.around.get()));
        let content = apart("days", (), window, cx, |this, (), window, cx| this.days(window, cx));
        let (from, count) = self.moved;
        let panel = shows_panel.then(|| crate::side::draw(window, cx));
        let toolbar = apart("toolbar", (shows_panel, folds, room), window, cx, |this, given, _, cx| {
            let (shows_panel, folds, room) = *given;
            this.toolbar(shows_panel, folds, room, cx).into_any_element()
        });
        let trouble = self.not_moved.clone().or(self.trouble.clone());
        let trouble = trouble.map(|words| div().px(px(12.)).py(px(8.)).child(Notice::new(Tone::Caution, words)));
        let body = div()
            .flex()
            .flex_col()
            .size_full()
            .child(smooth("trouble").children(trouble))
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
                    .on_action(cx.listener(|this, _: &ShowFamily, _, cx| this.show(View::Family, cx)))
                    .on_action(cx.listener(|this, _: &NewEvent, window, cx| this.new_event_now(window, cx)))
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    .child(self.measure(cx))
                    .child(div().size_full().child(content).slides(("view", count), from)),
            )
            .child(self.status(cx));
        let screen = screen(toolbar, body, cx);
        match panel {
            Some(panel) => with_list(panel, screen, AfterClick::Stays, window, cx),
            None => screen,
        }
    }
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
        KeyBinding::new("f", ShowFamily, Some(KEYS)),
        KeyBinding::new("n", NewEvent, Some(KEYS)),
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

pub fn place(occurrence: &mut Occurrence, when: &When, zone: &TimeZone) {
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
