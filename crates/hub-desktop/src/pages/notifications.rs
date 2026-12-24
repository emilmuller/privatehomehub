use gpui_kit::prelude::*;
use gpui_kit::{App, Context, FontWeight, SharedString, Window, div, linear_color_stop, linear_gradient, px, rgb};
use hub_app::{
    About, Account, Line, Loaded, Reveals, Says, Section, choose_to_reveal, chosen_to_reveal, failure, online,
    tell_about, tells_about,
};
use hub_client::protocol::{Role, StartByItself};
use hub_ui::{ActiveStyle, Button, Card, Icon, Notice, Pictured, StyledText, Tone, logo, page, row, switch};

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
    (About::Messages, Icon::Named("messages"), "Messages", "New messages in chats that aren't open."),
    (About::Mail, Icon::Named("mail"), "Mail", "Mail from people. Newsletters and receipts don't notify you."),
    (About::Reminders, Icon::Calendar, "Reminders", "Reminders for calendar events."),
    (About::Assistant, Icon::Sparkle, "Your assistant", "When it has something to tell you or needs an answer."),
    (About::Posts, Icon::Named("posts"), "Posts and comments", "New posts, and comments on yours."),
    (About::Homes, Icon::Named("homes"), "Other homes", "When a home connects or disconnects."),
];

/// How much of it there is to read, as Signal calls it.
const REVEALS: [(Reveals, &str); 3] =
    [(Reveals::Everything, "Name and content"), (Reveals::Name, "Name only"), (Reveals::Nothing, "No name or content")];

const HIDDEN_ANYWAY: &str = if cfg!(windows) {
    "Content is never shown on the lock screen or while you share your screen in a call."
} else {
    "Content is never shown while you share your screen in a call."
};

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
                self.trouble = Some(format!("Couldn't change this. Check the startup settings of {SYSTEM}.").into());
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

    fn revealing(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let example = Says::from("Emma", "See you at five!", "New message");
        let options =
            REVEALS.map(|(reveals, name)| (name.into(), corner(example.line(reveals), cx).into_any_element()));
        let now = chosen_to_reveal(cx);
        let selected = REVEALS.iter().position(|(reveals, _)| *reveals == now).unwrap_or_default();
        let pick = cx.listener(|_, index: &usize, _, cx| {
            choose_to_reveal(REVEALS[*index].0, cx);
            cx.notify();
        });
        let title = "Show in notifications";
        let icon = Icon::Eye.size(px(24.)).text_color(cx.style().colors.text_secondary);
        let choice = Pictured::new("reveals", title, options.into(), selected, move |index, window, cx| {
            pick(&index, window, cx);
        });
        Card::new()
            .flush()
            .child(row(icon, title, HIDDEN_ANYWAY, vec![], true, cx))
            .child(div().px(px(16.)).pt(px(4.)).pb(px(16.)).child(choice))
    }

    fn starting(&self, on: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let turn = cx.listener(|this, on: &bool, _, cx| this.start(*on, cx));
        let pick = switch("starts", if on { "On" } else { "Off" }, on, cx, move |on, window, cx| turn(&on, window, cx));
        let place = if cfg!(windows) { "It runs in the system tray" } else { "It runs in the Dock" };
        let line = row(
            Icon::Power.size(px(24.)).text_color(cx.style().colors.text_secondary),
            format!("Start with {SYSTEM}"),
            format!("Get notifications without opening the app. {place}."),
            vec![pick.into_any_element()],
            true,
            cx,
        );
        // Without its hub the app can wait as long as it likes.
        let is_alone = on && self.hub_starts.ready().copied().flatten().is_some_and(|hub| !hub.on);
        let hub = is_alone.then(|| {
            div().px(px(16.)).pb(px(16.)).child(
                Notice::new(Tone::Info, "Your hub is on this computer")
                    .text(format!(
                        "It doesn't start with {SYSTEM} yet, so you won't get notifications until you start it."
                    ))
                    .child(div().pt(px(10.)).flex().child(Button::new("hub", "Start the hub automatically").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.start_hub(cx);
                        }),
                    ))),
            )
        });
        Card::new().flush().child(line).children(hub)
    }
}

/// The corner of a screen, with a notification in it.
fn corner(line: &Line, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let (from, to) = if style.dark { (0x24407a, 0x5b3f8c) } else { (0x9cc4ff, 0xd9c2ff) };
    let sky = linear_gradient(135., linear_color_stop(rgb(from), 0.), linear_color_stop(rgb(to), 1.));
    let note = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(52.))
        .px(px(12.))
        .rounded(px(8.))
        .bg(c.flyout)
        .border_1()
        .border_color(c.flyout_border)
        .shadow_md()
        .text_color(c.text)
        .child(logo(px(24.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_caption(&style)
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(line.title.clone()))
                .when(!line.words.is_empty(), |this| {
                    this.child(div().truncate().text_color(c.text_secondary).child(line.words.clone()))
                }),
        );
    div().h(px(104.)).flex().items_end().p(px(10.)).rounded(px(7.)).bg(sky).overflow_hidden().child(note)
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
            .child(Self::revealing(cx))
            .children(self.starts.map(|on| self.starting(on, cx)));
        let words = "Choose what this computer notifies you about.";
        page("notifications", "Notifications", words, body, cx)
    }
}
