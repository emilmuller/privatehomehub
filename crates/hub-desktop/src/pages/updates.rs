use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, SharedString, Window, div, px};
use hub_app::{
    Account, Loaded, Section, failure, online,
    words::{ago, capital, size},
};
use hub_client::{
    Error, Session,
    protocol::{
        Role,
        updates::{Doing, LastUpdate, NewVersion as NewHub, UPDATES as TOPIC, Updates as Hub},
    },
};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Notice, StyledText, Tone, page, progress_ring, row, share_ring, smooth, switch,
};
use jiff::{Timestamp, tz::TimeZone};

use crate::updates::{self, NewVersion};

pub const UPDATES: Section =
    Section::new("updates", "Updates", Icon::Refresh, |_, cx| cx.new(Updates::new).into()).setting();

/// The versions of the hub and of this app. They change by themselves, so this is mostly to see that all is well.
pub struct Updates {
    /// Only the owner decides about the hub.
    hub: Loaded<Hub>,
    asking: bool,
    trouble: Option<SharedString>,
}

impl Updates {
    fn new(cx: &mut Context<Self>) -> Self {
        updates::on_news(cx);
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        if is_owner(cx) {
            Loaded::follow(
                cx,
                &[TOPIC],
                |this: &mut Self| &mut this.hub,
                |session| async move { session.hub_updates().await },
            );
        }
        Self { hub: Loaded::Loading, asking: false, trouble: None }
    }

    /// The hub says itself how it goes on, and what went wrong with a version.
    fn ask<F>(&mut self, call: impl FnOnce(Session) -> F, cx: &mut Context<Self>)
    where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        if std::mem::replace(&mut self.asking, true) {
            return;
        }
        self.trouble = None;
        let call = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.asking = false;
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn hub(&self, hub: &Hub, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let is_new = matches!(hub.doing, Doing::Nothing | Doing::Looking) && hub.next.is_some();
        let front = match hub.doing {
            Doing::Getting { done } => share_ring(done, px(24.), style.colors.accent_text).into_any_element(),
            Doing::Looking | Doing::Installing => progress_ring("busy", px(24.), cx).into_any_element(),
            Doing::Ready { .. } => Icon::Download.size(px(24.)).text_color(style.colors.accent_text).into_any_element(),
            Doing::Nothing if hub.obstacle.is_some() => {
                Icon::Server.size(px(24.)).text_color(style.colors.text_secondary).into_any_element()
            }
            Doing::Nothing if is_new => {
                Icon::Download.size(px(24.)).text_color(style.colors.accent_text).into_any_element()
            }
            Doing::Nothing => Icon::Success.size(px(24.)).text_color(style.colors.accent_text).into_any_element(),
        };
        let (title, words) = say(hub);
        let news = match &hub.next {
            Some(next) => Some((format!("New in version {}", next.version), &next.news)),
            None => Some((format!("New in version {}", hub.version), &hub.news)),
        };
        Card::new()
            .flush()
            .child(row(front, title, words, self.hub_action(hub, cx).into_iter().collect(), true, cx))
            .child(
                smooth("news")
                    .children(news.filter(|(_, news)| !news.is_empty()).map(|(title, news)| list(title, news, cx))),
            )
            .when(hub.obstacle.is_none(), |this| this.child(self.by_itself(hub.automatic, cx)))
            .children(hub.last.as_ref().map(|last| {
                let (icon, title, words) = say_last(last);
                row(icon.size(px(24.)).text_color(style.colors.text_secondary), title, words, Vec::new(), false, cx)
            }))
    }

    fn hub_action(&self, hub: &Hub, cx: &mut Context<Self>) -> Option<AnyElement> {
        let install = |name: &'static str| {
            Button::new("install", name)
                .primary()
                .busy(self.asking)
                .on_click(
                    cx.listener(|this, _, _, cx| this.ask(async |session: Session| session.update_hub().await, cx)),
                )
                .into_any_element()
        };
        if hub.obstacle.is_some() {
            return None;
        }
        match (&hub.doing, &hub.next) {
            (Doing::Getting { .. } | Doing::Installing, _) => None,
            (Doing::Nothing | Doing::Ready { .. }, Some(next)) if next.failed => {
                let again = |this: &mut Self, cx: &mut Context<Self>| {
                    this.ask(async |session: Session| session.update_hub().await, cx);
                };
                Some(
                    Button::new("again", "Try it again")
                        .busy(self.asking)
                        .on_click(cx.listener(move |this, _, _, cx| again(this, cx)))
                        .into_any_element(),
                )
            }
            (Doing::Nothing | Doing::Ready { .. }, Some(_)) => Some(install("Update now")),
            (Doing::Ready { .. }, None) => None,
            (Doing::Nothing | Doing::Looking, _) => Some(
                Button::new("look", "Look now")
                    .busy(self.asking || hub.doing == Doing::Looking)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ask(async |session: Session| session.look_for_hub_update().await.map(drop), cx);
                    }))
                    .into_any_element(),
            ),
        }
    }

    fn by_itself(&self, on: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let turn = cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            this.ask(async move |session: Session| session.update_hub_by_itself(on).await, cx);
        });
        let pick =
            switch("automatic", if on { "On" } else { "Off" }, on, cx, move |on, window, cx| turn(&on, window, cx));
        row(
            Icon::Moon.size(px(24.)).text_color(cx.style().colors.text_secondary),
            "By itself, at night",
            "New versions come while everybody sleeps, and never in the middle of a call.",
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    /// The app on this computer.
    fn app(&self, cx: &Context<Self>) -> Card {
        let style = cx.style();
        let version = hub_release::VERSION;
        let quiet = |icon: Icon| icon.size(px(24.)).text_color(style.colors.text_secondary).into_any_element();
        let (front, title, words, action) = match cx.global::<NewVersion>() {
            NewVersion::None => (
                quiet(Icon::Laptop),
                "The app on this computer".into(),
                format!("Version {version}. It gets new versions from your hub, by itself."),
                None,
            ),
            NewVersion::Refused { version: other } => (
                quiet(Icon::Laptop),
                "The app on this computer".into(),
                format!(
                    "Version {version}. Version {other} did not start here, so this one came back. The next one comes \
                     by itself."
                ),
                None,
            ),
            NewVersion::Coming { version, done } => (
                share_ring(*done, px(24.), style.colors.accent_text).into_any_element(),
                "The app on this computer".into(),
                format!("Version {version} is on its way here from your hub."),
                None,
            ),
            NewVersion::Here { version, .. } => (
                Icon::Sparkle.size(px(24.)).text_color(style.colors.accent_text).into_any_element(),
                format!("Version {version} of the app is ready"),
                "Everything opens again just the way it is now. Or it comes the next time you open the app.".into(),
                Some(
                    Button::new("use-it", "Open it now")
                        .primary()
                        .on_click(|_, _, cx| updates::use_it(cx))
                        .into_any_element(),
                ),
            ),
        };
        Card::new().flush().child(row(front, title, words, action.into_iter().collect(), true, cx))
    }
}

fn is_owner(cx: &gpui_kit::App) -> bool {
    cx.global::<Account>().me.role == Role::Owner
}

/// How it stands with the hub: a title, and a few words about it.
fn say(hub: &Hub) -> (String, String) {
    if let Some(obstacle) = &hub.obstacle {
        return (format!("Your hub has version {}", hub.version), obstacle.clone());
    }
    let looked = || match hub.looked_at {
        Some(at) => format!("Version {}. It last looked for a new one {}.", hub.version, ago(at)),
        None => format!("Version {}.", hub.version),
    };
    let Some(NewHub { version, bytes, failed, .. }) = &hub.next else {
        return match hub.doing {
            Doing::Looking => ("Looking for a new version".into(), looked()),
            _ => ("Your hub is up to date".into(), looked()),
        };
    };
    match hub.doing {
        Doing::Getting { done } => {
            (format!("Version {version} is on its way"), format!("{:.0} % of {}.", done * 100., size(*bytes as i64)))
        }
        Doing::Installing => (
            format!("Your hub is changing to version {version}"),
            "It is gone for a minute or two and comes back by itself. If anything goes wrong, it comes back as it was."
                .into(),
        ),
        _ if *failed => (
            format!("Version {version} did not work here"),
            format!(
                "So your hub went back to version {}, and nothing was lost. The next one comes by itself.",
                hub.version
            ),
        ),
        Doing::Ready { at: Some(at) } => (
            format!("Version {version} comes {}", when(at)),
            "Your hub is gone for a minute or two then. If anything goes wrong, it comes back as it was.".into(),
        ),
        Doing::Nothing | Doing::Looking | Doing::Ready { at: None } => (
            format!("Version {version} is here"),
            "Your hub is gone for a minute or two while it changes. If anything goes wrong, it comes back as it was."
                .into(),
        ),
    }
}

/// In the time of whoever looks, not in that of the hub.
fn when(at: Timestamp) -> String {
    let at = at.to_zoned_datetime(TimeZone::system());
    match at.hour() {
        0..=5 => at.strftime("tonight at %-H:%M").to_string(),
        _ => at.strftime("at %-H:%M").to_string(),
    }
}

fn say_last(last: &LastUpdate) -> (Icon, String, String) {
    let LastUpdate { from, to, at, went_back } = last;
    let when = capital(&ago(*at));
    match went_back {
        None => (Icon::History, format!("Updated to version {to}"), format!("{when}, from version {from}.")),
        Some(reason) => (
            Icon::Undo,
            format!("Went back from version {to} to {from}"),
            format!("{when}. {}.", capital(reason.trim_end_matches('.'))),
        ),
    }
}

fn list(title: String, news: &[String], cx: &Context<Updates>) -> Div {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        // In line with the words of the row above.
        .pl(px(56.))
        .pr(px(20.))
        .pb(px(14.))
        .child(div().text_caption(&style).child(title))
        .children(news.iter().map(|line| {
            div()
                .flex()
                .gap(px(10.))
                .text_body(&style)
                .child(div().flex_none().mt(px(8.)).size(px(4.)).rounded_full().bg(style.colors.accent_text))
                .child(div().flex_1().min_w_0().child(line.clone()))
        }))
}

impl Render for Updates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.trouble.clone().or_else(|| Some(self.hub.ready()?.trouble.clone()?.into()));
        let hub = is_owner(cx).then(|| match &self.hub {
            Loaded::Ready(hub) => self.hub(&hub.clone(), cx).into_any_element(),
            waiting => waiting.show(cx, |_| div().into_any_element()),
        });
        page(
            "updates",
            "Updates",
            "Your hub keeps itself and all apps up to date. It checks who made a new version, tries it before anybody uses \
             it, and goes back if it does not work.",
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    smooth("trouble").in_gap(px(16.)).children(trouble.map(|words| Notice::new(Tone::Caution, words))),
                )
                .children(hub)
                .child(self.app(cx)),
            cx,
        )
    }
}
