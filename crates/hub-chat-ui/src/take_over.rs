//! A window in which the person uses a page of the assistant's browser with their own hands: to sign in to a website, or to
//! enter what only they may enter. The assistant gets nothing of the page until they are done.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, failure, online};
use hub_client::protocol::ai::{Answer, Website};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, Icon, Kind, Notice, StyledText, Tone, close_dialog, dialog_buttons,
    open_one_beside,
};
use uuid::Uuid;

use crate::live::{Gone, Live};

/// Wide enough for the pages that websites show on a computer.
const WIDTH: f32 = 1040.;
const HEIGHT: f32 = 660.;

/// Whose page it is.
enum Whose {
    /// They sign in, and the assistant can use the website as them from then on. None until the hub has opened it.
    Website(Option<Website>),
    /// The one that the assistant has open in this chat.
    Chat(Uuid),
}

struct TakeOver {
    whose: Whose,
    /// The call of the assistant that waits for it.
    call: Option<Uuid>,
    page: Option<Entity<Live>>,
    is_busy: bool,
    trouble: Option<SharedString>,
}

/// Opens a page to sign in on, for a call that waits for that if there is one.
pub fn sign_in(address: &str, call: Option<Uuid>, window: &mut Window, cx: &mut App) {
    let address = address.to_owned();
    let make = {
        let address = address.clone();
        move |window: &mut Window, cx: &mut App| cx.new(|cx| TakeOver::begin(address, call, window, cx))
    };
    open_one_beside(format!("sign in to {address}"), "Sign in to a website", px(WIDTH), make, window, cx);
}

/// Shows the page that the assistant has open in a chat.
pub fn take_over(conversation: Uuid, call: Uuid, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            let mut this = TakeOver::new(Whose::Chat(conversation), Some(call));
            this.show(conversation, window, cx);
            this
        })
    };
    open_one_beside(format!("page of {conversation}"), "Continue on the page", px(WIDTH), make, window, cx);
}

impl TakeOver {
    fn new(whose: Whose, call: Option<Uuid>) -> Self {
        Self { whose, call, page: None, is_busy: false, trouble: None }
    }

    fn begin(address: String, call: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ai = Account::session(cx).ai();
        let opened = online(cx, async move { ai.begin_sign_in(&address).await });
        let ai = Account::session(cx).ai();
        cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let id = opened.as_ref().ok().map(|website| website.id);
            let shown = this.update_in(cx, |this, window, cx| {
                match opened {
                    Ok(website) => {
                        this.show(website.id, window, cx);
                        this.whose = Whose::Website(Some(website));
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
            // They have closed the window before the page was there.
            if shown.is_err()
                && let Some(id) = id
            {
                cx.update(|_, cx| online(cx, async move { ai.cancel_sign_in(id).await }).detach()).ok();
            }
        })
        .detach();
        cx.on_release(|this, cx| this.leave(cx)).detach();
        Self::new(Whose::Website(None), call)
    }

    fn show(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.new(|cx| Live::new(id, window, cx));
        cx.subscribe(&page, |this, _, _: &Gone, cx| {
            if !this.is_busy {
                this.trouble = Some("The page was closed. Close this window and open it again.".into());
                cx.notify();
            }
        })
        .detach();
        self.page = Some(page);
    }

    /// The window was closed. Without “Done”, everything stays as it was.
    fn leave(&mut self, cx: &mut App) {
        if let Whose::Website(Some(website)) = &self.whose {
            let (ai, id) = (Account::session(cx).ai(), website.id);
            online(cx, async move { ai.cancel_sign_in(id).await }).detach();
        }
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let website = match &self.whose {
            Whose::Website(Some(website)) => Some(website.id),
            Whose::Website(None) => return,
            Whose::Chat(_) => None,
        };
        (self.is_busy, self.trouble) = (true, None);
        let (ai, call) = (Account::session(cx).ai(), self.call);
        let answer = online(cx, async move {
            if let Some(website) = website {
                ai.end_sign_in(website).await?;
            }
            match call {
                Some(call) => ai.answer(call, &Answer::AllowOnce).await,
                None => Ok(()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                match answer {
                    Ok(()) => {
                        // There is nothing left to cancel.
                        this.whose = Whose::Website(None);
                        close_dialog(window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for TakeOver {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let (title, about) = match &self.whose {
            Whose::Website(_) => (
                "Couldn't open the website",
                "Your assistant can't see this page or what you type. When you're done, it can use this website as you, \
                 and you stay signed in until you sign out in Settings.",
            ),
            Whose::Chat(_) => {
                ("Couldn't continue", "Your assistant can't see this page or what you type until you're done.")
            }
        };
        let has_page = self.page.is_some();
        let page = match &self.page {
            Some(page) => page.clone().into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(AssistantIcon::new("opens", px(22.)).working(self.trouble.is_none()))
                .into_any_element(),
        };
        let done = Button::new("done", "Done")
            .kind(Kind::Primary)
            .disabled(!has_page || self.is_busy)
            .on_click(cx.listener(|this, _, window, cx| this.done(window, cx)));
        let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(Icon::Lock.size(px(16.)).mt(px(2.)).text_color(c.accent_text))
                    .child(div().flex_1().min_w_0().text_body(&style).text_color(c.text_secondary).child(about)),
            )
            .child(
                div()
                    .h(px(HEIGHT))
                    .w_full()
                    .overflow_hidden()
                    .rounded(style.metrics.card_radius)
                    .border_1()
                    .border_color(c.divider)
                    .bg(c.subtle_hover)
                    .child(page),
            )
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, title).text(words)))
            .child(dialog_buttons(done, cancel, None, cx))
    }
}
