use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, FontWeight, Window, div, linear_color_stop, linear_gradient, px};
use hub_app::{
    About, Line, LiveAbout, Part, Reveals, Says, Section, Seen, choose_live, choose_to_reveal, chosen_to_reveal,
    shows_live, tell_about, tells_about,
};
use hub_colors::Hue;
use hub_ui::{ActiveStyle, Card, Icon, Link, Pictured, StyledText, high, logo, on_off, page, row, row_icon};

pub const NOTIFICATIONS: Section =
    Section::new("notifications", "Notifications", Icon::Bell, |_, cx| cx.new(|_| Notifications).into())
        .seen(Seen::App)
        .setting()
        .also("mute, sounds, alerts, turn off sound, popups, stop bothering me, varsler")
        .parts(&[
            Part::of(DO_NOT_DISTURB, Icon::Moon)
                .also("quiet hours, quiet at night, focus, silent, sleep, stille, ikke forstyrr"),
            Part::of("Live activities", Icon::Named("live-activities")),
            Part::of("Show in notifications", Icon::Bell),
        ]);

const DO_NOT_DISTURB: &str = "Do not disturb";

/// Who keeps notifications quiet at some times, and where somebody chooses these. Linux has no such place that all
/// desktops share.
const QUIET: (&str, Option<(&str, &str)>) = if cfg!(windows) {
    (
        "Windows can silence notifications at night or while you use an app in full screen. This app follows it, for calls too.",
        Some(("Open Windows settings", "ms-settings:notifications")),
    )
} else if cfg!(target_os = "macos") {
    (
        "macOS can silence notifications at night or while you work. This app follows it.",
        Some(("Open System Settings", "x-apple.systempreferences:com.apple.Focus-Settings.extension")),
    )
} else {
    ("Your system can silence notifications at night or while you work. This app follows it.", None)
};

/// What this computer tells about. How that looks and sounds, and when it is quiet, are up to the system.
struct Notifications;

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
    "Shown at the bottom of this app's windows, and in a small pill above the taskbar while you use other apps. The pill is hidden in full screen and in screenshots."
} else {
    "Shown at the bottom of this app's windows, and in a small pill at the bottom of the screen while you use other apps."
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
    fn quiet(cx: &App) -> impl IntoElement + use<> {
        let (words, place) = QUIET;
        let open = place.map(|(name, url)| Link::new("quiet", name, move |_, _, cx: &mut App| cx.open_url(url)));
        let icon = row_icon(Icon::Moon, cx);
        let open = open.into_iter().map(IntoElement::into_any_element).collect();
        Card::new().flush().child(row(icon, DO_NOT_DISTURB, words, open, true, cx))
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
        let icon = row_icon(Icon::Eye, cx);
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
    row(row_icon(icon, cx), name, words, vec![pick.into_any_element()], index == 0, cx).into_any_element()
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
            .child(Card::new().flush().children(rows))
            .child(Self::quiet(cx))
            .child(Self::revealing(cx))
            .child(
                Card::new()
                    .flush()
                    .child(row(
                        row_icon(Icon::Named("live-activities"), cx),
                        "Live activities",
                        LIVE_IS,
                        vec![],
                        true,
                        cx,
                    ))
                    .children(live),
            );
        let words = "Choose what this computer notifies you about.";
        page("notifications", "Notifications", words, body, cx)
    }
}
