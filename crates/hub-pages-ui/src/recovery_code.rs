//! A recovery code that was just made. Nobody can show it again, so whoever sees it has to keep it now.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClipboardItem, Context, SharedString, Window, div, px};
use hub_app::{
    Account, PRINTS_SECRETS, print,
    words::{date, until},
};
use hub_client::{NewCode, protocol::Me};
use hub_ui::{
    ActiveStyle, Button, CopyButton, Icon, StyledText, close_dialog, dialog_buttons, open_dialog, secret_groups,
};
use hub_views::paper::Sheet;
use jiff::Timestamp;

/// What goes on paper, with what it is for and how to use it.
fn recovery_sheet(code: &NewCode, me: &Me) -> Sheet {
    let about = format!(
        "If you forget your password or lose your devices, this code signs you in to {}. Anyone who has it can do that, so \
         keep it somewhere safe.",
        me.hub.name
    );
    let steps = [
        "Open Private Home Hub. On a new device, do this at home, so that it finds your hub.",
        "Choose your account or enter your username. Then choose “Forgot your password?” and enter this code.",
        "Choose a new password, and create a new code. Each code works only once.",
    ];
    let created = format!("Created on {}.", date(Timestamp::now()));
    let works = code.opens_at.map(|at| format!(" It works from {}.", until(at))).unwrap_or_default();
    Sheet::secret(format!("Recovery code for {}", me.person.name), &about, &code.code)
        .steps("How to use it", steps)
        .table("Your account", [("Username", me.username.as_str())])
        .note(&format!("{created}{works} It stops working when you create a new one."))
}

/// Prints it. Not where [`PRINTS_SECRETS`] is false.
pub fn print_button(code: NewCode, me: Me) -> Button {
    Button::new("print", "Print")
        .icon(Icon::Named("printer"))
        .on_click(move |_, _, cx| print(recovery_sheet(&code, &me), cx))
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
        let copy = || CopyButton::new("copy", "Copy code", self.code.code.clone()).into_any_element();
        let (other, more): (AnyElement, _) = if !self.is_own {
            let link = self.code.link.clone();
            let copy_link = Button::new("copy-link", "Copy link").icon(Icon::Link).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
            });
            (copy_link.into_any_element(), Some(copy()))
        } else if PRINTS_SECRETS {
            (print_button(self.code.clone(), cx.global::<Account>().me.clone()).into_any_element(), Some(copy()))
        } else {
            (copy(), None)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(secret_groups(&self.code.code, cx))
            .child(div().text_note(&style).child(self.words.clone()))
            .child(dialog_buttons(done, other, more, cx))
    }
}
