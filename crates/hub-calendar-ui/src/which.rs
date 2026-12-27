//! Which calendars of an account somebody sees here.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, EventEmitter, SharedString, Task, Window, div, px};
use hub_accounts_ui::{Enter, PartSettings};
use hub_app::{Account, Loaded, online, visible_to};
use hub_client::{
    Error,
    protocol::{Audience, accounts::ConnectedAccount, calendar::*},
};
use hub_ui::{ActiveStyle, Icon, Notice, Reachable as _, StyledText, Tone, high, motion::Appears};
use uuid::Uuid;

use crate::tint::Tint;

pub struct Which {
    account: Uuid,
    found: Loaded<AccountCalendars>,
    /// What somebody changed about it, by address.
    changed: Vec<(String, bool)>,
    /// Whether nothing of the account was here before, so that they most likely want all of it.
    is_new: bool,
    /// Who sees the ones that come now.
    audience: Audience,
}

impl EventEmitter<Enter> for Which {}

impl Which {
    pub fn new(account: &ConnectedAccount, is_new: bool, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let (session, id) = (Account::session(cx), account.id);
        Loaded::fetch(cx, |this: &mut Self| &mut this.found, async move { session.calendars_in(id).await });
        // Somebody's own account is their own business until they say otherwise.
        Self { account: id, found: Loaded::Loading, changed: vec![], is_new, audience: Audience::OF_NEW }
    }

    fn is_picked(&self, calendar: &OutsideCalendar) -> bool {
        let changed = self.changed.iter().find(|(address, _)| *address == calendar.address);
        changed.map_or(self.is_new || calendar.calendar.is_some(), |(_, is_picked)| *is_picked)
    }

    fn turn(&mut self, calendar: &OutsideCalendar, cx: &mut Context<Self>) {
        let is_picked = !self.is_picked(calendar);
        self.changed.retain(|(address, _)| *address != calendar.address);
        self.changed.push((calendar.address.clone(), is_picked));
        cx.notify();
    }

    /// Those that come, and those that go.
    fn news(&self) -> (Vec<String>, Vec<Uuid>) {
        let calendars = self.found.ready().map(|found| &found.calendars[..]).unwrap_or_default();
        let picked = |calendar: &&OutsideCalendar| self.is_picked(calendar);
        let come = calendars.iter().filter(|calendar| calendar.calendar.is_none()).filter(picked);
        let go = calendars.iter().filter(|calendar| !picked(calendar)).filter_map(|calendar| calendar.calendar);
        (come.map(|calendar| calendar.address.clone()).collect(), go.collect())
    }

    fn line(&self, index: usize, calendar: &OutsideCalendar, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let is_picked = self.is_picked(calendar);
        let tint = Tint::of(&calendar.color, &style);
        let about = match (calendar.calendar.is_some(), is_picked, calendar.can_write) {
            (true, false, _) => Some("Will be removed here"),
            (_, _, false) => Some("Read-only"),
            _ => None,
        };
        let known = calendar.clone();
        div()
            .id(SharedString::from(calendar.address.clone()))
            .flex()
            .items_center()
            .gap(px(12.))
            .h(high(40.))
            .px(px(10.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(style.colors.subtle_hover))
            .as_button(calendar.name.clone(), cx)
            .aria_selected(is_picked)
            .on_click(cx.listener(move |this, _, _, cx| this.turn(&known, cx)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(18.))
                    .rounded(px(5.))
                    .border_2()
                    .border_color(tint.plain)
                    .when(is_picked, |this| {
                        this.bg(tint.plain).child(Icon::Check.size(px(12.)).text_color(tint.on_plain))
                    }),
            )
            .child(div().flex_1().min_w_0().truncate().text_body(&style).child(calendar.name.clone()))
            .children(about.map(|about| div().flex_none().text_caption(&style).child(about)))
            .appears(("found", index))
            .into_any_element()
    }
}

impl PartSettings for Which {
    fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<(), Error>> {
        let ((addresses, gone), audience) = (self.news(), self.audience);
        let (session, account) = (Account::session(cx), self.account);
        online(cx, async move {
            for calendar in gone {
                session.delete_calendar(calendar).await?;
            }
            if !addresses.is_empty() {
                session.connect_calendars(account, &ConnectCalendars { audience, addresses }).await?;
            }
            Ok(())
        })
    }
}

impl Render for Which {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let found = match &self.found {
            Loaded::Ready(found) => found.clone(),
            waiting => return waiting.show(cx, |_| div().into_any_element()),
        };
        let (come, _) = self.news();
        let lines: Vec<_> =
            found.calendars.iter().enumerate().map(|(index, calendar)| self.line(index, calendar, cx)).collect();
        let pick = cx.listener(|this, audience: &Audience, _, cx| {
            this.audience = *audience;
            cx.notify();
        });
        let who = (!come.is_empty()).then(|| {
            visible_to("audience", self.audience, cx, move |audience, window, cx| pick(&audience, window, cx))
                .width(px(190.))
        });
        let nothing = (lines.is_empty() && found.problem.is_none())
            .then(|| div().text_caption(&cx.style()).child("This account has no calendars."));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(found.problem.map(|words| Notice::new(Tone::Caution, words)))
            .children(nothing)
            .child(div().flex().flex_col().children(lines))
            .children(who.map(|who| div().flex().child(who)))
            .into_any_element()
    }
}
