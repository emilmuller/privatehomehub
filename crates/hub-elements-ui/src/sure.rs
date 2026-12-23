use gpui_kit::prelude::*;
use gpui_kit::{App, Context, SharedString, Window, div, px};
use hub_ui::{ActiveStyle, Button, Kind, StyledText, close_dialog, dialog_buttons, open_dialog};

/// Asks before something that cannot be undone.
struct Sure {
    question: SharedString,
    yes: SharedString,
    then: Box<dyn Fn(&mut Window, &mut App)>,
}

impl Render for Sure {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let yes = cx.listener(|this, _, window, cx| {
            close_dialog(window, cx);
            (this.then)(window, cx);
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(self.question.clone()))
            .child(dialog_buttons(
                Button::new("yes", self.yes.clone()).kind(Kind::Danger).on_click(yes),
                Button::new("no", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}

/// Asks before something that cannot be undone. `yes` is what the button for doing it says.
pub fn make_sure(
    title: impl Into<SharedString>,
    question: impl Into<SharedString>,
    yes: impl Into<SharedString>,
    then: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let sure = Sure { question: question.into(), yes: yes.into(), then: Box::new(then) };
    open_dialog(title, px(420.), |_, cx| cx.new(|_| sure), window, cx);
}
