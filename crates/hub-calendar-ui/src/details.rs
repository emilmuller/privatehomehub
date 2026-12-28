use std::{cell::RefCell, rc::Rc};

use futures::FutureExt;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, Role, SharedString, Subscription, Window, div, px,
};
use hub_app::{
    AccessChip, Account, AskHub, Leaf, Loaded, OtherHomes, TasksOf, add_to_do_button, failure, go_to, go_to_screen,
    on_change, online, show, thing, words::listed,
};
use hub_astronomy_ui::SkyPicture;
use hub_attachments_ui::{AttachmentList, Back, Save, Then, save_to};
use hub_client::{
    Session,
    protocol::{calendar::*, mail::TellGuests, search::Named},
};
use hub_elements_ui::{Additions, additions};
use hub_fields_ui::Details as Fields;
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, Kind, LEAST_FACE, Notice, Picture, Reachable, StyledText, Sure, Tone,
    close_dialog, dialog_buttons, open_beside, region, smooth,
};
use hub_views::calendar::{
    ahead::{done, says_where, screen_of, source_of},
    guests as told,
    reminders::reminder,
};
use uuid::Uuid;

use crate::{
    editor::Editor,
    guests,
    inviting::{self, Inviting},
    meetings::MeetingLink,
    page::{self, Known, show_day},
    tasks,
    tint::Tint,
    words,
};

/// What fills the calendars of the weather, and the page that has more of it.
const WEATHER: &str = "weather";

/// The window with the details. It goes on with another event when somebody changes one time of an event that repeats,
/// because that is an event of its own from then on.
struct Card {
    details: Entity<Details>,
    _moves: Subscription,
}

/// This is what the details are about from now on.
struct Moved(Occurrence);

impl EventEmitter<Moved> for Details {}

impl Card {
    fn new(details: Entity<Details>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let moves = cx.subscribe_in(&details, window, |this, details, Moved(occurrence), window, cx| {
            let now = details.read(cx);
            let (editable, elsewhere, known) = (now.editable, now.elsewhere, now.known.clone());
            let details = cx.new(|cx| Details::new(occurrence.clone(), editable, elsewhere, known, window, cx));
            *this = Self::new(details, window, cx);
            cx.notify();
        });
        Self { details, _moves: moves }
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.details.clone()
    }
}

/// A closer look at one event, with what can be done about it.
pub struct Details {
    occurrence: Occurrence,
    /// How it is by now, if somebody has changed it since. Not for one of many times, which can be gone altogether.
    now: Loaded<Option<Occurrence>>,
    /// Where to look, for something in the sky.
    sky: Option<Entity<SkyPicture>>,
    event: Loaded<Event>,
    /// What its guests know about it. Only for an event that the person can change.
    inviting: Option<Entity<Inviting>>,
    /// The part that invites guests by email is open.
    invites: bool,
    /// What programs of this home add to every event. Only for one that is in a calendar here.
    additions: Option<Entity<Additions>>,
    /// What people and the assistant have added to it.
    fields: Option<Entity<Fields>>,
    /// What people have to do because of it.
    tasks: Option<Entity<TasksOf>>,
    /// Files and whatever else belongs to it. Only for one that is in a calendar here.
    attachments: Option<Entity<AttachmentList>>,
    known: Known,
    editable: bool,
    /// The calendar is not what it was opened from.
    elsewhere: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Details {
    pub fn open(occurrence: Occurrence, editable: bool, known: Known, window: &mut Window, cx: &mut App) {
        Self::show(occurrence, editable, false, known, window, cx);
    }

    /// The same outside of the calendar, with the way there.
    pub fn open_from_elsewhere(occurrence: Occurrence, known: Known, window: &mut Window, cx: &mut App) {
        let editable = known.is_editable(&occurrence);
        Self::show(occurrence, editable, true, known, window, cx);
    }

    fn show(occurrence: Occurrence, editable: bool, elsewhere: bool, known: Known, window: &mut Window, cx: &mut App) {
        let title = occurrence.title.clone();
        let make = move |window: &mut Window, cx: &mut App| {
            let details = cx.new(|cx| Self::new(occurrence, editable, elsewhere, known, window, cx));
            cx.new(|cx| Card::new(details, window, cx))
        };
        open_beside(title, px(420.), make, window, cx);
    }

    fn new(
        occurrence: Occurrence,
        editable: bool,
        elsewhere: bool,
        known: Known,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let own = occurrence.event.filter(|_| editable);
        if let Some(id) = own {
            let call = move |session: Session| async move { session.event(id).await };
            Loaded::follow(cx, &["events", "contacts"], |this: &mut Self| &mut this.event, call);
        }
        if let Some(id) = own.filter(|_| occurrence.original.is_none()) {
            let find = Loaded::fetcher(
                |this: &mut Self| &mut this.now,
                move |session: Session| async move {
                    let day = session.event(id).await?.details.when.start().date();
                    // The clocks of the event can be on another day.
                    session.first_of(id, words::days_after(day, -1), 3).await
                },
            );
            on_change(cx, &["events"], move |_, cx| find(cx));
        }
        let inviting = own.map(|id| cx.new(|cx| Inviting::new(Some(id), &occurrence.guests, window, cx)));
        if let Some(inviting) = &inviting {
            cx.observe(inviting, |_, _, cx| cx.notify()).detach();
        }
        let sky = occurrence.sky.as_ref().map(|scene| cx.new(|_| SkyPicture::new(scene)));
        let day = occurrence.original.map(|original| original.date());
        let additions = occurrence.event.map(|event| additions("calendar.event", Some(event), day, cx));
        if let Some(additions) = &additions {
            cx.observe(additions, |_, _, cx| cx.notify()).detach();
        }
        let title = occurrence.title.clone();
        let fields = occurrence.event.map(|event| cx.new(|cx| Fields::new(event, title, cx).quiet()));
        if let Some(fields) = &fields {
            cx.observe(fields, |_, _, cx| cx.notify()).detach();
        }
        let tasks = source_of(&occurrence, &known.calendars).map(|source| TasksOf::new(source.thing, cx));
        let calendar = known.calendars.iter().find(|calendar| calendar.id == occurrence.calendar);
        let audience = occurrence.seen_by(calendar);
        let attachments = occurrence.event.map(|event| {
            let this = cx.weak_entity();
            let asks = move |then: Then, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.ask_what_to_change(then, window, cx));
            };
            AttachmentList::asking(Named::thing(event), audience, asks, cx)
        });
        if let Some(attachments) = &attachments {
            cx.observe(attachments, |_, _, cx| cx.notify()).detach();
        }
        Self {
            occurrence,
            now: Loaded::Loading,
            sky,
            additions,
            fields,
            tasks,
            attachments,
            event: Loaded::Loading,
            inviting,
            invites: false,
            known,
            editable,
            elsewhere,
            busy: false,
            trouble: None,
        }
    }

    /// Finds out what somebody means who attaches something or removes it: the event, or some times of one that repeats.
    fn ask_what_to_change(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.shown().event else { return };
        // Whoever can't change the event can still attach something to all of it.
        let Some(event) = self.event.ready().filter(|_| self.editable && self.repeats()).cloned() else {
            return then(save_to(Named::thing(id)), window, cx);
        };
        let then = RefCell::new(Some(then));
        let ask = move |this: &mut Self, scope, window: &mut Window, cx: &mut Context<Self>| {
            if let Some(then) = then.take() {
                then(this.save_with(event.clone(), scope, cx), window, cx);
            }
        };
        ask_which(&self.shown().title.clone(), Which::Attach, ask, window, cx);
    }

    /// Saves attachments along with the event, which can become two by that.
    fn save_with(&self, event: Event, scope: Scope, cx: &Context<Self>) -> Save {
        let (when, original) = (self.shown().when.clone(), self.shown().original);
        let (this, day) = (cx.weak_entity(), when.start().date());
        let details = EventDetails { when, ..event.details };
        Rc::new(move |attachments, cx| {
            let (this, undo, id) = (this.clone(), Uuid::now_v7(), event.id);
            let (version, details) = (event.version, details.clone());
            let edit = EditEvent { version, scope, original, undo: Some(undo), details, attachments };
            let session = Account::session(cx);
            let saved = online(cx, async move {
                let saved = session.change_event(id, &edit).await?;
                match saved.id == id {
                    true => Ok::<_, hub_client::Error>(None),
                    false => session.first_of(saved.id, words::days_after(day, -1), 3).await,
                }
            });
            cx.spawn(async move |cx| {
                if let Some(occurrence) = saved.await? {
                    let _ = this.update(cx, |_, cx| cx.emit(Moved(occurrence)));
                }
                let back: Back = Box::new(move |session| async move { session.undo_event_change(undo).await }.boxed());
                Ok(back)
            })
        })
    }

    fn shown(&self) -> &Occurrence {
        self.now.ready().and_then(Option::as_ref).unwrap_or(&self.occurrence)
    }

    fn repeats(&self) -> bool {
        self.shown().original.is_some()
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(event) = self.event.ready().cloned() else { return };
        let mut details = event.details.clone();
        // The form is about the occurrence that was clicked, and not about the first one.
        details.when = self.shown().when.clone();
        let (known, original) = (self.known.clone(), self.shown().original);
        Editor::open(details, Some((event, original)), known, window, cx);
        close_dialog(window, cx);
    }

    fn delete(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.busy, true) {
            return;
        }
        let (this, window) = (cx.weak_entity(), window.window_handle());
        let done = move |answer: Result<(), SharedString>, cx: &mut App| match answer {
            Ok(()) => drop(window.update(cx, |_, window, cx| close_dialog(window, cx))),
            Err(why) => {
                let _ = this.update(cx, |this, cx| {
                    (this.busy, this.trouble) = (false, Some(why));
                    cx.notify();
                });
            }
        };
        page::delete(self.shown(), scope, done, cx);
        cx.notify();
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        cx.ask_in(window, tasks::tick(&Account::session(cx), self.shown()), |this, answer, window, cx| {
            this.busy = false;
            match answer {
                Ok(()) => close_dialog(window, cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// The contacts who come, as they are now.
    fn who_comes(&self) -> &[Guest] {
        let now = self.event.ready().and_then(|event| event.details.guests.as_deref());
        now.unwrap_or(&self.shown().guests)
    }

    /// Each of the contacts with what they said, and what can be done about those who know something else.
    fn guests(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let guests = self.who_comes();
        let list = self.inviting.as_ref().and_then(|inviting| inviting.read(cx).list());
        let event = self.shown().event.filter(|_| self.editable);
        let outdated = list.and_then(|list| told::outdated(std::slice::from_ref(list)));
        if guests.is_empty() && outdated.is_none() {
            return None;
        }
        let rows: Vec<AnyElement> = guests
            .iter()
            .map(|guest| {
                let known = list.and_then(|list| list.guests.iter().find(|one| one.contact == guest.contact));
                guests::row(guest, known, event, cx)
            })
            .collect();
        let notice = event.zip(outdated).map(|(event, (names, is_cancelled))| {
            let is_one = names.len() == 1;
            let miss = match is_cancelled {
                true => format!("{} know they're no longer invited", if is_one { "doesn't" } else { "don't" }),
                false => told::not_known(list.map(std::slice::from_ref).unwrap_or_default(), is_one),
            };
            let day = self.shown().when.start().date();
            let tell = move |quietly: bool| {
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    inviting::tell(vec![event], TellGuests { quietly, ..TellGuests::default() }, None, day, cx);
                }
            };
            let send = if is_cancelled { "Send cancellation" } else { "Send update" };
            let send = Button::new("send-update", send).small().primary().on_click(tell(false));
            let leave = Button::new("leave-guests", "Don't send").small().on_click(tell(true));
            let buttons = div().flex().gap(px(8.)).pt(px(8.)).child(send).child(leave);
            let words = format!("{} {miss} yet.", listed(&names));
            div().pt(px(6.)).child(Notice::new(Tone::Caution, words).child(buttons))
        });
        let can_invite = self.inviting.as_ref().is_some_and(|inviting| inviting.read(cx).can_invite());
        let invite = (can_invite && !self.invites).then(|| {
            let button = Button::new("invite", "Invite by email").kind(Kind::Subtle).icon(Icon::Send);
            let button = button.on_click(cx.listener(|this, _, _, cx| {
                this.invites = true;
                if let Some(inviting) = &this.inviting {
                    inviting.update(cx, Inviting::decide);
                }
                cx.notify();
            }));
            div().flex().ml(-Button::EDGE).child(button)
        });
        let form = self.inviting.clone().filter(|_| can_invite && self.invites).map(|inviting| {
            let send = Button::new("send-invitations", "Send").primary().on_click(cx.listener(|this, _, _, cx| {
                let how = this.inviting.as_ref().and_then(|inviting| inviting.read(cx).how(cx));
                if let (Some(how), Some(event)) = (how, this.shown().event) {
                    let day = this.shown().when.start().date();
                    inviting::tell(vec![event], how, this.shown().meeting, day, cx);
                }
                this.invites = false;
                cx.notify();
            }));
            let cancel = Button::cancel("cancel-invitations").on_click(cx.listener(|this, _, _, cx| {
                this.invites = false;
                cx.notify();
            }));
            let buttons = div().flex().justify_end().gap(px(8.)).pt(px(10.)).child(cancel).child(send);
            div().flex().flex_col().pt(px(4.)).child(inviting).child(buttons)
        });
        let content = div()
            .flex()
            .flex_col()
            .children(rows)
            .child(smooth("guests-notice").children(notice))
            .child(smooth("invite-guests").children(invite).children(form));
        Some(content.into_any_element())
    }

    fn calendar(&self) -> Option<&Calendar> {
        self.known.calendars.iter().find(|calendar| calendar.id == self.shown().calendar)
    }

    /// When it is, beside its icon or its day as on a calendar on the wall.
    fn head(&self, cx: &Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let o = self.shown();
        let calendar = self.calendar();
        let icon = o.icon.as_ref().or_else(|| calendar?.details.icon.as_ref());
        let front = match icon {
            Some(icon) => Picture::new(icon).size(px(52.)).into_any_element(),
            None => {
                let leaf = Leaf::new(words::here(&o.when).start().date());
                let tint = calendar.map(|calendar| Tint::of(&calendar.details.color, &style));
                tint.iter().fold(leaf, Leaf::tint).into_any_element()
            }
        };
        let (day, time) = words::day_and_time(&o.when);
        let there = words::there(&o.when);
        let repeats = self.event.ready().and_then(|event| event.repeats.clone());
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_subtitle(&style).child(day))
            .children(time.map(|time| div().text_body(&style).text_color(c.text_secondary).child(time)))
            .children(there.map(|there| div().text_caption(&style).child(there)))
            .children(repeats.map(|repeats| div().text_caption(&style).child(repeats)));
        div().flex().items_center().gap(px(14.)).child(div().flex_none().child(front)).child(words)
    }

    fn facts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let line = |icon: Icon, content: AnyElement| {
            div()
                .flex()
                .gap(px(14.))
                .child(icon.size(px(16.)).mt(px(2.)).text_color(c.text_secondary))
                .child(div().flex_1().min_w_0().text_body(&style).child(content))
                .into_any_element()
        };
        let text = |text: String| div().child(text).into_any_element();
        let o = self.shown();
        let mut lines = vec![];
        if let Some(moment) = o.moment {
            let shown = self.known.zone.to_datetime(moment);
            lines.push(line(Icon::Moon, text(format!("At {}", region().time(shown.time())))));
        }
        if !o.location.is_empty() {
            let is_place = self.calendar().is_none_or(says_where);
            lines.push(line(if is_place { Icon::Place } else { Icon::Info }, text(o.location.clone())));
        }
        if let Some(chat) = o.meeting {
            let words = "Only people in the chat of this meeting can join it here.";
            let words = || div().text_caption(&style).text_color(c.text_secondary).child(words).into_any_element();
            let meeting = MeetingLink::planned(chat, cx).map_or_else(words, IntoElement::into_any_element);
            let content = div().flex().flex_col().gap(px(4.)).child("Video meeting").child(meeting);
            lines.push(line(Icon::Named("video-call"), content.into_any_element()));
        }
        if !o.people.is_empty() || !self.who_comes().is_empty() {
            let people: Vec<_> = o.people.iter().filter_map(|person| self.known.person(person.person)).collect();
            let people = people.into_iter().map(|person| {
                let key = format!("people:{}", person.id);
                div()
                    .id(SharedString::from(key.clone()))
                    .role(Role::Button)
                    .aria_label(person.name.clone())
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .pl(px(3.))
                    .pr(px(9.))
                    .py(px(2.))
                    .rounded_full()
                    .hover(|this| this.bg(c.subtle_hover))
                    .reachable(cx)
                    .on_click(move |_, window, cx| {
                        if let Some(thing) = thing(&key, cx) {
                            close_dialog(window, cx);
                            show(thing, cx);
                        }
                    })
                    .child(Avatar::new(person.name.clone()).of(person.id).size(LEAST_FACE))
                    .child(person.name)
                    .into_any_element()
            });
            let faces: Vec<AnyElement> = people.collect();
            // The first line of either stands beside the icon.
            let begins = if faces.is_empty() { px(-8.) } else { px(-6.) };
            let faces = (!faces.is_empty()).then(|| div().flex().flex_wrap().ml(px(-3.)).children(faces));
            let content = div().flex().flex_col().gap(px(4.)).mt(begins).children(faces).children(self.guests(cx));
            lines.push(line(Icon::People, content.into_any_element()));
        }
        if !o.reminders.is_empty() {
            let whole_days = matches!(o.when, When::Days { .. });
            let names: Vec<_> = o.reminders.iter().map(|minutes| reminder(*minutes, whole_days)).collect();
            lines.push(line(Icon::Bell, text(names.join(", "))));
        }
        let notes = self.event.ready().map_or(&o.notes, |event| &event.details.notes);
        if !notes.is_empty() {
            lines.push(line(Icon::Notes, text(notes.clone())));
        }
        if let Some(list) = self.attachments.clone().filter(|list| !list.read(cx).is_missing(cx)) {
            lines.push(line(Icon::Attach, div().mt(px(-6.)).child(list).into_any_element()));
        }
        if let Some((tasks, source)) = self.tasks.as_ref().zip(source_of(o, &self.known.calendars)) {
            let tasks = TasksOf::lines(tasks, |_| true, cx);
            // Its words begin where those of the others do.
            let add = div().flex().ml(-Button::EDGE).child(add_to_do_button(source, o.title.clone()));
            let begins = if tasks.is_empty() { px(-7.) } else { px(0.) };
            let content = div().flex().flex_col().gap(px(6.)).mt(begins).children(tasks).child(add);
            lines.push(line(Icon::Named("chores"), content.into_any_element()));
        }
        if let Some(calendar) = self.known.calendars.iter().find(|calendar| calendar.id == o.calendar) {
            let dot = div().size(px(10.)).rounded_full().bg(Tint::of(&calendar.details.color, &style).plain);
            let name = calendar.details.name.clone();
            // What nobody can open is there because of its calendar.
            let which = Named::thing(o.event.unwrap_or(calendar.id));
            let who = match &calendar.details.content {
                CalendarContent::Shared { home, .. } => {
                    let from = format!("Shared by {}", OtherHomes::name(*home, cx));
                    div().text_caption(&style).child(from).into_any_element()
                }
                _ => AccessChip::new("event-access", which, o.seen_by(Some(calendar))).into_any_element(),
            };
            let content = div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(5.))
                .child(div().flex().items_center().gap(px(8.)).child(dot).child(name))
                .child(who);
            lines.push(line(Icon::Calendar, content.into_any_element()));
        }
        lines
    }
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let facts = self.facts(cx);
        let calendar = self.calendar();
        let buttons = if self.editable {
            let ready = self.event.ready().is_some();
            let delete = Button::new("delete", "Delete").kind(Kind::Danger).busy(self.busy).on_click(cx.listener(
                |this, _, window, cx| {
                    if !this.repeats() {
                        return this.delete(Scope::All, window, cx);
                    }
                    let title = this.shown().title.clone();
                    let then = |this: &mut Self, scope, window: &mut Window, cx: &mut Context<Self>| {
                        this.delete(scope, window, cx);
                    };
                    ask_which(&title, Which::Delete, then, window, cx);
                },
            ));
            // Only one button is the main one, and while somebody writes an invitation that's the one which sends it.
            let edit = Button::new("edit", "Edit")
                .when(!self.invites, Button::primary)
                .disabled(!ready)
                .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx)));
            let close = Button::new("close", "Close").on_click(|_, window, cx| close_dialog(window, cx));
            dialog_buttons(edit, close, Some(delete.into_any_element()), cx).into_any_element()
        } else {
            let close = Button::new("close", "Close").on_click(|_, window, cx| close_dialog(window, cx));
            let screen = calendar.and_then(|calendar| {
                let screen = screen_of(calendar);
                let is_weather =
                    matches!(&calendar.details.content, CalendarContent::Provided { by, .. } if by == WEATHER);
                // Calendars of the weather are named after places, and there is one page for all of them.
                let name =
                    if is_weather { "Weather".to_owned() } else { screen.map(|_| calendar.details.name.clone())? };
                let open = Button::new("screen", format!("Open {name}")).on_click(move |_, window, cx| {
                    close_dialog(window, cx);
                    match screen {
                        Some(screen) => go_to_screen(screen, cx),
                        None => go_to(WEATHER, cx),
                    }
                });
                Some(open.into_any_element())
            });
            match done(self.shown()).filter(|_| self.shown().check.is_some()) {
                Some(done) => {
                    let words = if done { "Mark as not done" } else { "Mark as done" };
                    let tick = Button::new("tick", words)
                        .primary()
                        .busy(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.tick(window, cx)));
                    dialog_buttons(tick, close, screen, cx).into_any_element()
                }
                None => dialog_buttons(close, div(), screen, cx).into_any_element(),
            }
        };
        let whole = div().id("event-details");
        let whole = match &self.attachments {
            Some(attachments) => AttachmentList::takes_drops(attachments, whole, cx),
            None => whole,
        };
        whole
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(self.sky.clone())
            .child(self.head(cx))
            .children(facts)
            .children(self.additions.clone().filter(|additions| !additions.read(cx).is_empty(cx)).map(|additions| {
                // Under the words of the facts, which have an icon before them.
                div().pl(px(30.)).child(additions)
            }))
            .children(self.fields.clone().filter(|fields| !fields.read(cx).is_empty()))
            .when(self.elsewhere, |this| {
                let day = self.shown().when.start().date();
                this.child(div().flex().child(
                    Button::new("in-calendar", "Show in calendar").icon(Icon::Calendar).on_click(
                        move |_, window, cx| {
                            show_day(day, cx);
                            close_dialog(window, cx);
                        },
                    ),
                ))
            })
            .child(
                smooth("trouble")
                    .in_gap(px(14.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(buttons)
    }
}

/// What is about to happen to an event that repeats.
pub enum Which {
    Delete,
    Edit,
    /// Something is attached to it, or removed.
    Attach,
    /// It is at this time from now on.
    Move(When),
}

/// Asks which occurrences of it that is for.
pub fn ask_which<V: 'static>(
    title: &str,
    to: Which,
    then: impl Fn(&mut V, Scope, &mut Window, &mut Context<V>) + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    const SCOPES: [Scope; 3] = [Scope::This, Scope::ThisAndLater, Scope::All];
    const WAYS: [&str; 3] = ["This event", "This and following events", "All events"];
    let (title, words) = match &to {
        Which::Delete => {
            (format!("Delete “{title}”?"), "This event repeats. Which events do you want to delete?".into())
        }
        Which::Edit => (format!("Edit “{title}”?"), "This event repeats. Which events do you want to edit?".into()),
        Which::Attach => (
            format!("Change the attachments of “{title}”?"),
            "This event repeats. Which events do you want to change?".into(),
        ),
        Which::Move(when) => {
            let when = words::when(when);
            (
                format!("Move “{title}”?"),
                format!("New time: {when}. This event repeats. Which events do you want to move?"),
            )
        }
    };
    let (this, place) = (cx.weak_entity(), window.window_handle());
    let then = move |index: usize, cx: &mut App| {
        let _ = place.update(cx, |_, window, cx| this.update(cx, |this, cx| then(this, SCOPES[index], window, cx)));
    };
    Sure::which(title, words, (&WAYS, matches!(to, Which::Delete)), then, window, cx);
}
