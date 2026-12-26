use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState, DateTime as Picked};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, Focusable, Role, SharedString, Window, div, px};
use hub_app::{Account, AddWho, Circles, SavedPicked, SavedPlaces, WhoPicked, failure, online, seen_by, who};
use hub_client::protocol::{Audience, calendar::*};
use hub_repeat_ui::{RepeatChoice, RepeatEvent};
use hub_ui::{
    ActiveStyle, Asked, Button, Choice, DateField, Field, Icon, IconChoice, Kind, LongField, Notice, StyledText, Tone,
    close_dialog, date_state, dialog_buttons, dialog_content, high, open_beside, smooth, switch,
};
use jiff::{
    ToSpan, ZonedDateTime,
    civil::{Date, DateTime},
};
use uuid::Uuid;

use crate::{
    details::{Details, which},
    guests,
    inviting::{self, Inviting, Shape},
    open::find_first,
    page::{Known, undoable},
    tint::Tint,
};

/// An event with nothing but a time.
pub fn empty(calendar: Uuid, when: When) -> EventDetails {
    let reminders = if matches!(when, When::Times { .. }) { vec![30] } else { vec![] };
    EventDetails {
        calendar,
        title: String::new(),
        when,
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders,
        people: vec![],
        guests: Some(vec![]),
        about: vec![],
        meeting: None,
    }
}

/// The form for an event, new or not.
pub struct Editor {
    known: Known,
    /// The event that is being edited, and which of its occurrences.
    existing: Option<(Event, Option<DateTime>)>,
    details: EventDetails,
    title: Entity<InputState>,
    icon: Entity<IconChoice>,
    location: Entity<InputState>,
    /// The places from the map, to pick one by its name.
    places: Entity<SavedPlaces>,
    notes: Entity<TextareaState>,
    whole_days: bool,
    days: [Entity<DatePickerState>; 2],
    times: [Entity<DatePickerState>; 2],
    /// How long it lasts, to move the end along with the start.
    lasts: [jiff::Span; 2],
    repeat: Entity<RepeatChoice>,
    add_who: Entity<AddWho>,
    has_meeting: bool,
    inviting: Entity<Inviting>,
    /// Saving a change to an event that repeats, which can be for some of its occurrences.
    asks_which: bool,
    saving: bool,
    trouble: Option<SharedString>,
}

const REMINDERS: [(&str, Option<i32>); 7] = [
    ("No reminder", None),
    ("When it starts", Some(0)),
    ("10 minutes before", Some(10)),
    ("30 minutes before", Some(30)),
    ("1 hour before", Some(60)),
    ("1 day before", Some(24 * 60)),
    ("1 week before", Some(7 * 24 * 60)),
];
/// Whole days start at midnight.
const DAY_REMINDERS: [(&str, Option<i32>); 5] = [
    ("No reminder", None),
    ("On the day at 9:00", Some(-9 * 60)),
    ("The day before at 9:00", Some(15 * 60)),
    ("The day before at 18:00", Some(6 * 60)),
    ("1 week before", Some(7 * 24 * 60 - 9 * 60)),
];

/// What a calendar is called where those of the home, of a group and of one person are in the same list. They can have the
/// same name, such as To-do.
pub fn name_in_list(calendar: &Calendar, cx: &App) -> String {
    match calendar.audience {
        Audience::Home => calendar.details.name.clone(),
        Audience::Private => format!("{} (private)", calendar.details.name),
        space => {
            let (name, group) = (&calendar.details.name, seen_by(space, cx));
            // The first calendar of a group is called what the group is called.
            if *name == *group { name.clone() } else { format!("{name} ({group})") }
        }
    }
}

/// A calendar in a list to choose from, with whoever else can see it.
pub fn as_option(calendar: &Calendar, cx: &App) -> hub_ui::Picked {
    hub_ui::Picked::from(name_in_list(calendar, cx)).color(Tint::of(&calendar.details.color, &cx.style()).plain)
}

/// Such as `30 minutes before`. Other calendar programs know more kinds than the form has.
pub fn reminder(minutes: i32, whole_days: bool) -> String {
    let known: &[(&str, Option<i32>)] = if whole_days { &DAY_REMINDERS } else { &REMINDERS };
    if let Some((name, _)) = known.iter().find(|(_, known)| *known == Some(minutes)) {
        return (*name).into();
    }
    let side = if minutes < 0 { "after it starts" } else { "before" };
    let (count, unit) = match minutes.abs() {
        minutes if minutes % (24 * 60) == 0 => (minutes / (24 * 60), "day"),
        minutes if minutes % 60 == 0 => (minutes / 60, "hour"),
        minutes => (minutes, "minute"),
    };
    format!("{count} {unit}{} {side}", if count == 1 { "" } else { "s" })
}

impl Editor {
    pub fn open(
        details: EventDetails,
        existing: Option<(Event, Option<DateTime>)>,
        known: Known,
        window: &mut Window,
        cx: &mut App,
    ) {
        let heading = if existing.is_some() { "Edit event" } else { "New event" };
        let make = |window: &mut Window, cx: &mut App| {
            let view = cx.new(|cx| Self::new(details, existing, known, window, cx));
            let focus = view.read(cx).title.focus_handle(cx);
            Asked::focused(view, focus)
        };
        open_beside(heading, px(540.), make, window, cx);
    }

    fn new(
        details: EventDetails,
        existing: Option<(Event, Option<DateTime>)>,
        known: Known,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title =
            cx.new(|cx| InputState::new(window, cx).placeholder("Add title").default_value(details.title.clone()));
        let location = cx
            .new(|cx| InputState::new(window, cx).placeholder("Add location").default_value(details.location.clone()));
        let places = cx.new(|cx| SavedPlaces::below(&location, window, cx).floating());
        cx.subscribe_in(&places, window, |this, _, SavedPicked(saved), window, cx| {
            // The map finds it again by this name.
            this.location.update(cx, |location, cx| location.set_value(saved.place.name.clone(), window, cx));
        })
        .detach();
        let notes =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("Add notes").default_value(details.notes.clone()));

        let whole_days = matches!(details.when, When::Days { .. });
        let (from, to) = match &details.when {
            When::Days { first, last } => {
                let hour = ZonedDateTime::now().hour().clamp(7, 20) + 1;
                (first.at(hour, 0, 0, 0), last.at(hour, 0, 0, 0).saturating_add(1.hour()))
            }
            When::Times { start, end, .. } => (*start, *end),
        };
        let mut state = |at: DateTime, with_time| {
            let state = date_state(with_time, window, cx);
            state.update(cx, |state, cx| state.set_date_time(at, window, cx));
            state
        };
        let days = [state(from, false), state(to, false)];
        let times = [state(from, true), state(to, true)];
        for (index, state) in days.iter().chain(&times).enumerate() {
            cx.subscribe_in(state, window, move |this, _, event: &DatePickerEvent, window, cx| {
                let DatePickerEvent::Change(at) = event;
                this.keep_length(index / 2, index % 2 == 0, *at, window, cx);
            })
            .detach();
        }
        let repeat = cx.new(|cx| RepeatChoice::new(details.repeat.clone(), details.when.clone(), window, cx));
        cx.subscribe_in(&repeat, window, |this, _, event: &RepeatEvent, window, cx| match event {
            RepeatEvent::Changed => this.follow_guests(cx),
            RepeatEvent::StartsOn(day) => this.start_on(*day, window, cx),
            // Some feasts last longer than a day.
            RepeatEvent::Special(day) => {
                this.whole_days |= day.days > 1;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&title, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            _ => {
                this.name_icon(cx);
                cx.notify();
            }
        })
        .detach();

        let editor = cx.weak_entity();
        let there = move |cx: &App| editor.upgrade().map(|editor| editor.read(cx).invited()).unwrap_or_default();
        let button = || Button::new("add-person", "Add a person").icon(Icon::Add).kind(Kind::Subtle);
        let add_who = cx.new(|cx| AddWho::new(button, Anchor::BottomCenter, there, window, cx));
        cx.subscribe(&add_who, |this, _, WhoPicked(known), cx| {
            match known.contact {
                Some(audience) => {
                    let guest = Guest::new(known.id, known.name.to_string(), audience);
                    this.details.guests.get_or_insert_default().push(guest);
                }
                None => this.details.people.push(Participant { person: known.id, reply: Reply::Waiting }),
            }
            this.follow_guests(cx);
            cx.notify();
        })
        .detach();

        let event = existing.as_ref().map(|(event, _)| event.id);
        let guests = details.guests.clone().unwrap_or_default();
        let inviting = cx.new(|cx| Inviting::new(event, &guests, window, cx));
        // The button at the end says whether emails go out.
        cx.observe(&inviting, |_, _, cx| cx.notify()).detach();
        cx.observe(&title, |this, _, cx| this.follow_guests(cx)).detach();
        cx.observe(&location, |this, _, cx| this.follow_guests(cx)).detach();
        cx.observe(&notes, |this, _, cx| this.follow_guests(cx)).detach();

        let is_new = existing.is_none();
        let icon = cx.new(|cx| {
            let choice = IconChoice::new(details.icon.as_deref(), window, cx);
            // One that came from a sentence was already chosen there.
            if is_new && details.title.is_empty() { choice.takes_guess() } else { choice }
        });
        let editor = Self {
            known,
            existing,
            has_meeting: details.meeting.is_some(),
            details,
            title,
            icon,
            location,
            places,
            notes,
            whole_days,
            lasts: [to.date() - from.date(), to - from],
            days,
            times,
            repeat,
            add_who,
            inviting,
            asks_which: false,
            saving: false,
            trouble: None,
        };
        editor.name_icon(cx);
        editor.follow_guests(cx);
        editor
    }

    /// The icon follows the name and the calendar.
    fn name_icon(&self, cx: &mut Context<Self>) {
        let name = self.title.read(cx).value();
        let people: Vec<&str> = self.known.people.iter().map(|person| person.name.as_str()).collect();
        let calendar = self.known.calendars.iter().find(|calendar| calendar.id == self.details.calendar);
        let inherited = calendar.and_then(|calendar| calendar.details.icon.as_deref());
        self.icon.update(cx, |icon, cx| {
            icon.set_inherited(inherited, cx);
            icon.set_name(&name, &people, cx);
        });
    }

    /// Moving the start moves the end along. An end before the start is not possible.
    fn keep_length(&mut self, kind: usize, is_start: bool, at: Picked, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = at.start() else { return };
        let states = if kind == 0 { self.days.clone() } else { self.times.clone() };
        let other = |index: usize, cx: &App| states[index].read(cx).date_time().start().unwrap_or(at);
        if is_start {
            let end = at.saturating_add(self.lasts[kind]);
            states[1].update(cx, |state, cx| state.set_date_time(end, window, cx));
        } else {
            let start = other(0, cx);
            if at < start {
                states[0].update(cx, |state, cx| state.set_date_time(at, window, cx));
            }
            let start = start.min(at);
            self.lasts[kind] = if kind == 0 { at.date() - start.date() } else { at - start };
        }
        self.follow(cx);
        cx.notify();
    }

    /// The repeat goes along with the time.
    fn follow(&self, cx: &mut Context<Self>) {
        let when = self.when(cx);
        self.repeat.update(cx, |repeat, cx| repeat.follow(when, cx));
        self.follow_guests(cx);
    }

    /// What can be sent to the guests goes along with who they are, and nobody is invited to something that is over.
    fn follow_guests(&self, cx: &mut Context<Self>) {
        let is_once = self.repeat.read(cx).value().is_none();
        let end = match self.when(cx) {
            When::Days { last, .. } => last.at(23, 59, 59, 0),
            When::Times { end, .. } => end,
        };
        let is_over = is_once && end < ZonedDateTime::now().datetime();
        let guests = self.guests().to_vec();
        let shape = Shape { is_over, has_meeting: self.has_meeting, is_changed: self.is_changed(cx) };
        self.inviting.update(cx, |inviting, cx| inviting.follow(&guests, shape, cx));
    }

    /// Whether something is different that the guests know about the event.
    fn is_changed(&self, cx: &App) -> bool {
        let before = &self.details;
        self.title.read(cx).value().trim() != before.title
            || self.location.read(cx).value().trim() != before.location
            || self.notes.read(cx).value() != before.notes
            || self.when(cx) != before.when
            || self.repeat.read(cx).value().map(|known| known.repeat) != before.repeat
            || self.has_meeting != before.meeting.is_some()
    }

    fn start_on(&mut self, day: Date, window: &mut Window, cx: &mut Context<Self>) {
        for (kind, states) in [&self.days, &self.times].into_iter().enumerate() {
            let Some(start) = states[0].read(cx).date_time().start() else { continue };
            let start = day.to_datetime(start.time());
            let end = start.saturating_add(self.lasts[kind]);
            for (state, at) in states.iter().zip([start, end]) {
                state.update(cx, |state, cx| state.set_date_time(at, window, cx));
            }
        }
    }

    fn when(&self, cx: &App) -> When {
        let read = |state: &Entity<DatePickerState>| state.read(cx).date_time().start().unwrap_or_default();
        if self.whole_days {
            let (first, last) = (read(&self.days[0]).date(), read(&self.days[1]).date());
            return When::Days { first, last: last.max(first) };
        }
        let (start, end) = (read(&self.times[0]), read(&self.times[1]));
        // An event from another time zone keeps it.
        let (time_zone, end_time_zone) = match &self.details.when {
            When::Times { time_zone, end_time_zone, .. } => (time_zone.clone(), end_time_zone.clone()),
            When::Days { .. } => (hub_client::time_zone(), None),
        };
        When::Times { start, end: if end_time_zone.is_some() { end } else { end.max(start) }, time_zone, end_time_zone }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.title.read(cx).value().trim().is_empty() {
            self.trouble = Some("Enter a title.".into());
            cx.notify();
            return;
        }
        // Which occurrences only matters if there are more than this one.
        let repeats = self.existing.as_ref().is_some_and(|(_, original)| original.is_some());
        if repeats && !self.asks_which {
            self.asks_which = true;
            cx.notify();
            return;
        }
        self.save_for(Scope::All, window, cx);
    }

    /// Everybody who is in it already, from home or not.
    fn invited(&self) -> Vec<Uuid> {
        let people = self.details.people.iter().map(|participant| participant.person);
        people.chain(self.guests().iter().map(|guest| guest.contact)).collect()
    }

    fn guests(&self) -> &[Guest] {
        self.details.guests.as_deref().unwrap_or_default()
    }

    /// Whom a meeting about the event is for: the people in it, or the whole family if it does not say.
    fn who_meets(&self, cx: &App) -> Option<Vec<Uuid>> {
        let people: Vec<Uuid> = self.details.people.iter().map(|participant| participant.person).collect();
        let calendar = self.known.calendars.iter().find(|calendar| calendar.id == self.details.calendar);
        match calendar.map(|calendar| calendar.audience) {
            _ if !people.is_empty() => Some(people),
            Some(Audience::Home) => None,
            Some(Audience::Circle(id)) => Some(Circles::get(id, cx).map(|circle| circle.people.clone())?),
            _ => Some(people),
        }
    }

    /// Makes the chat of the meeting fit the event. Returns whether there is one for everything that should have one.
    fn arrange_meeting(&mut self, title: &str, cx: &App) -> bool {
        let (before, people) = (self.details.title.clone(), self.who_meets(cx));
        match self.details.meeting {
            _ if !self.has_meeting => self.details.meeting = None,
            Some(chat) => hub_calls_ui::change_meeting(chat, &before, title, people.as_deref(), cx),
            None => {
                let icon = self.icon.read(cx).icon().unwrap_or_else(|| "🎥".into());
                self.details.meeting = hub_calls_ui::plan_meeting(title, &icon, people.as_deref(), cx);
            }
        }
        self.details.meeting.is_some() == self.has_meeting
    }

    fn save_for(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.trouble = None;
        let title = self.title.read(cx).value().trim().to_owned();
        let is_new_meeting = self.has_meeting && self.details.meeting.is_none();
        if !self.arrange_meeting(&title, cx) {
            self.trouble = Some("Couldn't add the video meeting. Try again in a moment.".into());
            cx.notify();
            return;
        }
        self.saving = true;
        let mut details = self.details.clone();
        details.title = title;
        details.icon = self.icon.read(cx).icon();
        details.location = self.location.read(cx).value().trim().to_owned();
        details.notes = self.notes.read(cx).value().to_string();
        details.when = self.when(cx);
        details.repeat = self.repeat.read(cx).value().map(|known| known.repeat);
        let undo = Uuid::now_v7();
        let changed = self.existing.is_some();
        let existing = self.existing.as_ref().map(|(event, original)| (event.id, event.version, *original));
        let session = Account::session(cx);
        let day = details.when.start().date();
        let (how, meeting) = (self.inviting.read(cx).how(cx), details.meeting);
        let call = online(cx, async move {
            let saved = match existing {
                Some((id, version, original)) => {
                    session.change_event(id, &EditEvent { version, scope, original, undo: Some(undo), details }).await?
                }
                None => session.add_event(&details).await?,
            };
            // What became of a part of a series is an event of its own.
            let mut events: Vec<Uuid> = existing.map(|(id, ..)| id).into_iter().collect();
            events.retain(|id| *id != saved.id);
            events.push(saved.id);
            // Whoever adds a meeting wants to send somebody its link, which is in the details of the event.
            let with_meeting = match is_new_meeting {
                true => find_first(&session, saved.id, day, 1).await.ok().flatten(),
                false => None,
            };
            Ok::<_, hub_client::Error>((with_meeting, events))
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match answer {
                    Ok((with_meeting, events)) => {
                        if changed {
                            undoable(undo, cx);
                        }
                        if let Some(how) = how {
                            inviting::tell(events, how, meeting, day, cx);
                        }
                        if let Some(occurrence) = with_meeting {
                            Details::open(occurrence, true, this.known.clone(), window, cx);
                        }
                        close_dialog(window, cx);
                    }
                    Err(error) => {
                        this.asks_which = false;
                        this.trouble = Some(failure(&error, cx));
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn time_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let states = if self.whole_days { &self.days } else { &self.times };
        let change = cx.listener(|this, on: &bool, _, cx| {
            this.whole_days = *on;
            this.details.reminders = if *on { vec![] } else { vec![30] };
            this.follow(cx);
            cx.notify();
        });
        // Both of them need half of the width, or the time at their end is cut off.
        let days = div()
            .flex()
            .gap(px(12.))
            .child(DateField::new(&states[0], "Starts"))
            .child(DateField::new(&states[1], "Ends"));
        let whole = switch("whole-day", "All day", self.whole_days, cx, move |on, window, cx| change(&on, window, cx));
        div().flex().flex_col().gap(px(12.)).child(days).child(div().flex().child(whole)).into_any_element()
    }

    fn people(&self, cx: &mut Context<Self>) -> AnyElement {
        let picked: Vec<Uuid> = self.details.people.iter().map(|participant| participant.person).collect();
        let pick = cx.listener(|this, id: &Uuid, _, cx| {
            let people = &mut this.details.people;
            match people.iter().position(|participant| participant.person == *id) {
                Some(index) => _ = people.remove(index),
                None => people.push(Participant { person: *id, reply: Reply::Waiting }),
            }
            cx.notify();
        });
        let style = cx.style();
        let c = &style.colors;
        let guests = self.guests().iter().map(|guest| {
            let id = guest.contact;
            let remove = cx.listener(move |this, _, _, cx| {
                this.details.guests.get_or_insert_default().retain(|guest| guest.contact != id);
                this.follow_guests(cx);
                cx.notify();
            });
            let remove = div()
                .id("remove-guest")
                .role(Role::Button)
                .aria_label(format!("Remove {}", guest.name))
                .rounded_full()
                .p(px(4.))
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(remove)
                .child(Icon::Close.size(px(12.)).text_color(c.text_secondary));
            guests::chip(guest, 24., cx)
                .gap(px(8.))
                .h(high(32.))
                .pl(px(4.))
                .pr(px(6.))
                .border_1()
                .border_color(c.accent)
                .bg(c.selected)
                .child(remove)
        });
        let others = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .children(guests.collect::<Vec<_>>())
            .child(self.add_who.clone());
        let calendar = self.known.calendar(self.details.calendar);
        let hints = guests::hints(self.guests(), &self.title.read(cx).value(), calendar, cx);
        let hints = (!hints.is_empty()).then(|| div().flex().flex_col().gap(px(6.)).pt(px(10.)).children(hints));
        div()
            .flex()
            .flex_col()
            .child(who("People", &self.known.people, &picked, pick, cx))
            .child(div().pt(px(8.)).child(others))
            .child(smooth("guest-hints").children(hints))
            .child(self.inviting.clone())
            .into_any_element()
    }

    fn meeting(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let change = cx.listener(|this, on: &bool, _, cx| {
            this.has_meeting = *on;
            this.follow_guests(cx);
            cx.notify();
        });
        let words = self.has_meeting.then(|| {
            let words = "People without an account can join from a browser with the meeting link.";
            div().pt(px(4.)).text_caption(&style).text_color(style.colors.text_secondary).child(words)
        });
        let choice = switch("meeting", "Video meeting", self.has_meeting, cx, move |on, window, cx| {
            change(&on, window, cx);
        });
        div().flex().flex_col().child(choice).child(smooth("about-meeting").children(words)).into_any_element()
    }

    fn form(&self, cx: &mut Context<Self>) -> AnyElement {
        let own: Vec<&Calendar> =
            self.known.calendars.iter().filter(|calendar| calendar.details.content.can_change()).collect();
        let ids: Vec<Uuid> = own.iter().map(|calendar| calendar.id).collect();
        let options = own.iter().map(|calendar| as_option(calendar, cx)).collect();
        let selected = ids.iter().position(|id| *id == self.details.calendar);
        let pick_calendar = cx.listener(move |this, index: &usize, _, cx| {
            this.details.calendar = ids[*index];
            this.name_icon(cx);
            cx.notify();
        });
        let reminders: &'static [(&str, Option<i32>)] = if self.whole_days { &DAY_REMINDERS } else { &REMINDERS };
        let current = self.details.reminders.first().copied();
        let reminder = reminders.iter().position(|(_, minutes)| *minutes == current);
        let pick_reminder = cx.listener(move |this, index: &usize, _, cx| {
            this.details.reminders = reminders[*index].1.into_iter().collect();
            cx.notify();
        });
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(self.icon.clone())
                    .child(div().flex_1().min_w_0().child(Field::new(&self.title, "Title"))),
            )
            .child(self.time_fields(cx))
            .child(self.repeat.clone())
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        div().flex_1().min_w_0().child(
                            Choice::new("calendar", options, selected)
                                .label("Calendar")
                                .on_pick(move |index, window, cx| pick_calendar(&index, window, cx)),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Choice::new(
                                "reminder",
                                reminders.iter().map(|(name, _)| (*name).into()).collect(),
                                reminder,
                            )
                            .label("Reminder")
                            .placeholder("Multiple")
                            .on_pick(move |index, window, cx| pick_reminder(&index, window, cx)),
                        ),
                    ),
            )
            .child(self.people(cx))
            .child(self.meeting(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(Field::new(&self.location, "Location").icon(Icon::Place))
                    .child(self.places.clone()),
            )
            .child(LongField::new(&self.notes, "Notes"))
            .into_any_element()
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.form(cx);
        let buttons = if self.asks_which {
            let labels = ["This event", "This and following events", "All events"];
            which("Edit repeating event", labels, Kind::Standard, self.saving, cx, |this, scope, window, cx| {
                this.save_for(scope, window, cx);
            })
        } else {
            let sends = self.inviting.read(cx).sends();
            let save = Button::new("save", if sends { "Save and send" } else { "Save" })
                .primary()
                .busy(self.saving)
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
            let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
            dialog_buttons(save, cancel, None, cx).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .child(
                smooth("trouble")
                    .in_gap(px(12.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(buttons)
    }
}
