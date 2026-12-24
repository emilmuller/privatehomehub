use gpui_kit::prelude::*;
use gpui_kit::{App, Context, SharedString, Window, div, px};
use hub_app::{About, Account, Loaded, Section, failure, online, tell_about, tells_about};
use hub_client::protocol::{Role, StartByItself};
use hub_ui::{ActiveStyle, Button, Card, Icon, Notice, StyledText, Tone, page, row, switch};

use crate::start_by_itself;

pub const NOTIFICATIONS: Section =
    Section::new("notifications", "Notifications", Icon::Bell, |_, cx| cx.new(Notifications::new).into()).setting();

/// What this computer tells about, and from when on. How that looks and sounds, and quiet hours, are up to the system.
struct Notifications {
    /// Whether the app starts with the computer. Nothing if it cannot do that here.
    starts: Option<bool>,
    /// Whether the hub does, which matters if it is on the same computer. Only its owner can ask.
    hub_starts: Loaded<Option<StartByItself>>,
    trouble: Option<SharedString>,
}

const KINDS: [(About, Icon, &str, &str); 6] = [
    (About::Messages, Icon::Named("messages"), "Messages", "When somebody writes to you in a chat that is not open."),
    (About::Mail, Icon::Named("mail"), "Mail", "When somebody writes to you. Newsletters and receipts stay quiet."),
    (About::Reminders, Icon::Calendar, "Reminders", "Before an event, when you asked for it."),
    (About::Assistant, Icon::Sparkle, "Your assistant", "When it found something you should know, or needs an answer."),
    (About::Posts, Icon::Named("posts"), "Posts and comments", "When there is news, or somebody comments on yours."),
    (About::Homes, Icon::Named("homes"), "Other homes", "When one connects with yours, or ends that."),
];

const SYSTEM: &str = if cfg!(windows) { "Windows" } else { "the computer" };

impl Notifications {
    fn new(cx: &mut Context<Self>) -> Self {
        let Account { session, me } = cx.global::<Account>();
        if me.role == Role::Owner && session.hub().is_here() {
            Loaded::follow(
                cx,
                &["start-by-itself"],
                |this: &mut Self| &mut this.hub_starts,
                |session| async move { session.starts_by_itself().await },
            );
        }
        let starts = start_by_itself::is_possible().then(start_by_itself::is_on);
        Self { starts, hub_starts: Loaded::Loading, trouble: None }
    }

    fn start(&mut self, on: bool, cx: &mut Context<Self>) {
        self.trouble = None;
        match start_by_itself::set(on) {
            Ok(()) => self.starts = Some(on),
            Err(error) => {
                tracing::warn!(%error, "the app cannot start by itself");
                self.trouble = Some(format!("This did not work. The settings of {SYSTEM} may not allow it.").into());
            }
        }
        cx.notify();
    }

    fn start_hub(&mut self, cx: &mut Context<Self>) {
        self.trouble = None;
        let session = Account::session(cx);
        let call = online(cx, async move { session.start_by_itself(true).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn starting(&self, on: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let turn = cx.listener(|this, on: &bool, _, cx| this.start(*on, cx));
        let pick = switch("starts", if on { "On" } else { "Off" }, on, cx, move |on, window, cx| turn(&on, window, cx));
        let place = if cfg!(windows) { "It waits by the clock" } else { "It waits in the Dock" };
        let line = row(
            Icon::Power.size(px(24.)).text_color(cx.style().colors.text_secondary),
            format!("Start with {SYSTEM}"),
            format!("Messages and reminders come before you open the app. {place}, without a window."),
            vec![pick.into_any_element()],
            true,
            cx,
        );
        // Without its hub the app can wait as long as it likes.
        let is_alone = on && self.hub_starts.ready().copied().flatten().is_some_and(|hub| !hub.on);
        let hub = is_alone.then(|| {
            div().px(px(16.)).pb(px(16.)).child(
                Notice::new(Tone::Info, "Your hub is on this computer too")
                    .text(format!("Nothing can come before it runs, and it does not start with {SYSTEM} yet."))
                    .child(div().pt(px(10.)).flex().child(Button::new("hub", "Start the hub as well").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.start_hub(cx);
                        }),
                    ))),
            )
        });
        Card::new().flush().child(line).children(hub)
    }
}

impl Render for Notifications {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = KINDS.into_iter().enumerate().map(|(index, (about, icon, name, words))| {
            let on = tells_about(about, cx);
            let this = cx.entity();
            let turn = move |on, _: &mut Window, cx: &mut App| {
                tell_about(about, on, cx);
                this.update(cx, |_, cx| cx.notify());
            };
            let pick = switch(("tells", index), if on { "On" } else { "Off" }, on, cx, turn);
            row(icon.size(px(24.)), name, words, vec![pick.into_any_element()], index == 0, cx).into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        let style = cx.style();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .text_body(&style)
            .text_color(style.colors.text)
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(Card::new().flush().children(rows))
            .children(self.starts.map(|on| self.starting(on, cx)));
        let words = "What this computer tells you about, also when no window is open.";
        page("notifications", "Notifications", words, body, cx)
    }
}
