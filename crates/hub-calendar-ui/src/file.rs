//! A calendar file or the link of a calendar that somebody opened in another program. They see what is in it and choose a
//! calendar before anything is added.

use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, SharedString, Window, div, px};
use hub_app::{Account, Handed, HandedKind, Handles, did_not_work, failure, go_to_and, online};
use hub_client::protocol::calendar::*;
use hub_ui::{
    ActiveStyle, Button, Choice, Icon, Notice, Scrolls, StyledText, Tone, close_dialog, dialog_buttons, dialog_content,
    high, open_dialog, smooth,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    CALENDAR,
    editor::as_option,
    page::{CalendarPage, show_day},
    tint::Tint,
    words,
};

pub const HANDLES: &[Handles] = &[
    Handles {
        kinds: &[HandedKind::File("ics", "Calendar file")],
        icon: Icon::Calendar,
        name: "Calendar files",
        about: "Shows the events, and adds them to a calendar you choose",
        open,
        is_ready: |_| true,
    },
    Handles {
        kinds: &[HandedKind::Link("webcal"), HandedKind::Link("webcals")],
        icon: Icon::Link,
        name: "Calendar links",
        about: "Subscribes to a calendar on the web",
        open,
        is_ready: |_| true,
    },
];

fn open(handed: Handed, cx: &mut App) {
    match handed {
        Handed::File(path) => look_into(path, cx),
        Handed::Link(link) => {
            let follow = move |window: &mut Window, cx: &mut App| {
                CalendarPage::of(window, cx).update(cx, |page, cx| page.follow(link, window, cx));
            };
            go_to_and(CALENDAR.id, follow, cx);
        }
    }
}

fn look_into(path: PathBuf, cx: &mut App) {
    let session = Account::session(cx);
    let looked = online(cx, async move {
        // Old programs do not always write UTF-8.
        let text = String::from_utf8_lossy(&tokio::fs::read(&path).await?).into_owned();
        let file = session.look_into_events(&text).await?;
        Ok((text, file, session.calendars().await?))
    });
    cx.spawn(async move |cx| {
        let looked = looked.await;
        cx.update(|cx| match looked {
            Ok((text, file, calendars)) => {
                go_to_and(CALENDAR.id, |w, cx| Import::ask(text, file, calendars, w, cx), cx)
            }
            Err(error) => did_not_work("Couldn't open the calendar file.", &error, cx),
        });
    })
    .detach();
}

/// Asks which calendar the events of a file go into.
struct Import {
    text: String,
    file: CalendarFile,
    /// Those that take events.
    calendars: Vec<Calendar>,
    calendar: Option<Uuid>,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Import {
    fn ask(text: String, file: CalendarFile, calendars: Vec<Calendar>, window: &mut Window, cx: &mut App) {
        let calendars: Vec<_> = calendars.into_iter().filter(|one| one.details.content.can_change()).collect();
        // The same one as for a new event, once the page knows it.
        let usual = CalendarPage::of(window, cx).read(cx).default_calendar();
        let calendar = usual.or_else(|| calendars.first().map(|calendar| calendar.id));
        let title = if file.count == 1 { "Add event" } else { "Import events" };
        let make = move |_: &mut Window, cx: &mut App| {
            cx.new(|_| Self { text, file, calendars, calendar, busy: false, trouble: None })
        };
        open_dialog(title, px(460.), make, window, cx);
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(calendar) = self.calendar.filter(|_| !self.busy) else { return };
        (self.busy, self.trouble) = (true, None);
        let (session, text) = (Account::session(cx), self.text.clone());
        let imported = online(cx, async move { session.import_events(calendar, &text).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = imported.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => {
                        // The next one of them, or the last if all are over.
                        let now = ZonedDateTime::now().datetime();
                        let mut starts = this.file.events.iter().map(|event| words::here(&event.when).start());
                        let day = starts.clone().find(|start| *start >= now).or_else(|| starts.next_back());
                        close_dialog(window, cx);
                        if let Some(day) = day {
                            show_day(day.date(), cx);
                        }
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn event(&self, event: &EventDetails, color: gpui_kit::Hsla, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let when = words::when(&event.when);
        let title = if event.title.trim().is_empty() { "No title".into() } else { event.title.clone() };
        let place = Some(event.location.trim()).filter(|place| !place.is_empty());
        div()
            .flex()
            .gap(px(10.))
            .child(div().flex_none().w(px(4.)).rounded(px(2.)).bg(color))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).truncate().child(title))
                    .child(div().text_caption(&style).text_color(c.text_secondary).child(when))
                    .children(place.map(|place| {
                        div().text_caption(&style).text_color(c.text_secondary).truncate().child(place.to_owned())
                    })),
            )
            .when(event.repeat.is_some(), |this| {
                this.child(Icon::Repeat.size(px(16.)).flex_none().text_color(c.text_secondary))
            })
    }
}

impl Render for Import {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let is_one = self.file.count == 1;
        let chosen = self.calendars.iter().find(|calendar| Some(calendar.id) == self.calendar);
        let color = chosen.map_or(c.accent, |calendar| Tint::of(&calendar.details.color, &style).plain);
        let options = self.calendars.iter().map(|calendar| as_option(calendar, cx)).collect();
        let selected = self.calendars.iter().position(|calendar| Some(calendar.id) == self.calendar);
        let pick = cx.listener(|this, index: &usize, _, cx| {
            this.calendar = this.calendars.get(*index).map(|calendar| calendar.id);
            cx.notify();
        });
        let events: Vec<_> = self.file.events.iter().map(|event| self.event(event, color, cx)).collect();
        let more = self.file.count - self.file.events.len();
        let note = |words: String| div().text_caption(&style).text_color(c.text_secondary).child(words);
        let skipped = match self.file.skipped {
            0 => None,
            1 => Some("1 event couldn't be read.".to_owned()),
            many => Some(format!("{many} events couldn't be read.")),
        };
        let nothing = (self.file.count == 0).then(|| note("There are no events in this file.".into()));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(nothing)
            .when(!is_one && self.file.count > 0, |this| {
                let name = self.file.name.as_deref().map(|name| format!(" from {name}")).unwrap_or_default();
                this.child(div().text_body(&style).child(format!("{} events{name}", self.file.count)))
            })
            .child(
                div()
                    .id("events")
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .max_h(high(320.))
                    .scrolls()
                    .children(events)
                    .when(more > 0, |this| this.child(note(format!("And {more} more")))),
            )
            .children(skipped.map(note))
            .when(self.file.count > 0, |this| {
                this.child(
                    Choice::new("calendar", options, selected)
                        .label("Calendar")
                        .on_pick(move |index, window, cx| pick(&index, window, cx)),
                )
            })
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            );
        let add = Button::new("add", if is_one { "Add" } else { "Import" })
            .primary()
            .busy(self.busy)
            .disabled(self.file.count == 0)
            .needs(self.calendar.is_none().then_some("Select a calendar"))
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div().flex().flex_col().child(dialog_content(content, window, cx)).child(dialog_buttons(add, cancel, None, cx))
    }
}
