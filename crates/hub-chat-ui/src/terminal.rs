//! A command on somebody's computer and what it prints, the way it looks in a terminal.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, FontWeight, SharedString, div, px};
use hub_client::protocol::ai::computer::RunningCommand;
use hub_ui::{ActiveStyle, Style};

use hub_views::conversation::code::Code;

use crate::{code::draw, look};

/// What is in view while it runs. Always as many, so that nothing moves with each line.
const LIVE: usize = 8;
/// What is in view afterwards.
const DONE: usize = 16;

/// Whether [`done`] leaves something out. Lines of about this length fit in a chat.
pub fn is_cut(command: &str, printed: &str) -> bool {
    const WIDE: usize = 90;
    let too_many = |text: &str, most: usize| {
        text.trim_end().lines().count() > most || text.lines().any(|line| line.chars().count() > WIDE)
    };
    // One line too many is shown anyway.
    too_many(command, 4) || too_many(printed, DONE + 1)
}

fn line(text: &str, style: &Style) -> Div {
    div().w_full().h(style.metrics.code.line).truncate().child(SharedString::from(text.to_owned()))
}

fn typed(command: &str, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    div()
        .flex()
        .gap(px(8.))
        .child(div().flex_none().text_color(c.accent_text).font_weight(FontWeight::BOLD).child("$"))
        .child(
            // Only the beginning of a long one.
            div()
                .flex_1()
                .min_w_0()
                .max_h(style.metrics.code.line * 4.)
                .overflow_hidden()
                .text_color(c.text)
                .child(draw(&Code::command(command), "typed", cx)),
        )
}

/// The last lines of what it printed so far.
pub fn live(command: &RunningCommand, cx: &App) -> Div {
    let style = cx.style();
    let lines: Vec<&str> = command.printed.lines().collect();
    let lines = lines[lines.len().saturating_sub(LIVE)..].iter().map(|text| line(text, &style));
    look::exact(&style).flex().flex_col().gap(px(4.)).child(typed(&command.command, cx)).child(
        // New lines come in at the bottom once the box is full.
        div().h(style.metrics.code.line * LIVE as f32).flex().flex_col().overflow_hidden().children(lines),
    )
}

/// What came of it. The end says most, so that is what stands there.
pub fn done(command: &str, printed: &str, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let lines: Vec<&str> = printed.trim_end().lines().collect();
    let hidden = lines.len().saturating_sub(DONE);
    let above = (hidden > 1).then(|| line(&format!("… {hidden} lines above"), &style).text_color(c.text_tertiary));
    let end = &lines[if hidden > 1 { hidden } else { 0 }..];
    let code = Code::of(&end.join("\n"));
    let printed = match code.language {
        Some(_) => div().child(draw(&code, "printed", cx)),
        None => div().children(end.iter().map(|text| line(text, &style))),
    };
    look::exact(&style)
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(typed(command, cx))
        .child(div().flex().flex_col().children(above).child(printed))
}

#[cfg(test)]
mod tests {
    use super::{DONE, is_cut};

    #[test]
    fn only_long_output_is_cut() {
        let lines = |count: usize| "line\n".repeat(count);
        assert!(!is_cut("mkdir photos", ""));
        assert!(!is_cut("ls", &lines(DONE + 1)));
        assert!(is_cut("ls", &lines(DONE + 2)));
        assert!(is_cut("ls", &"a".repeat(200)));
        assert!(is_cut(&lines(5), ""));
    }
}
