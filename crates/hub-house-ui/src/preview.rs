//! What an automation would have done in the last days, and next to it what it would have done after a change: a line for
//! each day, from midnight to midnight.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Hsla, SharedString, div, px, relative};
use hub_app::words::ClockAt;
use hub_client::protocol::house::{Preview, PreviewDevice};
use hub_ui::{ActiveStyle, Notice, StyledText, Tone, region};
use hub_views::house::preview::{Day, Stretch, days, sum};

/// The names of the days are in here.
const NAMES: f32 = 72.;
/// The hours that have a line.
const HOURS: [i8; 5] = [0, 6, 12, 18, 24];
/// So many messages are shown. People can see from these what the others are like.
const MESSAGES: usize = 6;

/// What is compared, or only one of them if it's about how it is.
pub struct Names {
    pub before: &'static str,
    pub after: &'static str,
}

/// All devices of a preview below each other. With `names`, before and after are next to each other.
pub fn draw(preview: &Preview, names: Option<Names>, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let (before, after) = (c.text_tertiary, c.accent);
    let devices: Vec<AnyElement> =
        preview.devices.iter().map(|one| device(one, preview, names.is_some(), cx)).collect();
    let is_same = names.is_some()
        && preview.devices.iter().all(|one| !one.is_different)
        && preview.messages.iter().all(|one| one.before == one.after);
    let legend = names.filter(|_| !is_same).map(|names| {
        let swatch = |color: Hsla, name: &'static str| {
            let dot = div().flex_none().w(px(14.)).h(px(6.)).rounded(px(3.)).bg(color);
            div().flex().items_center().gap(px(6.)).child(dot).child(name)
        };
        div()
            .flex()
            .gap(px(16.))
            .text_caption(&style)
            .child(swatch(before, names.before))
            .child(swatch(after, names.after))
    });
    let clock = ClockAt::zone(preview.time_zone.as_deref());
    let messages: Vec<_> = preview
        .messages
        .iter()
        .take(MESSAGES)
        .map(|message| {
            let what = match (message.before, message.after) {
                (true, false) => "No longer sent",
                (false, true) => "New",
                _ => "Sent",
            };
            let line = format!("{} to {}, {}", what, message.to, clock.when(message.at));
            div()
                .child(div().text_body(&style).child(message.words.clone()))
                .child(div().text_caption(&style).child(line))
        })
        .collect();
    let nothing = (devices.is_empty() && messages.is_empty()).then(|| {
        div().text_body(&style).text_color(c.text_secondary).child("It wouldn't have done anything in this time.")
    });
    let stopped = preview.stopped_at.map(|at| {
        Notice::new(Tone::Info, "The replay isn't complete")
            .text(format!("It took too long and stopped. It ends here: {}.", clock.when(at)))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .children(stopped)
        .children(preview.problems.first().map(|problem| Notice::new(Tone::Caution, "Something went wrong").text(problem.clone())))
        .children(is_same.then(|| div().text_body(&style).child("Nothing would have been different in this time.")))
        .children(legend)
        .children(devices)
        .children(nothing)
        .when(!messages.is_empty(), |this| {
            this.child(div().flex().flex_col().gap(px(6.)).child(div().text_strong(&style).child("Messages")).children(messages))
        })
        .child(div().text_caption(&style).child(
            "Replayed with the history of the last days, as if nobody had set these devices by hand. Temperatures and other \
             readings are the ones from then.",
        ))
}

fn device(device: &PreviewDevice, preview: &Preview, is_compared: bool, cx: &App) -> AnyElement {
    let style = cx.style();
    let clock = ClockAt::zone(preview.time_zone.as_deref());
    let days = days(device, preview, clock.time_zone(), region());
    let has_labels = days.iter().flat_map(|day| day.before.iter().chain(&day.after)).any(|one| one.label.is_some());
    let lines = days.iter().map(|day| line(day, is_compared, has_labels, cx));
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .justify_between()
                .gap_x(px(12.))
                .child(div().max_w_full().truncate().text_strong(&style).child(device.name.clone()))
                .child(div().text_caption(&style).child(sum(device, preview))),
        )
        .child(scale(cx))
        .children(lines)
        .into_any_element()
}

/// The hours above the days.
fn scale(cx: &App) -> Div {
    let hour = |hour: i8| {
        let name = if hour == 24 { region().hour(0) } else { region().hour(hour) };
        // The first and the last one stay within the line.
        let at = div().absolute().top_0().left(relative(f32::from(hour) / 24.));
        match hour {
            0 => at.child(name),
            24 => div().absolute().top_0().right_0().child(name),
            _ => at.child(div().ml(px(-6.)).child(name)),
        }
    };
    let hours = div().relative().flex_1().h(px(16.)).text_caption(&cx.style()).children(HOURS.map(hour));
    div().flex().child(div().flex_none().w(px(NAMES))).child(hours)
}

fn line(day: &Day, is_compared: bool, has_labels: bool, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let height = if has_labels { 18. } else { 8. };
    // How wide a day is at least. A comparison stands in the narrow column.
    let room = if is_compared { 220. } else { 380. };
    let track = |stretches: &[Stretch], color: Hsla| {
        let piece = |one: &Stretch| {
            let label =
                one.label.clone().filter(|label| (one.to - one.from) * room > 10. + 8. * label.chars().count() as f32);
            let bar =
                div().absolute().top_0().h_full().left(relative(one.from)).w(relative(one.to - one.from)).min_w(px(2.));
            let bar = bar.rounded(px(3.)).bg(color.opacity(0.25 + 0.6 * one.strength)).overflow_hidden();
            bar.children(label.map(|label| div().px(px(5.)).text_caption(&style).text_color(c.text).child(label)))
        };
        let hours = HOURS[1..4].iter().map(|hour| {
            div().absolute().top_0().h_full().w(px(1.)).left(relative(f32::from(*hour) / 24.)).bg(c.divider)
        });
        div()
            .relative()
            .w_full()
            .h(px(height))
            .rounded(px(3.))
            .bg(c.subtle_hover)
            .children(hours)
            .children(stretches.iter().map(piece))
    };
    let tracks = div().flex_1().min_w_0().flex().flex_col().gap(px(2.));
    let tracks = match is_compared {
        true => tracks.child(track(&day.before, c.text_tertiary)).child(track(&day.after, c.accent)),
        false => tracks.child(track(&day.after, c.accent)),
    };
    let name = div()
        .flex_none()
        .w(px(NAMES))
        .pr(px(8.))
        .truncate()
        .text_caption(&style)
        .child(SharedString::from(day.label.clone()));
    let name = name.when(is_compared && day.is_different(), |this| this.text_color(c.text));
    div().flex().items_center().py(px(1.5)).child(name).child(tracks)
}
