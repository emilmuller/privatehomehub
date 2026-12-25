use gpui_kit::prelude::*;
use gpui_kit::{App, Context, FontWeight, Window, div, linear_color_stop, linear_gradient, px, rgb};
use hub_app::{About, Line, Part, Reveals, Says, Section, choose_to_reveal, chosen_to_reveal, tell_about, tells_about};
use hub_ui::{ActiveStyle, Card, Icon, Pictured, StyledText, logo, on_off, page, row};

pub const NOTIFICATIONS: Section =
    Section::new("notifications", "Notifications", Icon::Bell, |_, cx| cx.new(|_| Notifications).into())
        .setting()
        .parts(&[Part::of("Show in notifications", Icon::Bell)]);

/// What this computer tells about. How that looks and sounds, and quiet hours, are up to the system.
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
        "Urgent items on Home. Smoke, gas, water and alarm warnings are always on.",
    ),
    (About::Posts, Icon::Named("posts"), "Posts and comments", "New posts, and comments on yours."),
    (About::Homes, Icon::Named("homes"), "Other homes", "When a home connects or disconnects."),
];

/// How much of it there is to read, as Signal calls it.
const REVEALS: [(Reveals, &str); 3] =
    [(Reveals::Everything, "Name and content"), (Reveals::Name, "Name only"), (Reveals::Nothing, "No name or content")];

const HIDDEN_ANYWAY: &str = if cfg!(windows) {
    "Content is always hidden on the lock screen, and names too while you share your screen in a call."
} else {
    "Names and content are always hidden while you share your screen in a call."
};

impl Notifications {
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
            let pick = on_off(("tells", index), name, on, cx, turn);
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
            .child(Card::new().flush().children(rows))
            .child(Self::revealing(cx));
        let words = "Choose what this computer notifies you about.";
        page("notifications", "Notifications", words, body, cx)
    }
}
