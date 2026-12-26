//! What somebody agrees to with a mail, and where it goes in their calendar.

use hub_calendar_ui::{Tint, when as said_when};
use hub_client::protocol::calendar::{Calendar, CalendarContent};
use jiff::ZonedDateTime;

use super::*;

impl Composer {
    /// Has the assistant write a reply that somebody chose, with what they agree to in it.
    pub fn take(&mut self, idea: &ReplyIdea, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.before(cx);
        self.draft.content.event.clone_from(&idea.event);
        self.look_for_calendars(cx);
        self.have_written(&idea.says, before, window, cx);
    }

    /// Whose calendars they are is only asked once there is something to put into one.
    pub(super) fn look_for_calendars(&mut self, cx: &mut Context<Self>) {
        if self.draft.content.event.is_none() || !self.calendars.is_empty() {
            return;
        }
        let session = Account::session(cx);
        let answer = online(cx, async move { session.calendars().await });
        cx.spawn(async move |this, cx| {
            let Ok(calendars) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.calendars = calendars;
                this.calendars.retain(|calendar| calendar.details.content == CalendarContent::Events);
                cx.notify();
            });
        })
        .detach();
    }

    fn change_event(&mut self, change: impl FnOnce(&mut Option<EventDetails>), cx: &mut Context<Self>) {
        change(&mut self.draft.content.event);
        self.save_soon(cx);
        cx.notify();
    }

    /// What a mail says to an invitation besides its words, which only another answer to the invitation changes.
    pub(super) fn answers(&self, cx: &App) -> Option<AnyElement> {
        let answer = self.draft.content.answer?;
        let style = cx.style();
        let line = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_caption(&style)
            .child(Icon::Calendar.size(px(15.)).flex_none().text_color(style.colors.accent_text))
            .child(format!("Your reply to the invitation: {}", answer.name()));
        Some(line.into_any_element())
    }

    pub(super) fn event(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let event = self.draft.content.event.as_ref()?;
        let style = cx.style();
        let c = &style.colors;
        let tint = |calendar: &Calendar| Tint::of(&calendar.details.color, &style).plain;
        let its = self.calendars.iter().find(|calendar| calendar.id == event.calendar);
        let calendar = its.map(|its| {
            let options = self.calendars.iter().map(|one| Picked::from(one.details.name.clone()).color(tint(one)));
            let ids: Vec<Uuid> = self.calendars.iter().map(|one| one.id).collect();
            let this = cx.weak_entity();
            let button = Button::new("event-calendar", its.details.name.clone()).kind(Kind::Subtle).opens_menu();
            menu("event-calendar-menu", button, Anchor::TopRight, options.collect(), move |index, _, cx| {
                let calendar = ids[index];
                let _ = this.update(cx, |this, cx| {
                    let change = |event: &mut Option<EventDetails>| {
                        if let Some(event) = event {
                            event.calendar = calendar;
                        }
                    };
                    this.change_event(change, cx);
                });
            })
        });
        let remove = Button::icon_only("no-event", Icon::Close, "Don't add to calendar")
            .small()
            .on_click(cx.listener(|this, _, _, cx| this.change_event(|event| *event = None, cx)));
        let when = said_when(&event.when, ZonedDateTime::now().date());
        let line = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(14.))
            .pr(px(8.))
            .py(px(9.))
            .rounded(px(12.))
            .bg(c.control)
            .border_1()
            .border_color(c.control_border)
            .child(
                Icon::Calendar
                    .size(px(18.))
                    .flex_none()
                    .text_color(its.map_or(c.accent_text, |its| Tint::of(&its.details.color, &style).text)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).truncate().child(event.title.clone()))
                    .child(div().text_caption(&style).child(format!("{when} · added when you send"))),
            )
            .children(calendar)
            .child(remove);
        Some(line.into_any_element())
    }
}
