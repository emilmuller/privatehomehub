//! A recovery code that was just made. Nobody can show it again, so whoever sees it has to keep it now.

use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Div, SharedString, Window, div, px};
use hub_app::words::until;
use hub_client::NewCode;
use hub_ui::{
    ActiveStyle, Button, CopyButton, Icon, StyledText, close_dialog, dialog_buttons, open_dialog, pt,
};

/// The letters in groups, as many beside each other as people can take in at a glance.
pub fn code_groups(code: &str, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let groups = code.split('-').map(|group| {
        div()
            .py(px(8.))
            .flex()
            .justify_center()
            .rounded(px(9.))
            .bg(c.control)
            .border_1()
            .border_color(c.control_border)
            .font_family(style.mono_font.clone())
            .text_as_large_as(pt(18.))
            .child(SharedString::from(group.to_owned()))
    });
    div().grid().grid_cols(3).gap(px(8.)).children(groups)
}

/// Shows somebody the code that they are to keep.
pub(crate) fn show_own_code(code: NewCode, window: &mut Window, cx: &mut App) {
    let words = match code.opens_at {
        Some(at) => format!("It works from {}. {KEEP}", until(at)),
        None => KEEP.into(),
    };
    let shown = move |_: &mut Window, cx: &mut App| cx.new(|_| Shown { code, words: words.into(), is_own: true });
    open_dialog("Your recovery code", px(420.), shown, window, cx);
}

/// Said below a code that somebody is to keep.
pub const KEEP: &str = "Print it or write it down, and keep it somewhere safe, away from this computer. You can use it \
                        once, and you can't view it again after you close this.";

/// Shows a code that was made for somebody else.
pub(crate) fn show_code_for(name: &str, code: NewCode, words: String, window: &mut Window, cx: &mut App) {
    let shown = move |_: &mut Window, cx: &mut App| cx.new(|_| Shown { code, words: words.into(), is_own: false });
    open_dialog(format!("Recovery code for {name}"), px(420.), shown, window, cx);
}

struct Shown {
    code: NewCode,
    words: SharedString,
    is_own: bool,
}

impl Render for Shown {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let done =
            Button::new("done", "Done").primary().on_click(|_, window: &mut Window, cx| close_dialog(window, cx));
        let other = {
            let link = self.code.link.clone();
            Button::new("copy-link", "Copy link").icon(Icon::Link).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
            })
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(code_groups(&self.code.code, cx))
            .child(div().text_note(&style).child(self.words.clone()))
            .child(dialog_buttons(
                done,
                other,
                Some(CopyButton::new("copy", "Copy code", self.code.code.clone()).into_any_element()),
                cx,
            ))
    }
}
