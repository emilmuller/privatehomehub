use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, FontWeight, SharedString, Window, div, linear_color_stop, linear_gradient, px,
};
use hub_app::{
    About, Account, Line, LiveAbout, Loaded, Part, Reveals, Says, Section, choose_live, choose_to_reveal,
    chosen_to_reveal, go_to, shows_live, tell_about, tells_about,
};
use hub_client::protocol::StartByItself;
use hub_colors::Hue;
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Notice, Pictured, StyledText, Tone, high, logo, on_off, page, row, smooth,
};

use super::YOUR_HOME;
use crate::{remember, start_by_itself};

pub const NOTIFICATIONS: Section =
    Section::new("notifications", "Notifications", Icon::Bell, |_, cx| cx.new(Notifications::new).into())
        .setting()
        .parts(&[
            Part::of("Live activities", Icon::Named("live-activities")),
            Part::of("Show in notifications", Icon::Bell),
            Part::of(START_WITH, Icon::Power),
        ]);

/// What this computer tells about, and whether it does without anybody opening the app. How that looks and sounds, and
/// quiet hours, are up to the system.
struct Notifications {
    /// Whether the app starts with the computer. Nothing if it cannot do that here.
    starts: Option<bool>,
    /// Whether the hub does, which matters if it is on the same computer. Only administrators can ask.
    hub_starts: Loaded<Option<StartByItself>>,
    trouble: Option<SharedString>,
}

const START_WITH: &str = if cfg!(windows) { "Start with Windows" } else { "Start with the computer" };

const KINDS: [(About, Icon, &str, &str); 7] = [
    (About::Messages, Icon::Named("messages"), "Messages", "New messages in chats that aren't open."),
    (About::Mail, Icon::Named("mail"), "Mail", "Mail from people. Newsletters and receipts don't notify you."),
    (About::Reminders, Icon::Calendar, "Reminders", "Reminders for calendar events."),
    (About::Assistant, Icon::Assistant, "Your assistant", "When it has something to tell you or needs an answer."),
    (
        About::Attention,
        Icon::Warning,
        "Needs attention",
        "Urgent items. Smoke, gas, water and alarm warnings are always on.",
    ),
    (About::Posts, Icon::Named("posts"), "Posts and comments", "New posts, and comments on yours."),
    (About::Homes, Icon::Named("homes"), "Other homes", "When a home connects or disconnects."),
];

/// What the pill shows, see `pill`.
const LIVE: [(LiveAbout, Icon, &str, &str); 4] = [
    (
        LiveAbout::Events,
        Icon::Calendar,
        "Upcoming events",
        "A countdown from 10 minutes before an event with a reminder.",
    ),
    (LiveAbout::Screenshots, Icon::Named("crop"), "Screenshots", "Send, save or ask about a screenshot you just took."),
    (LiveAbout::Codes, Icon::Named("key"), "Verification codes", "Copy codes from your email without opening it."),
    (LiveAbout::Progress, Icon::Upload, "Uploads and imports", "Their progress."),
];

const LIVE_IS: &str = if cfg!(target_os = "windows") {
    "Shown in a small pill above the taskbar while you use other apps. It's hidden in full screen and in screenshots."
} else {
    "Shown in a small pill at the bottom of the screen while you use other apps."
};

/// How much of it there is to read, as Signal calls it.
const REVEALS: [(Reveals, &str); 3] =
    [(Reveals::Everything, "Name and content"), (Reveals::Name, "Name only"), (Reveals::Nothing, "No name or content")];

const HIDDEN_ANYWAY: &str = if cfg!(windows) {
    "To reply to a message in its notification, choose Name and content. Content is always hidden on the lock screen, and names too while you share your screen in a call."
} else {
    "Names and content are always hidden while you share your screen in a call."
};

impl Notifications {
    fn new(cx: &mut Context<Self>) -> Self {
        let Account { session, me } = cx.global::<Account>().clone();
        if me.role.is_in_charge() && session.hub().is_here() {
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
                let system = if cfg!(windows) { "Windows" } else { "the computer" };
                self.trouble = Some(format!("Couldn't change this. Check the startup settings of {system}.").into());
            }
        }
        cx.notify();
    }

    fn starting(&self, on: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let turn = cx.listener(|this, on: &bool, _, cx| this.start(*on, cx));
        let pick = on_off("starts", START_WITH, on, cx, move |on, window, cx| turn(&on, window, cx));
        let place = if cfg!(windows) { "It runs in the system tray" } else { "It runs in the Dock" };
        let about = if remember::comes_in_quietly() {
            format!("Get notifications without opening the app. {place}.")
        } else {
            format!("{place}. Notifications start once you've signed in.")
        };
        let line = row(Icon::Power.size(px(24.)), START_WITH, about, vec![pick.into_any_element()], true, cx);
        // Without its hub the app can wait as long as it likes.
        let is_alone = on && self.hub_starts.ready().copied().flatten().is_some_and(|hub| !hub.on);
        let hub = is_alone.then(|| {
            let open = Button::new("hub", "Open settings").on_click(|_, _, cx| go_to(YOUR_HOME.id, cx));
            div().px(px(16.)).pb(px(16.)).child(
                Notice::new(Tone::Info, "Your hub doesn't start with this computer")
                    .text("You won't get notifications until it runs.")
                    .child(div().pt(px(10.)).flex().child(open)),
            )
        });
        Card::new().flush().child(line).children(hub)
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
}

/// The corner of a screen, with a notification in it.
fn corner(line: &Line, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let of = |hue| c.on_pane(hub_ui::hue(hue, &style).opacity(0.42));
    let sky = linear_gradient(135., linear_color_stop(of(Hue::Blue), 0.), linear_color_stop(of(Hue::Purple), 1.));
    let note = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(high(52.))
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

/// One line for each thing that can be turned on and off.
fn choice<T: Copy + 'static>(
    index: usize,
    (about, icon, name, words): (T, Icon, &'static str, &'static str),
    is_on: fn(T, &App) -> bool,
    turn: fn(T, bool, &mut App),
    cx: &mut Context<Notifications>,
) -> AnyElement {
    let this = cx.entity();
    let turned = move |on, _: &mut Window, cx: &mut App| {
        turn(about, on, cx);
        this.update(cx, |_, cx| cx.notify());
    };
    let pick = on_off(name, name, is_on(about, cx), cx, turned);
    row(icon.size(px(24.)), name, words, vec![pick.into_any_element()], index == 0, cx).into_any_element()
}

impl Render for Notifications {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = KINDS
            .into_iter()
            .enumerate()
            .map(|(index, kind)| choice(index, kind, tells_about, tell_about, cx))
            .collect();
        let live: Vec<_> = LIVE
            .into_iter()
            .enumerate()
            .map(|(index, kind)| choice(index + 1, kind, shows_live, choose_live, cx))
            .collect();
        let style = cx.style();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .text_body(&style)
            .text_color(style.colors.text)
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(Card::new().flush().children(rows))
            .child(Self::revealing(cx))
            .child(
                Card::new()
                    .flush()
                    .child(row(
                        Icon::Named("live-activities").size(px(24.)),
                        "Live activities",
                        LIVE_IS,
                        vec![],
                        true,
                        cx,
                    ))
                    .children(live),
            )
            .children(self.starts.map(|on| self.starting(on, cx)));
        let words = "Choose what this computer notifies you about.";
        page("notifications", "Notifications", words, body, cx)
    }
}
