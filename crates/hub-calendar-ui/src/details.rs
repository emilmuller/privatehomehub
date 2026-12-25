use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Entity, Role, SharedString, WeakEntity, Window, div, px};
use hub_app::{Account, Loaded, OtherHomes, failure, go_to_screen, gone, online, seen_by_whom, show, thing};
use hub_astronomy_ui::SkyPicture;
use hub_calls_ui::MeetingLink;
use hub_client::protocol::{Audience, calendar::*, homes::CALENDARS};
use hub_elements_ui::{Additions, additions};
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, Kind, Notice, Picture, StyledText, Tone, close_dialog, dialog_buttons,
    open_beside, open_dialog, region, smooth,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    editor::{Editor, reminder},
    guests,
    page::{CalendarPage, Known, show_day},
    tasks,
    tint::Tint,
    words,
};

/// A closer look at one event, with what can be done about it.
pub struct Details {
    occurrence: Occurrence,
    /// Where to look, for something in the sky.
    sky: Option<Entity<SkyPicture>>,
    event: Loaded<Event>,
    /// What programs of this home add to every event. Only for one that is in a calendar here.
    additions: Option<Entity<Additions>>,
    known: Known,
    editable: bool,
    /// The calendar is not what it was opened from.
    elsewhere: bool,
    /// Asks which ones to delete.
    deleting: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Details {
    pub fn open(occurrence: Occurrence, editable: bool, known: Known, window: &mut Window, cx: &mut App) {
        Self::show(occurrence, editable, false, false, known, window, cx);
    }

    /// The same outside of the calendar, with the way there.
    pub fn open_from_elsewhere(occurrence: Occurrence, known: Known, window: &mut Window, cx: &mut App) {
        let editable = known.is_editable(&occurrence);
        Self::show(occurrence, editable, false, true, known, window, cx);
    }

    /// Asks which ones of a repeating event should go.
    pub fn open_to_delete(occurrence: Occurrence, known: Known, window: &mut Window, cx: &mut App) {
        Self::show(occurrence, true, true, false, known, window, cx);
    }

    fn show(
        occurrence: Occurrence,
        editable: bool,
        deleting: bool,
        elsewhere: bool,
        known: Known,
        window: &mut Window,
        cx: &mut App,
    ) {
        let title = occurrence.title.clone();
        let make = move |cx: &mut Context<Self>| {
            if editable && let Some(id) = occurrence.event {
                let session = Account::session(cx);
                Loaded::fetch(cx, |this: &mut Self| &mut this.event, async move { session.event(id).await });
            }
            let sky = occurrence.sky.as_ref().map(|scene| cx.new(|_| SkyPicture::new(scene)));
            let day = occurrence.original.map(|original| original.date());
            let additions = occurrence.event.map(|event| additions("calendar.event", Some(event), day, cx));
            if let Some(additions) = &additions {
                cx.observe(additions, |_, _, cx| cx.notify()).detach();
            }
            Self {
                occurrence,
                sky,
                additions,
                event: Loaded::Loading,
                known,
                editable,
                deleting,
                elsewhere,
                busy: false,
                trouble: None,
            }
        };
        open_beside(title, px(420.), |_, cx| cx.new(make), window, cx);
    }

    fn repeats(&self) -> bool {
        self.occurrence.original.is_some()
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(event) = self.event.ready().cloned() else { return };
        let mut details = event.details.clone();
        // The form is about the occurrence that was clicked, and not about the first one.
        details.when = self.occurrence.when.clone();
        let (known, original) = (self.known.clone(), self.occurrence.original);
        Editor::open(details, Some((event, original)), known, window, cx);
        close_dialog(window, cx);
    }

    fn delete(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.occurrence.event.filter(|_| !self.busy) else { return };
        self.busy = true;
        let undo = Uuid::now_v7();
        let delete = DeleteEvent { scope, original: self.occurrence.original, undo: Some(undo) };
        let session = Account::session(cx);
        let call = online(cx, async move { session.delete_event(id, &delete).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => {
                        let words = format!("Deleted {}", this.occurrence.title);
                        gone(words, move |session| async move { session.undo_event_change(undo).await }, cx);
                        close_dialog(window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        let call = online(cx, tasks::tick(&Account::session(cx), &self.occurrence));
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => close_dialog(window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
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
        let o = &self.occurrence;
        let mut lines = vec![line(Icon::Clock, text(words::when(&o.when, self.known.today)))];
        if let Some(moment) = o.moment {
            let shown = self.known.zone.to_datetime(moment);
            lines.push(line(Icon::Moon, text(format!("At {}", region().time(shown.time())))));
        }
        if let Some(repeats) = self.event.ready().and_then(|event| event.repeats.clone()) {
            lines.push(line(Icon::Repeat, text(repeats)));
        }
        if !o.location.is_empty() {
            lines.push(line(Icon::Place, text(o.location.clone())));
        }
        if let Some(chat) = o.meeting {
            let words = "Only people in the chat of this meeting can join it here.";
            let words = || div().text_caption(&style).text_color(c.text_secondary).child(words).into_any_element();
            let meeting = MeetingLink::planned(chat, cx).map_or_else(words, IntoElement::into_any_element);
            let content = div().flex().flex_col().gap(px(4.)).child("Video meeting").child(meeting);
            lines.push(line(Icon::Named("video-call"), content.into_any_element()));
        }
        if !o.people.is_empty() || !o.guests.is_empty() {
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
                    .on_click(move |_, window, cx| {
                        if let Some(thing) = thing(&key, cx) {
                            close_dialog(window, cx);
                            show(thing, cx);
                        }
                    })
                    .child(Avatar::new(person.name.clone()).of(person.id).size(px(22.)))
                    .child(person.name)
                    .into_any_element()
            });
            let guests = o.guests.iter().map(|guest| {
                let chip = guests::chip(guest, 22., cx).gap(px(7.)).pl(px(3.)).pr(px(9.)).py(px(2.));
                let Some(way) = guests::way_to(guest, cx) else { return chip.into_any_element() };
                let open = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    close_dialog(window, cx);
                    way(window, cx);
                };
                chip.role(Role::Button)
                    .aria_label(guest.name.clone())
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(open)
                    .into_any_element()
            });
            let all: Vec<AnyElement> = people.chain(guests).collect();
            let content = div().flex().flex_wrap().ml(px(-3.)).mt(px(-3.)).children(all);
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
        if let Some(calendar) = self.known.calendars.iter().find(|calendar| calendar.id == o.calendar) {
            let dot = div().size(px(10.)).rounded_full().bg(Tint::of(&calendar.details.color, &style).solid);
            let name = calendar.details.name.clone();
            let who = match (&calendar.details.content, o.audience.unwrap_or(calendar.audience)) {
                (CalendarContent::Shared { home, .. }, _) => format!("Shared by {}", OtherHomes::name(*home, cx)),
                (_, Audience::Private) => "Private".into(),
                (_, Audience::Home) => "Visible to everyone at home".into(),
                (_, circle) => format!("Visible to: {}", seen_by_whom(circle, cx)),
            };
            let seen = OtherHomes::who_see(CALENDARS, calendar.id, cx);
            let who = if seen.is_empty() || o.audience.is_some() {
                who
            } else {
                format!("{who}. Shared with {}", seen.join(", "))
            };
            let content = div()
                .child(div().flex().items_center().gap(px(8.)).child(dot).child(name))
                .child(div().text_caption(&style).child(who));
            lines.push(line(Icon::Calendar, content.into_any_element()));
        }
        lines
    }
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let facts = self.facts(cx);
        let calendar = self.known.calendars.iter().find(|calendar| calendar.id == self.occurrence.calendar);
        let icon = self.occurrence.icon.as_ref().or_else(|| calendar?.details.icon.as_ref());
        let icon = icon.map(|icon| Picture::new(icon).size(px(52.)));
        let buttons = if self.deleting {
            let labels = ["This event", "This and following events", "All events"];
            which("Delete repeating event", labels, Kind::Danger, self.busy, cx, |this, scope, window, cx| {
                this.delete(scope, window, cx);
            })
        } else if self.editable {
            let ready = self.event.ready().is_some();
            let delete =
                Button::new("delete", "Delete").icon(Icon::Delete).kind(Kind::Danger).busy(self.busy).on_click(
                    cx.listener(|this, _, window, cx| {
                        if this.repeats() {
                            this.deleting = true;
                            cx.notify();
                        } else {
                            this.delete(Scope::All, window, cx);
                        }
                    }),
                );
            let edit = Button::new("edit", "Edit")
                .primary()
                .icon(Icon::Edit)
                .disabled(!ready)
                .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx)));
            let close = Button::new("close", "Close").on_click(|_, window, cx| close_dialog(window, cx));
            dialog_buttons(edit, close, Some(delete.into_any_element()), cx).into_any_element()
        } else {
            let close = Button::new("close", "Close").on_click(|_, window, cx| close_dialog(window, cx));
            let screen =
                calendar.and_then(|calendar| Some((calendar.details.name.clone(), tasks::screen_of(calendar)?)));
            let screen = screen.map(|(name, screen)| {
                let open = Button::new("screen", format!("Open {name}")).icon(Icon::Window);
                let open = open.on_click(move |_, window, cx| {
                    close_dialog(window, cx);
                    go_to_screen(screen, cx);
                });
                open.into_any_element()
            });
            match tasks::done(&self.occurrence).filter(|_| self.occurrence.check.is_some()) {
                Some(done) => {
                    let words = if done { "Mark as not done" } else { "Mark as done" };
                    let tick = Button::new("tick", words)
                        .primary()
                        .icon(Icon::Check)
                        .busy(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.tick(window, cx)));
                    dialog_buttons(tick, close, screen, cx).into_any_element()
                }
                None => dialog_buttons(close, div(), screen, cx).into_any_element(),
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(icon.filter(|_| self.sky.is_none()))
            .children(self.sky.clone())
            .children(facts)
            .children(self.additions.clone().filter(|additions| !additions.read(cx).is_empty(cx)).map(|additions| {
                // Under the words of the facts, which have an icon before them.
                div().pl(px(30.)).child(additions)
            }))
            .when(self.elsewhere && !self.deleting, |this| {
                let day = self.occurrence.when.start().date();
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

/// Asks which occurrences of a repeating event a change is for.
pub fn which<V: 'static>(
    question: &'static str,
    labels: [&'static str; 3],
    kind: Kind,
    busy: bool,
    cx: &mut Context<V>,
    on_pick: impl Fn(&mut V, Scope, &mut Window, &mut Context<V>) + Copy + 'static,
) -> AnyElement {
    let style = cx.style();
    let scopes = [Scope::This, Scope::ThisAndLater, Scope::All];
    let buttons = labels.into_iter().zip(scopes).map(|(label, scope)| {
        Button::new(label, label)
            .kind(kind)
            .disabled(busy)
            .on_click(cx.listener(move |this, _, window, cx| on_pick(this, scope, window, cx)))
            .into_any_element()
    });
    let buttons: Vec<_> = buttons.collect();
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .pt(px(6.))
        .child(div().text_strong(&style).child(question))
        .child(div().flex().flex_wrap().gap(px(8.)).children(buttons))
        .into_any_element()
}

/// Asked after a repeating event was dragged somewhere else.
struct Move {
    moved: Occurrence,
    when: When,
    page: WeakEntity<CalendarPage>,
}

pub fn ask_which_to_move(
    moved: Occurrence,
    when: When,
    page: WeakEntity<CalendarPage>,
    window: &mut Window,
    cx: &mut App,
) {
    let longer_or_shorter = moved.when.start() == when.start();
    let title = format!("{} {}", if longer_or_shorter { "Edit" } else { "Move" }, moved.title);
    open_dialog(title, px(440.), |_, cx| cx.new(|_| Move { moved, when, page }), window, cx);
}

impl Render for Move {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let labels = ["This event", "This and following events", "All events"];
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_body(&style)
                    .child(format!("New time: {}", words::when(&self.when, ZonedDateTime::now().date()))),
            )
            .child(which("Edit repeating event", labels, Kind::Standard, false, cx, |this, scope, window, cx| {
                let (moved, when) = (this.moved.clone(), this.when.clone());
                let _ = this.page.update(cx, |page, cx| page.save_move(moved, when, scope, cx));
                close_dialog(window, cx);
            }))
    }
}
