use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState, DateTime as Picked};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Div, Entity, Focusable, Pixels, Role, SharedString, Window, div, px};
use hub_app::{Account, AddWho, AskHub, Circles, SavedPicked, SavedPlaces, WhoPicked, failure, seen_by, who};
use hub_attachments_ui::AttachmentList;
use hub_client::protocol::{Audience, attachments::ChangeAttachments, calendar::*, search::Named};
use hub_repeat_ui::{RepeatChoice, RepeatEvent};
use hub_ui::{
    ActiveStyle, Asked, Button, Choice, DateField, Field, FormGroup, Icon, IconChoice, Kind, LongField, Notice,
    Reachable, StyledText, Tone, close_dialog, date_state, dialog_buttons, dialog_content, expect_height, form_block,
    form_name, form_words, high, open_beside, region, smooth, switch,
};
use hub_views::calendar::{
    guests::Shape,
    here,
    reminders::{DAY_REMINDERS, REMINDERS},
    title::from_title,
    zones::{ZoneOption, Zones, chosen, show_the_same, to_edit, zone_options},
};
use jiff::{
    Timestamp, ToSpan, ZonedDateTime,
    civil::{Date, DateTime},
};
use uuid::Uuid;

use crate::{
    details::{Details, Which, ask_which},
    guests,
    inviting::{self, Inviting},
    meetings,
    page::{Known, undoable},
    tint::Tint,
    words,
};

/// As high as all of its fields, also those for the time zones, so that it opens where there is room for them.
const HEIGHT: Pixels = px(880.);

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
    /// Whether the form takes what the title says about the rest, such as "every Tuesday at 5".
    follows_title: bool,
    /// What that is now, and whom it added to the event.
    said: Option<EventDraft>,
    said_people: Vec<Uuid>,
    /// How it repeats as far as the title or the start of the form say so.
    said_repeat: Option<TaskRepeat>,
    /// Somebody has set the time themselves. The title does not change it any more.
    has_own_time: bool,
    zones: Zones,
    /// To choose from, once somebody asks for that or the event is in another time zone.
    zone_options: Option<Vec<ZoneOption>>,
    /// Which of them somebody has picked for the start and for the end.
    picked_zones: [Option<usize>; 2],
    has_meeting: bool,
    inviting: Entity<Inviting>,
    /// Files and whatever else belongs to it. They are uploaded and saved with the rest.
    attachments: Entity<AttachmentList>,
    saving: bool,
    trouble: Option<SharedString>,
}

/// What a calendar is called where those of the home, of a group and of one person are in the same list. They can have the
/// same name, such as To-do.
pub fn name_in_list(calendar: &Calendar, cx: &App) -> String {
    name_with_audience(&calendar.details.name, calendar.audience, cx)
}

/// The same for anything that a calendar is next to.
pub fn name_with_audience(name: &str, audience: Audience, cx: &App) -> String {
    match audience {
        Audience::Home => name.to_owned(),
        Audience::Private => format!("{name} (private)"),
        space => {
            let group = seen_by(space, cx);
            // The first calendar of a group is called what the group is called.
            if *name == *group { name.to_owned() } else { format!("{name} ({group})") }
        }
    }
}

/// A calendar in a list to choose from, with whoever else can see it.
pub fn as_option(calendar: &Calendar, cx: &App) -> hub_ui::Picked {
    hub_ui::Picked::from(name_in_list(calendar, cx)).color(Tint::of(&calendar.details.color, &cx.style()).plain)
}

/// Where the fields for the time begin and end. Those of a whole day have a time too, in case it gets one.
fn from_to(when: &When) -> (DateTime, DateTime) {
    match when {
        When::Days { first, last } => {
            let hour = ZonedDateTime::now().hour().clamp(7, 20) + 1;
            (first.at(hour, 0, 0, 0), last.at(hour, 0, 0, 0).saturating_add(1.hour()))
        }
        When::Times { start, end, .. } => (*start, *end),
    }
}

impl Editor {
    pub fn open(
        mut details: EventDetails,
        existing: Option<(Event, Option<DateTime>)>,
        known: Known,
        window: &mut Window,
        cx: &mut App,
    ) {
        details.when = to_edit(details.when, details.repeat.is_some(), &known.zone);
        let heading = if existing.is_some() { "Edit event" } else { "New event" };
        let make = |window: &mut Window, cx: &mut App| {
            let view = cx.new(|cx| Self::new(details, existing, known, window, cx));
            let focus = view.read(cx).title.focus_handle(cx);
            Asked::focused(view, focus)
        };
        expect_height(heading, HEIGHT, cx);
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
        let (from, to) = from_to(&details.when);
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
                this.has_own_time = true;
                this.keep_length(index / 2, index % 2 == 0, *at, window, cx);
            })
            .detach();
        }
        let repeat = cx.new(|cx| RepeatChoice::new(details.repeat.clone(), details.when.clone(), window, cx));
        cx.subscribe_in(&repeat, window, |this, _, event: &RepeatEvent, window, cx| match event {
            RepeatEvent::Changed => {
                this.has_own_time |= this.repeat.read(cx).value() != this.said_repeat;
                this.follow_guests(cx);
            }
            RepeatEvent::StartsOn(day) => {
                if let Some(day) = day {
                    this.start_on(*day, window, cx);
                }
            }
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
                this.follow_title(window, cx);
                this.name_icon(cx);
                cx.notify();
            }
        })
        .detach();

        let editor = cx.weak_entity();
        let there = move |cx: &App| editor.upgrade().map(|editor| editor.read(cx).invited()).unwrap_or_default();
        let button = || Button::new("add-person", "Add a person").icon(Icon::Add).kind(Kind::Subtle).small();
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

        let audience = known.calendars.iter().find(|calendar| calendar.id == details.calendar);
        let audience = audience.map_or(Audience::Private, |calendar| calendar.audience);
        let attachments = AttachmentList::for_form(event.map(Named::thing), audience, cx);

        let is_new = existing.is_none();
        let icon = cx.new(|cx| {
            let choice = IconChoice::new(details.icon.as_deref(), window, cx);
            // One that came from a sentence was already chosen there.
            if is_new && details.title.is_empty() { choice.takes_guess() } else { choice }
        });
        let zones = Zones::of(&details.when, hub_client::time_zone());
        let is_elsewhere = !whole_days && zones.are_elsewhere(&known.zone, from, to);
        let mut editor = Self {
            zones,
            zone_options: None,
            picked_zones: [None; 2],
            known,
            existing,
            follows_title: is_new,
            said: None,
            said_people: Vec::new(),
            said_repeat: repeat.read(cx).value(),
            has_own_time: false,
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
            attachments,
            saving: false,
            trouble: None,
        };
        if is_elsewhere {
            editor.offer_zones(cx);
        }
        editor.name_icon(cx);
        editor.follow_guests(cx);
        editor
    }

    /// Shows the time zones of the event, to choose others.
    fn offer_zones(&mut self, cx: &mut Context<Self>) {
        let at = self.known.zone.to_timestamp(self.when(cx).start());
        self.zone_options = Some(zone_options(&self.zones, &self.known.zone, at.unwrap_or_else(|_| Timestamp::now())));
        cx.notify();
    }

    /// Puts what the title says about the rest into the fields for that, where people see it and can change it. What they
    /// have set there themselves stays.
    fn follow_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.follows_title {
            return;
        }
        let typed = ReadText {
            text: self.title.read(cx).value().to_string(),
            now: ZonedDateTime::now().datetime(),
            time_zone: hub_client::time_zone(),
            clock_24: region().clock_24,
        };
        let said = from_title(&typed, &self.known.people, &self.details.when);
        if said == self.said {
            return;
        }
        let before = std::mem::replace(&mut self.said, said);
        if !self.has_own_time {
            let (when, repeat) = match &self.said {
                Some(said) => (said.when.clone(), said.repeat.clone()),
                None => (self.details.when.clone(), self.details.repeat.clone()),
            };
            self.set_when(&when, window, cx);
            let repeat = repeat.map(|repeat| TaskRepeat { repeat, after_done: false });
            let day = Some(when.start().date());
            self.repeat.update(cx, |choice, cx| choice.say(repeat, day, window, cx));
            self.follow(cx);
            self.said_repeat = self.repeat.read(cx).value();
        }
        let place = |said: &Option<EventDraft>| said.as_ref().map(|said| said.location.clone()).unwrap_or_default();
        let (place_before, place) = (place(&before), place(&self.said));
        if place != place_before && *self.location.read(cx).value() == *place_before {
            self.location.update(cx, |location, cx| location.set_value(place, window, cx));
        }
        let added = std::mem::take(&mut self.said_people);
        self.details.people.retain(|participant| !added.contains(&participant.person));
        for person in self.said.iter().flat_map(|said| said.people.iter().copied()) {
            if self.details.people.iter().all(|participant| participant.person != person) {
                self.details.people.push(Participant { person, reply: Reply::Waiting });
                self.said_people.push(person);
            }
        }
    }

    /// What the event is called, without what the title says about the rest.
    fn name(&self, cx: &App) -> String {
        match &self.said {
            Some(said) => said.title.clone(),
            None => self.title.read(cx).value().trim().to_owned(),
        }
    }

    fn set_when(&mut self, when: &When, window: &mut Window, cx: &mut Context<Self>) {
        self.set_whole_days(matches!(when, When::Days { .. }));
        let (from, to) = from_to(when);
        for states in [&self.days, &self.times] {
            for (state, at) in states.iter().zip([from, to]) {
                state.update(cx, |state, cx| state.set_date_time(at, window, cx));
            }
        }
        self.lasts = [to.date() - from.date(), to - from];
    }

    fn set_whole_days(&mut self, on: bool) {
        if self.whole_days != on {
            self.whole_days = on;
            self.details.reminders = if on { vec![] } else { vec![30] };
        }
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
            // On a flight to the west, clocks can show an earlier time in the end.
            let latest = if kind == 0 { at } else { self.zones.where_it_starts(at) };
            if latest < start {
                states[0].update(cx, |state, cx| state.set_date_time(latest, window, cx));
            }
            let start = start.min(latest);
            self.lasts[kind] = if kind == 0 { at.date() - start.date() } else { at - start };
        }
        self.follow(cx);
        cx.notify();
    }

    /// The repeat goes along with the time.
    fn follow(&self, cx: &mut Context<Self>) {
        let when = self.when(cx);
        self.repeat.update(cx, |repeat, cx| repeat.follow(Some(when), cx));
        self.follow_guests(cx);
    }

    /// What can be sent to the guests goes along with who they are, and nobody is invited to something that is over.
    fn follow_guests(&self, cx: &mut Context<Self>) {
        let is_once = self.repeat.read(cx).value().is_none();
        let end = match here(&self.when(cx), &self.known.zone) {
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
        self.zones.when(read(&self.times[0]), read(&self.times[1]))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.name(cx).is_empty() {
            self.trouble = Some("Enter a title.".into());
            cx.notify();
            return;
        }
        // Which occurrences only matters if there are more than this one.
        let repeats = self.existing.as_ref().is_some_and(|(_, original)| original.is_some());
        if repeats {
            let title = self.name(cx);
            let then = |this: &mut Self, scope, window: &mut Window, cx: &mut Context<Self>| {
                this.save_for(scope, window, cx);
            };
            return ask_which(&title, Which::Edit, then, window, cx);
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
            Some(chat) => meetings::change_meeting(chat, &before, title, people.as_deref(), cx),
            None => {
                let icon = self.icon.read(cx).icon().unwrap_or_else(|| "🎥".into());
                self.details.meeting = meetings::plan_meeting(title, &icon, people.as_deref(), cx);
            }
        }
        self.details.meeting.is_some() == self.has_meeting
    }

    /// Files that somebody attached here go first, because nothing should be saved without them.
    fn save_for(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        (self.saving, self.trouble) = (true, None);
        let attached = self.attachments.update(cx, |attachments, cx| attachments.upload_all(cx));
        cx.spawn_in(window, async move |this, cx| {
            let attached = attached.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match attached {
                    Ok(attachments) => this.save_all(scope, attachments, window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_all(&mut self, scope: Scope, attachments: ChangeAttachments, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.name(cx);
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
        cx.ask_in(
            window,
            async move {
                let saved = match existing {
                    Some((id, version, original)) => {
                        session
                            .change_event(
                                id,
                                &EditEvent { version, scope, original, undo: Some(undo), details, attachments },
                            )
                            .await?
                    }
                    None => session.add_event_with(&NewEvent { details, attachments: attachments.add }).await?,
                };
                // What became of a part of a series is an event of its own.
                let mut events: Vec<Uuid> = existing.map(|(id, ..)| id).into_iter().collect();
                events.retain(|id| *id != saved.id);
                events.push(saved.id);
                // Whoever adds a meeting wants to send somebody its link, which is in the details of the event.
                let with_meeting = match is_new_meeting {
                    true => session.first_of(saved.id, day, 1).await.ok().flatten(),
                    false => None,
                };
                Ok::<_, hub_client::Error>((with_meeting, events))
            },
            move |this, answer, window, cx| {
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
                        this.trouble = Some(failure(&error, cx));
                    }
                }
                cx.notify();
            },
        )
        .detach();
        cx.notify();
    }

    fn time_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let states = if self.whole_days { &self.days } else { &self.times };
        let change = cx.listener(|this, on: &bool, _, cx| {
            this.set_whole_days(*on);
            this.has_own_time = true;
            this.follow(cx);
            cx.notify();
        });
        let change = move |on, window: &mut Window, cx: &mut App| change(&on, window, cx);
        let (start_zone, end_zone, here) = self.zone_fields(cx);
        let choose_zone = (!self.whole_days && self.zone_options.is_none()).then(|| {
            Button::icon_only("time-zone", Icon::Globe, "Time zone")
                .kind(Kind::Subtle)
                .on_click(cx.listener(|this, _, _, cx| this.offer_zones(cx)))
        });
        FormGroup::new()
            .child(switch("whole-day", "All day", self.whole_days, cx, change))
            .child(DateField::new(&states[0], "Starts").aside(choose_zone))
            .children(start_zone)
            .child(DateField::new(&states[1], "Ends"))
            .children(end_zone.map(|zone| div().w_full().child(zone).children(here)))
            .child(self.repeat.clone())
            .into_any_element()
    }

    /// The time zones where it starts and where it ends, and what time that is here.
    fn zone_fields(&self, cx: &mut Context<Self>) -> (Option<Choice>, Option<Choice>, Option<Div>) {
        let Some(options) = self.zone_options.as_ref().filter(|_| !self.whole_days) else { return (None, None, None) };
        let when = self.when(cx);
        let list = |more: &[&'static str]| -> Vec<hub_ui::Picked> {
            let towns = options.iter().map(|option| {
                let picked = hub_ui::Picked::from(option.name.clone());
                if option.is_deep { picked.deep() } else { picked }
            });
            more.iter().map(|name| (*name).into()).chain(towns).collect()
        };
        let shows_time_here = |zone: &str, at: DateTime| show_the_same(zone, &self.known.zone, at);
        let [start_picked, end_picked] = self.picked_zones;
        let start = match start_picked.is_none() && shows_time_here(&self.zones.start, when.start()) {
            true => Some(0),
            false => chosen(options, &self.zones.start, start_picked).map(|index| index + 1),
        };
        let end = match &self.zones.end {
            None => Some(0),
            Some(zone) if end_picked.is_none() && shows_time_here(zone, when.end()) => Some(1),
            Some(zone) => chosen(options, zone, end_picked).map(|index| index + 2),
        };
        let pick_start = cx.listener(|this, index: &usize, _, cx| {
            this.picked_zones[0] = index.checked_sub(1);
            let zone = this.zone_at(this.picked_zones[0]);
            this.zones.set_start(zone);
            this.has_changed_zones(cx);
        });
        let pick_end = cx.listener(|this, index: &usize, _, cx| {
            this.picked_zones[1] = index.checked_sub(2);
            let zone = (*index > 0).then(|| this.zone_at(this.picked_zones[1]));
            this.zones.set_end(zone);
            this.has_changed_zones(cx);
        });
        let start = Choice::new("start-zone", list(&["Your time zone"]), start)
            .label("Start time zone")
            .on_pick(move |index, window, cx| pick_start(&index, window, cx));
        let end = Choice::new("end-zone", list(&["Same as start", "Your time zone"]), end)
            .label("End time zone")
            .on_pick(move |index, window, cx| pick_end(&index, window, cx));
        let is_elsewhere = self.zones.are_elsewhere(&self.known.zone, when.start(), when.end());
        let here = is_elsewhere.then(|| form_words(format!("Your time: {}", words::when(&when)), cx));
        (Some(start), Some(end), here)
    }

    /// The one of the options, or that of this device.
    fn zone_at(&self, index: Option<usize>) -> String {
        let option = index.and_then(|index| self.zone_options.as_ref()?.get(index));
        option.map_or_else(hub_client::time_zone, |option| option.zone.clone())
    }

    fn has_changed_zones(&mut self, cx: &mut Context<Self>) {
        self.has_own_time = true;
        self.follow(cx);
        cx.notify();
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
                .reachable(cx)
                .on_click(remove)
                .child(Icon::Close.size(px(12.)).text_color(c.text_secondary));
            guests::chip(guest, cx)
                .gap(px(8.))
                .h(high(36.))
                .pl(px(4.))
                .pr(px(6.))
                .border_1()
                .border_color(c.accent)
                .bg(c.selected)
                .child(remove)
        });
        let guests: Vec<_> = guests.collect();
        let others = (!guests.is_empty())
            .then(|| form_block().pt(px(0.)).flex().flex_wrap().items_center().gap(px(8.)).children(guests));
        let calendar = self.known.calendar(self.details.calendar);
        let hints = guests::hints(self.guests(), &self.title.read(cx).value(), calendar, cx);
        let hints = (!hints.is_empty()).then(|| form_block().pt(px(0.)).flex().flex_col().gap(px(6.)).children(hints));
        let people = div()
            .w_full()
            .child(who("People", &self.known.people, &picked, pick, cx).aside(self.add_who.clone()))
            .children(others)
            .child(smooth("guest-hints").children(hints));
        FormGroup::new().child(people).child(self.inviting.clone()).child(self.meeting(cx)).into_any_element()
    }

    fn meeting(&self, cx: &mut Context<Self>) -> AnyElement {
        let change = cx.listener(|this, on: &bool, _, cx| {
            this.has_meeting = *on;
            this.follow_guests(cx);
            cx.notify();
        });
        let words = self
            .has_meeting
            .then(|| form_words("People without an account can join from a browser with the meeting link.", cx));
        let choice = switch("meeting", "Video meeting", self.has_meeting, cx, move |on, window, cx| {
            change(&on, window, cx);
        });
        // One that is there can always be taken out.
        let is_offered = self.has_meeting || meetings::can_plan();
        div()
            .w_full()
            .children(is_offered.then_some(choice))
            .child(smooth("about-meeting").children(words))
            .into_any_element()
    }

    /// Says that the title was taken apart, so that nobody wonders where the rest of it went.
    fn from_title(&self, cx: &mut Context<Self>) -> Option<Div> {
        let said = self.said.as_ref()?;
        let style = cx.style();
        let words = format!("The title will be “{}”. The rest is filled in below.", said.title);
        let keep = Button::new("keep-title", "Keep full title").kind(Kind::Subtle).small();
        let keep = keep.on_click(cx.listener(|this, _, _, cx| {
            (this.follows_title, this.said) = (false, None);
            cx.notify();
        }));
        let row = form_block().pt(px(0.)).flex().items_center().gap(px(8.));
        let words = div().flex_1().min_w_0().text_caption(&style).text_color(style.colors.text_secondary).child(words);
        Some(row.child(words).child(keep))
    }

    fn form(&self, cx: &mut Context<Self>) -> AnyElement {
        let own: Vec<&Calendar> =
            self.known.calendars.iter().filter(|calendar| calendar.details.content.can_change()).collect();
        let ids: Vec<Uuid> = own.iter().map(|calendar| calendar.id).collect();
        let options = own.iter().map(|calendar| as_option(calendar, cx)).collect();
        let selected = ids.iter().position(|id| *id == self.details.calendar);
        let pick_calendar = cx.listener(move |this, index: &usize, _, cx| {
            this.details.calendar = ids[*index];
            if let Some(calendar) = this.known.calendar(ids[*index]) {
                let audience = calendar.audience;
                this.attachments.update(cx, |attachments, cx| attachments.is_for(audience, cx));
            }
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
                FormGroup::new()
                    .child(
                        div()
                            .w_full()
                            .child(form_name(self.icon.clone(), Field::new(&self.title, "Title")))
                            .child(smooth("from-title").children(self.from_title(cx))),
                    )
                    .child(div().w_full().child(Field::new(&self.location, "Location")).child(self.places.clone())),
            )
            .child(self.time_fields(cx))
            .child(self.people(cx))
            .child(
                FormGroup::new()
                    .child(
                        Choice::new("calendar", options, selected)
                            .label("Calendar")
                            .on_pick(move |index, window, cx| pick_calendar(&index, window, cx)),
                    )
                    .child(
                        Choice::new("reminder", reminders.iter().map(|(name, _)| (*name).into()).collect(), reminder)
                            .label("Reminder")
                            .placeholder("Multiple")
                            .on_pick(move |index, window, cx| pick_reminder(&index, window, cx)),
                    ),
            )
            .child(
                FormGroup::new()
                    .child(LongField::new(&self.notes, "Notes").height(px(64.)))
                    .child(form_block().py(px(4.)).child(self.attachments.clone())),
            )
            .into_any_element()
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.form(cx);
        let sends = self.inviting.read(cx).sends();
        let save = Button::new("save", if sends { "Save and send" } else { "Save" })
            .primary()
            .busy(self.saving)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        AttachmentList::takes_drops(&self.attachments, div().id("event-form"), cx)
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .child(
                smooth("trouble")
                    .in_gap(px(12.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(dialog_buttons(save, cancel, None, cx))
    }
}
