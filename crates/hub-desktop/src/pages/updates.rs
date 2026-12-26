use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, SharedString, Window, div, px};
use hub_app::{
    Account, Loaded, Part, Section, failure, online,
    words::{ago, capital, size},
};
use hub_client::{
    Error, Session,
    protocol::updates::{Doing, LastUpdate, NewVersion as NewHub, UPDATES as TOPIC, Updates as Hub},
};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Icon, Notice, StyledText, Tone, on_off, page, progress_ring, row, share_ring,
    smooth,
};
use jiff::{Timestamp, tz::TimeZone};

use super::licenses::show_licenses;
use crate::updates::{self, NewVersion};

pub const UPDATES: Section = Section::new("updates", "Updates", Icon::Refresh, |_, cx| cx.new(Updates::new).into())
    .setting()
    .parts(&[Part::of("Install automatically", Icon::Refresh), Part::of(LICENSES, Icon::Book)]);

const LICENSES: &str = "Open source licenses";

/// The versions of the hub and of this app. They change by themselves, so this is mostly to see that all is well.
pub struct Updates {
    /// Only administrators decide about the hub.
    hub: Loaded<Hub>,
    asking: bool,
    trouble: Option<SharedString>,
}

impl Updates {
    fn new(cx: &mut Context<Self>) -> Self {
        updates::on_news(cx);
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        if is_in_charge(cx) {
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
            Doing::Getting { done } => share_ring(done, px(20.), style.colors.accent_text).into_any_element(),
            Doing::Looking | Doing::Installing => progress_ring("busy", px(20.), cx).into_any_element(),
            Doing::Ready { .. } => Icon::Download.size(px(20.)).text_color(style.colors.accent_text).into_any_element(),
            Doing::Nothing if hub.obstacle.is_some() => {
                Icon::Server.size(px(20.)).text_color(style.colors.text_secondary).into_any_element()
            }
            Doing::Nothing if is_new => {
                Icon::Download.size(px(20.)).text_color(style.colors.accent_text).into_any_element()
            }
            Doing::Nothing => Icon::Success.size(px(20.)).text_color(style.colors.accent_text).into_any_element(),
        };
        let (title, words) = say(hub);
        let news = match &hub.next {
            Some(next) => Some((format!("What's new in version {}", next.version), &next.news)),
            None => Some((format!("What's new in version {}", hub.version), &hub.news)),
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
                row(icon.size(px(20.)).text_color(style.colors.text_secondary), title, words, Vec::new(), false, cx)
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
                    Button::new("again", "Try again")
                        .busy(self.asking)
                        .on_click(cx.listener(move |this, _, _, cx| again(this, cx)))
                        .into_any_element(),
                )
            }
            (Doing::Nothing | Doing::Ready { .. }, Some(_)) => Some(install("Update now")),
            (Doing::Ready { .. }, None) => None,
            (Doing::Nothing | Doing::Looking, _) => Some(
                Button::new("look", "Check for updates")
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
        let pick = on_off("automatic", "Install automatically", on, cx, move |on, window, cx| turn(&on, window, cx));
        row(
            Icon::Moon.size(px(20.)).text_color(cx.style().colors.text_secondary),
            "Install automatically",
            "Updates are installed at night, and never during a call.",
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    /// The app on this computer.
    fn app(&self, cx: &Context<Self>) -> Card {
        let style = cx.style();
        let version = hub_release::VERSION;
        let quiet = |icon: Icon| icon.size(px(20.)).text_color(style.colors.text_secondary).into_any_element();
        let (front, title, words, action) = match cx.global::<NewVersion>() {
            NewVersion::None => (
                quiet(Icon::Laptop),
                "App on this computer".into(),
                format!("Version {version}. Updates come from your hub automatically."),
                None,
            ),
            NewVersion::Refused { version: other } => (
                quiet(Icon::Laptop),
                "App on this computer".into(),
                format!(
                    "Version {version}. The update to version {other} didn't start on this computer, so it was undone."
                ),
                None,
            ),
            NewVersion::Coming { version, done } => (
                share_ring(*done, px(20.), style.colors.accent_text).into_any_element(),
                "App on this computer".into(),
                format!("Downloading version {version}…"),
                None,
            ),
            NewVersion::Here { version, .. } => (
                Icon::Refresh.size(px(20.)).text_color(style.colors.accent_text).into_any_element(),
                format!("App update available: version {version}"),
                "The app restarts and reopens your windows. Otherwise it updates the next time you open it.".into(),
                Some(
                    Button::new("use-it", "Restart now")
                        .primary()
                        .on_click(|_, _, cx| updates::use_it(cx))
                        .into_any_element(),
                ),
            ),
        };
        Card::new().flush().child(row(front, title, words, action.into_iter().collect(), true, cx))
    }
}

/// What the versions are made of.
fn open_source(cx: &gpui_kit::App) -> Card {
    let show = Button::new("licenses", "Show licenses").on_click(|_, window, cx| show_licenses(window, cx));
    Card::new().flush().child(row(
        Icon::Book.size(px(20.)).text_color(cx.style().colors.text_secondary),
        LICENSES,
        "The open source software in the app and your hub, and who made it.",
        vec![show.into_any_element()],
        true,
        cx,
    ))
}

fn is_in_charge(cx: &gpui_kit::App) -> bool {
    cx.global::<Account>().me.role.is_in_charge()
}

/// How it stands with the hub: a title, and a few words about it.
fn say(hub: &Hub) -> (String, String) {
    if let Some(obstacle) = &hub.obstacle {
        return (format!("Your hub is on version {}", hub.version), obstacle.clone());
    }
    let looked = || match hub.looked_at {
        Some(at) => format!("Version {}. Last checked {}.", hub.version, ago(at)),
        None => format!("Version {}.", hub.version),
    };
    let Some(NewHub { version, bytes, failed, .. }) = &hub.next else {
        return match hub.doing {
            Doing::Looking => ("Checking for updates…".into(), looked()),
            _ => ("Your hub is up to date".into(), looked()),
        };
    };
    match hub.doing {
        Doing::Getting { done } => {
            (format!("Downloading version {version}"), format!("{:.0} % of {}.", done * 100., size(*bytes as i64)))
        }
        Doing::Installing => (
            format!("Installing version {version}"),
            "Your hub will be offline for a minute or two. If the update fails, the current version is restored."
                .into(),
        ),
        _ if *failed => (
            format!("Couldn't update to version {version}"),
            format!("Your hub is back on version {}. No data was lost.", hub.version),
        ),
        Doing::Ready { at: Some(at) } => (
            format!("Version {version} will be installed {}", when(at)),
            "Your hub will be offline for a minute or two. If the update fails, the current version is restored."
                .into(),
        ),
        Doing::Nothing | Doing::Looking | Doing::Ready { at: None } => (
            format!("Version {version} is available"),
            "Your hub will be offline for a minute or two. If the update fails, the current version is restored."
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
            format!("Couldn't update to version {to}"),
            format!("{when}, restored version {from}. {}.", capital(reason.trim_end_matches('.'))),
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
        .pl(CARD_EDGE + px(34.))
        .pr(CARD_EDGE)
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
        let hub = is_in_charge(cx).then(|| match &self.hub {
            Loaded::Ready(hub) => self.hub(&hub.clone(), cx).into_any_element(),
            waiting => waiting.show(cx, |_| div().into_any_element()),
        });
        page(
            "updates",
            "Updates",
            "Updates for your hub and the app on every computer. Each one is verified and tested before it's installed.",
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    smooth("trouble").in_gap(px(16.)).children(trouble.map(|words| Notice::new(Tone::Caution, words))),
                )
                .children(hub)
                .child(self.app(cx))
                .child(open_source(cx)),
            cx,
        )
    }
}
