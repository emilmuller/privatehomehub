//! A code of four digits that lets somebody in on a computer that they share, in place of their password.

use gpui_kit::component::input::{OtpEvent, OtpState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, SharedString, Subscription, Window, div, px,
};
use hub_app::{online, words::explain};
use hub_client::Session;
use hub_ui::{ActiveStyle, CodeField, StyledText};

pub const DIGITS: usize = 4;

/// The boxes for it. They call `begins` with the first digit, and `done` with all of them after the last one.
pub fn field<V: 'static>(
    begins: fn(&mut V, &mut Context<V>),
    done: fn(&mut V, String, &mut Window, &mut Context<V>),
    window: &mut Window,
    cx: &mut Context<V>,
) -> (Entity<OtpState>, Subscription) {
    let field = cx.new(|cx| OtpState::new(DIGITS, window, cx).masked(true));
    let listens = cx.subscribe_in(&field, window, move |this, field, event, window, cx| {
        let code = field.read(cx).value().to_string();
        match event {
            OtpEvent::Change if code.len() == 1 => begins(this, cx),
            OtpEvent::Complete => done(this, code, window, cx),
            _ => {}
        }
    });
    (field, listens)
}

/// Asks for a new code, twice, and gives it to the hub.
pub struct ChooseCode {
    session: Session,
    field: Entity<OtpState>,
    /// What they typed the first time.
    first: Option<String>,
    trouble: Option<SharedString>,
    wrong: usize,
    busy: bool,
    _listens: Subscription,
}

/// The code works from now on.
pub struct CodeChosen;

impl EventEmitter<CodeChosen> for ChooseCode {}

impl ChooseCode {
    pub fn new(session: Session, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (field, listens) = field(Self::begins, Self::typed, window, cx);
        Self { session, field, first: None, trouble: None, wrong: 0, busy: false, _listens: listens }
    }

    fn begins(&mut self, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.notify();
    }

    fn typed(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.first.take() {
            None if is_obvious(&code) => {
                self.complain("That is easy to guess. Pick another one.", window, cx);
            }
            None => {
                self.first = Some(code);
                self.clear(window, cx);
            }
            Some(first) if first != code => {
                self.complain("Those were two different codes. Start again.", window, cx);
            }
            Some(_) => self.choose(code, window, cx),
        }
    }

    fn choose(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        let session = self.session.clone();
        let call = online(cx, async move { session.choose_code(&code).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => cx.emit(CodeChosen),
                    Err(error) => this.complain(explain(&error), window, cx),
                }
            })
        })
        .detach();
        cx.notify();
    }

    fn complain(&mut self, words: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = Some(words.into());
        self.wrong += 1;
        self.clear(window, cx);
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.set_value("", window, cx));
        cx.notify();
    }
}

impl Focusable for ChooseCode {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for ChooseCode {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if self.first.is_some() || self.busy { "Once more, to be sure" } else { "Your new code" };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().text_label(&cx.style()).child(label))
            .child(CodeField::new(&self.field, label).error(self.trouble.clone(), self.wrong).busy(self.busy))
    }
}

/// `0000`, `1234`, `9876` and the like.
fn is_obvious(code: &str) -> bool {
    let steps: Vec<i32> = code.as_bytes().windows(2).map(|pair| i32::from(pair[1]) - i32::from(pair[0])).collect();
    (-1..=1).any(|step| steps.iter().all(|other| *other == step))
}

#[cfg(test)]
mod tests {
    use super::is_obvious;

    #[test]
    fn codes_that_anybody_would_try() {
        assert!(["0000", "7777", "1234", "6789", "4321"].into_iter().all(is_obvious));
        assert!(!["1224", "4711", "1357", "2580"].into_iter().any(is_obvious));
    }
}
