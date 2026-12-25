use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState, DateTime as Picked};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, Circles, Loaded, SavedPicked, SavedPlaces, failure, online, seen_by, who};
use hub_client::{
    Session,
    protocol::{Audience, calendar::*},
};
use hub_ui::{
    ActiveStyle, Asked, Button, Choice, DateField, Field, Icon, IconChoice, Kind, LongField, Notice, StyledText, Tone,
    close_dialog, date_state, dialog_buttons, dialog_content, high, open_beside, region, smooth, switch,
};
use jiff::{
    ToSpan, ZonedDateTime,
    civil::{Date, DateTime},
};
use uuid::Uuid;

use crate::{
    details::{Details, which},
    open::find_first,
    page::{Known, undoable},
    special,
    tint::Tint,
    words,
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
        about: vec![],
        meeting: None,
    }
}

/// How the event repeats, as people think of it.
#[derive(Clone, PartialEq)]
enum Pattern {
    Once,
    /// One of the patterns that follow from the day it starts on.
    Common(usize),
    /// A day of the catalogue, and how many days from it.
    Special {
        day: Box<SpecialDay>,
        shift: i32,
    },
    /// Typed in words.
    Typed(Repeat),
    /// What an event that is being edited already had.
    Kept(Repeat),
}

/// Which part of the form is open.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    Form,
    PickDay,
    TypeRepeat,
    /// Saving a change to a repeating event.
    Which,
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
    pattern: Pattern,
    ends: bool,
    end: Entity<DatePickerState>,
    preview: Option<RepeatPreview>,
    /// Where the start has to move to at the next chance.
    starts_on: Option<Date>,
    special: Loaded<Vec<SpecialDay>>,
    search: Entity<InputState>,
    typed: Entity<InputState>,
    typed_repeat: Option<(Repeat, String)>,
    has_meeting: bool,
    step: Step,
    asked: u64,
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Easter, full moon, Diwali"));
        let typed = cx.new(|cx| InputState::new(window, cx).placeholder("every 3 weeks on Monday until June"));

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
        let end = state(from.saturating_add(3.months()), false);
        for (index, state) in days.iter().chain(&times).enumerate() {
            cx.subscribe_in(state, window, move |this, _, event: &DatePickerEvent, window, cx| {
                let DatePickerEvent::Change(at) = event;
                this.keep_length(index / 2, index % 2 == 0, *at, window, cx);
            })
            .detach();
        }
        cx.subscribe(&end, |this, _, _: &DatePickerEvent, cx| this.look_ahead(cx)).detach();
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        cx.subscribe_in(&typed, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.read_repeat(cx);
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

        let is_new = existing.is_none();
        let icon = cx.new(|cx| {
            let choice = IconChoice::new(details.icon.as_deref(), window, cx);
            // One that came from a sentence was already chosen there.
            if is_new && details.title.is_empty() { choice.takes_guess() } else { choice }
        });
        let special = |session: Session| async move { session.special_days().await };
        Loaded::follow(cx, &[], |this: &mut Self| &mut this.special, special);

        let pattern = details.repeat.clone().map_or(Pattern::Once, Pattern::Kept);
        let mut editor = Self {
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
            pattern,
            ends: false,
            end,
            preview: None,
            starts_on: None,
            special: Loaded::Loading,
            search,
            typed,
            typed_repeat: None,
            step: Step::Form,
            asked: 0,
            saving: false,
            trouble: None,
        };
        editor.look_ahead(cx);
        editor.name_icon(cx);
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
        self.look_ahead(cx);
        cx.notify();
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

    fn common(&self, cx: &App) -> Vec<(String, String)> {
        common_patterns(self.when(cx).start().date())
    }

    fn repeat(&self, cx: &App) -> Option<Repeat> {
        let until = (self.ends).then(|| self.end.read(cx).date_time().start()).flatten().map(|end| end.date());
        let repeat = match &self.pattern {
            Pattern::Once => return None,
            Pattern::Common(index) => Repeat::Rule { rule: self.common(cx).get(*index)?.1.clone() },
            Pattern::Special { day, shift } => {
                let mut days = day.rule.clone();
                if *shift != 0 {
                    days.shifts.push(Shift::Days { days: *shift });
                }
                Repeat::Days { days, until: None }
            }
            Pattern::Typed(repeat) | Pattern::Kept(repeat) => repeat.clone(),
        };
        Some(match until {
            Some(until) => end_on(repeat, until),
            None => repeat,
        })
    }

    /// Asks the hub what the repeat would do.
    fn look_ahead(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let Some(repeat) = self.repeat(cx) else {
            self.preview = None;
            cx.notify();
            return;
        };
        let ask = PreviewRepeat { when: self.when(cx), repeat };
        let session = Account::session(cx);
        let call = online(cx, async move { session.preview_repeat(&ask).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.asked == asked {
                    this.preview = answer.ok();
                    // It cannot start on a day it does not happen on.
                    if matches!(this.pattern, Pattern::Special { .. }) {
                        let first = this.preview.as_ref().and_then(|preview| preview.next.first());
                        this.starts_on = first.map(|when| when.start().date());
                    }
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn read_repeat(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let text = self.typed.read(cx).value().to_string();
        let typed = ReadText {
            text,
            now: self.when(cx).start(),
            time_zone: hub_client::time_zone(),
            clock_24: region().clock_24,
        };
        let session = Account::session(cx);
        let call = online(cx, async move { session.read_event(&typed).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.asked == asked {
                    this.typed_repeat = answer.ok().and_then(|draft| draft.repeat.zip(draft.repeats));
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn pick_pattern(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let common = self.common(cx).len();
        match index {
            0 => self.pattern = Pattern::Once,
            index if index <= common => self.pattern = Pattern::Common(index - 1),
            index if index == common + 1 => {
                self.step = Step::PickDay;
                self.search.update(cx, |search, cx| search.focus(window, cx));
            }
            index if index == common + 2 => {
                self.step = Step::TypeRepeat;
                self.typed.update(cx, |typed, cx| typed.focus(window, cx));
            }
            _ => {}
        }
        self.look_ahead(cx);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.title.read(cx).value().trim().is_empty() {
            self.trouble = Some("Enter a title.".into());
            cx.notify();
            return;
        }
        // Which occurrences only matters if there are more than this one.
        let repeats = self.existing.as_ref().is_some_and(|(_, original)| original.is_some());
        if repeats && self.step != Step::Which {
            self.step = Step::Which;
            cx.notify();
            return;
        }
        self.save_for(Scope::All, window, cx);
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
        details.repeat = self.repeat(cx);
        let undo = Uuid::now_v7();
        let changed = self.existing.is_some();
        let existing = self.existing.as_ref().map(|(event, original)| (event.id, event.version, *original));
        let session = Account::session(cx);
        let day = details.when.start().date();
        let call = online(cx, async move {
            let saved = match existing {
                Some((id, version, original)) => {
                    session.change_event(id, &EditEvent { version, scope, original, undo: Some(undo), details }).await?
                }
                None => session.add_event(&details).await?,
            };
            // Whoever adds a meeting wants to send somebody its link, which is in the details of the event.
            Ok::<_, hub_client::Error>(match is_new_meeting {
                true => find_first(&session, saved.id, day, 1).await.ok().flatten(),
                false => None,
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match answer {
                    Ok(with_meeting) => {
                        if changed {
                            undoable(undo, cx);
                        }
                        if let Some(occurrence) = with_meeting {
                            Details::open(occurrence, true, this.known.clone(), window, cx);
                        }
                        close_dialog(window, cx);
                    }
                    Err(error) => {
                        this.step = Step::Form;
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
            this.look_ahead(cx);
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

    fn repeat_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let common = self.common(cx);
        let count = common.len();
        let mut options: Vec<hub_ui::Picked> = vec!["Does not repeat".into()];
        options.extend(common.into_iter().map(|(name, _)| name.into()));
        options.push(hub_ui::Picked::from("Repeat on a holiday or moon phase").divided());
        options.push("Custom".into());
        let selected = match &self.pattern {
            Pattern::Once => Some(0),
            Pattern::Common(index) => Some(index + 1),
            _ => {
                let words = self.preview.as_ref().map_or("Current".to_owned(), |preview| preview.description.clone());
                options.push(hub_ui::Picked::from(words).divided());
                Some(count + 3)
            }
        };
        let pick = cx.listener(|this, index: &usize, window, cx| this.pick_pattern(*index, window, cx));
        let mut fields = div().flex().flex_col().gap(px(10.)).child(
            Choice::new("repeat", options, selected)
                .label("Repeat")
                .on_pick(move |index, window, cx| pick(&index, window, cx)),
        );
        if self.pattern == Pattern::Once {
            return fields.into_any_element();
        }
        if let Pattern::Special { day, shift } = &self.pattern {
            let words = match shift {
                0 => format!("On {}", day.name),
                1 => format!("The day after {}", day.name),
                -1 => format!("The day before {}", day.name),
                days if *days > 0 => format!("{days} days after {}", day.name),
                days => format!("{} days before {}", -days, day.name),
            };
            let step = |id, name: &'static str, icon, by: i32| {
                Button::icon_only(id, icon, name).kind(Kind::Standard).on_click(cx.listener(move |this, _, _, cx| {
                    if let Pattern::Special { shift, .. } = &mut this.pattern {
                        *shift = (*shift + by).clamp(-180, 180);
                    }
                    this.look_ahead(cx);
                    cx.notify();
                }))
            };
            fields = fields.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(step("earlier", "One day earlier", Icon::ChevronLeft, -1))
                    .child(step("later", "One day later", Icon::ChevronRight, 1))
                    .child(div().pl(px(6.)).text_body(&style).child(words)),
            );
        }
        let change = cx.listener(|this, on: &bool, _, cx| {
            this.ends = *on;
            this.look_ahead(cx);
        });
        if let Some(preview) = &self.preview {
            fields = fields.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .p(px(12.))
                    .rounded(style.metrics.control_radius)
                    .bg(c.selected)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_strong(&style)
                            .child(Icon::Repeat.size(px(14.)).text_color(c.accent_text))
                            .child(preview.description.clone()),
                    )
                    .child(div().pl(px(22.)).text_caption(&style).child(words::next_days(&preview.next))),
            );
        }
        fields
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(12.))
                    .child(div().flex().h(high(36.)).items_center().child(switch(
                        "ends",
                        "End date",
                        self.ends,
                        cx,
                        move |on, window, cx| change(&on, window, cx),
                    )))
                    .when(self.ends, |this| this.child(DateField::new(&self.end, "Ends on"))),
            )
            .into_any_element()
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
        who("People", &self.known.people, &picked, pick, cx)
    }

    fn meeting(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let change = cx.listener(|this, on: &bool, _, cx| {
            this.has_meeting = *on;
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
        let style = cx.style();
        let own: Vec<&Calendar> =
            self.known.calendars.iter().filter(|calendar| calendar.details.content.can_change()).collect();
        let ids: Vec<Uuid> = own.iter().map(|calendar| calendar.id).collect();
        let options = own.iter().map(|calendar| {
            let name = match calendar.audience {
                Audience::Home => calendar.details.name.clone(),
                Audience::Private => format!("{} (private)", calendar.details.name),
                space => format!("{} ({})", calendar.details.name, seen_by(space, cx)),
            };
            hub_ui::Picked::from(name).color(Tint::of(&calendar.details.color, &style).solid)
        });
        let options: Vec<_> = options.collect();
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
            .child(self.repeat_fields(cx))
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

    fn day_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let search = self.search.read(cx).value().to_string();
        let picked = cx.listener(|this, day: &SpecialDay, _, cx| {
            this.pattern = Pattern::Special { day: Box::new(day.clone()), shift: 0 };
            this.whole_days = this.whole_days || day.days > 1;
            if this.title.read(cx).value().is_empty() {
                this.trouble = None;
            }
            this.step = Step::Form;
            this.look_ahead(cx);
            cx.notify();
        });
        let list = self.special.show(cx, |days| {
            special::list(days, &search, |_| false, move |day, window, cx| picked(day, window, cx), cx)
        });
        let back = Button::new("cancel", "Back").on_click(cx.listener(|this, _, _, cx| {
            this.step = Step::Form;
            cx.notify();
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Field::new(&self.search, "Choose a special day").icon(Icon::Search))
            .child(list)
            .child(dialog_buttons(back, div(), None, cx))
            .into_any_element()
    }

    fn repeat_typing(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let words = match &self.typed_repeat {
            Some((_, words)) => words.clone(),
            None => {
                "Examples: every other Friday, the last Sunday of every month, two weeks before every Christmas".into()
            }
        };
        let take = Button::new("take", "Done").primary().disabled(self.typed_repeat.is_none()).on_click(cx.listener(
            |this, _, _, cx| {
                if let Some((repeat, _)) = this.typed_repeat.clone() {
                    this.pattern = Pattern::Typed(repeat);
                    this.step = Step::Form;
                    this.look_ahead(cx);
                }
            },
        ));
        let back = Button::new("cancel", "Back").on_click(cx.listener(|this, _, _, cx| {
            this.step = Step::Form;
            this.look_ahead(cx);
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Field::new(&self.typed, "Custom repeat").icon(Icon::Assistant))
            .child(
                div()
                    .text_body(&style)
                    .text_color(if self.typed_repeat.is_some() {
                        style.colors.accent_text
                    } else {
                        style.colors.text_secondary
                    })
                    .child(words),
            )
            .child(dialog_buttons(take, back, None, cx))
            .into_any_element()
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(day) = self.starts_on.take() {
            self.start_on(day, window, cx);
        }
        let content = match self.step {
            Step::PickDay => return div().child(self.day_picker(cx)),
            Step::TypeRepeat => return div().child(self.repeat_typing(cx)),
            Step::Form | Step::Which => self.form(cx),
        };
        let buttons = if self.step == Step::Which {
            let labels = ["This event", "This and following events", "All events"];
            which("Edit repeating event", labels, Kind::Standard, self.saving, cx, |this, scope, window, cx| {
                this.save_for(scope, window, cx);
            })
        } else {
            let save = Button::new("save", "Save")
                .primary()
                .busy(self.saving)
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
            let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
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

const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

/// The patterns that make sense for something that starts on this day, in words and as rules.
fn common_patterns(day: Date) -> Vec<(String, String)> {
    let weekday = WEEKDAYS[day.weekday().to_monday_zero_offset() as usize];
    let name = day.strftime("%A").to_string();
    let nth = (day.day() - 1) / 7 + 1;
    let is_last = day.day() + 7 > day.days_in_month();
    let mut patterns = vec![
        ("Every day".to_owned(), "FREQ=DAILY".to_owned()),
        (format!("Every {name}"), format!("FREQ=WEEKLY;BYDAY={weekday}")),
        (format!("Every other {name}"), format!("FREQ=WEEKLY;INTERVAL=2;BYDAY={weekday}")),
        ("Every weekday, Monday to Friday".to_owned(), "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR".to_owned()),
        (format!("Every month on day {}", day.day()), format!("FREQ=MONTHLY;BYMONTHDAY={}", day.day())),
    ];
    if nth <= 4 {
        let which = ["first", "second", "third", "fourth"][nth as usize - 1];
        patterns.push((format!("Every month on the {which} {name}"), format!("FREQ=MONTHLY;BYDAY={nth}{weekday}")));
    }
    if is_last {
        patterns.push((format!("Every month on the last {name}"), format!("FREQ=MONTHLY;BYDAY=-1{weekday}")));
    }
    patterns.push((
        format!("Every year on {}", day.strftime("%-d %B")),
        format!("FREQ=YEARLY;BYMONTH={};BYMONTHDAY={}", day.month(), day.day()),
    ));
    patterns
}

fn end_on(repeat: Repeat, last: Date) -> Repeat {
    match repeat {
        Repeat::Days { days, .. } => Repeat::Days { days, until: Some(last) },
        Repeat::Rule { rule } => {
            let mut parts: Vec<&str> =
                rule.split(';').filter(|part| !part.starts_with("UNTIL=") && !part.starts_with("COUNT=")).collect();
            let until = last.strftime("UNTIL=%Y%m%dT235959").to_string();
            parts.push(&until);
            Repeat::Rule { rule: parts.join(";") }
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn patterns_follow_the_day() {
        let names = |day| common_patterns(day).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        let fourth = names(date(2026, 12, 25));
        assert!(fourth.contains(&"Every month on the fourth Friday".into()));
        assert!(fourth.contains(&"Every month on the last Friday".into()));
        let fifth = names(date(2026, 12, 31));
        assert!(
            !fifth.iter().any(|name| name.contains("fourth"))
                && fifth.contains(&"Every month on the last Thursday".into())
        );
    }

    #[test]
    fn an_end_replaces_the_old_one() {
        let rule = |rule: &str| Repeat::Rule { rule: rule.into() };
        assert_eq!(end_on(rule("FREQ=DAILY;COUNT=3"), date(2027, 1, 2)), rule("FREQ=DAILY;UNTIL=20270102T235959"));
    }
}
