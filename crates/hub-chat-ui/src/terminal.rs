//! A command on somebody's computer and what it prints, the way it looks in a terminal.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, FontWeight, Pixels, SharedString, div, px};
use hub_client::protocol::ai::computer::RunningCommand;
use hub_ui::ActiveStyle;

use crate::{code::Code, look};

const LINE: f32 = 18.;
/// What is in view while it runs. Always as many, so that nothing moves with each line.
const LIVE: usize = 8;
/// What is in view afterwards.
const DONE: usize = 16;

/// How high the box is while something runs in it.
const HEIGHT: Pixels = px(LINE * LIVE as f32);

fn line(text: &str) -> Div {
    div().w_full().h(px(LINE)).truncate().child(SharedString::from(text.to_owned()))
}

fn typed(command: &str, cx: &App) -> Div {
    let c = &cx.style().colors;
    div()
        .flex()
        .gap(px(8.))
        .child(div().flex_none().text_color(c.accent_text).font_weight(FontWeight::BOLD).child("$"))
        .child(
            // Only the beginning of a long one.
            div()
                .flex_1()
                .min_w_0()
                .max_h(px(4. * LINE))
                .overflow_hidden()
                .text_color(c.text)
                .child(Code::command(command).draw("typed", cx)),
        )
}

/// The last lines of what it printed so far.
pub fn live(command: &RunningCommand, cx: &App) -> Div {
    let lines: Vec<&str> = command.printed.lines().collect();
    let lines = lines[lines.len().saturating_sub(LIVE)..].iter().map(|text| line(text));
    look::exact(&cx.style()).flex().flex_col().gap(px(4.)).child(typed(&command.command, cx)).child(
        // New lines come in at the bottom once the box is full.
        div().h(HEIGHT).flex().flex_col().overflow_hidden().children(lines),
    )
}

/// What came of it. The end says most, so that is what stands there.
pub fn done(command: &str, printed: &str, cx: &App) -> Div {
    let c = &cx.style().colors;
    let lines: Vec<&str> = printed.trim_end().lines().collect();
    let hidden = lines.len().saturating_sub(DONE);
    let above = (hidden > 1).then(|| line(&format!("… {hidden} lines above")).text_color(c.text_tertiary));
    let end = &lines[if hidden > 1 { hidden } else { 0 }..];
    let code = Code::of(&end.join("\n"));
    let printed = match code.language {
        Some(_) => div().child(code.draw("printed", cx)),
        None => div().children(end.iter().map(|text| line(text))),
    };
    look::exact(&cx.style())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(typed(command, cx))
        .child(div().flex().flex_col().children(above).child(printed))
}
