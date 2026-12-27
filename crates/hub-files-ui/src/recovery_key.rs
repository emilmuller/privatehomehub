//! The recovery key: shown, printed and copied, and then a look at whether the owner's copy is any good.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, Loaded, PRINTS_SECRETS, RELEASES, failure, online, print, words};
use hub_client::protocol::{RecoveryKey, Secret};
use hub_ui::{
    ActiveStyle, Button, Field, FormGroup, Icon, StyledText, close_dialog, dialog_buttons, open_dialog, secret_groups,
};
use hub_views::backups::recovery::Recovery;
use jiff::Timestamp;

/// Only for the owner. `is_needed` if the hub doesn't know yet that they have a copy with everything on it.
pub fn show(is_needed: bool, window: &mut Window, cx: &mut App) {
    open_dialog(
        "Recovery key",
        px(596.),
        move |window, cx| cx.new(|cx| KeyForm::new(is_needed, window, cx)),
        window,
        cx,
    );
}

struct KeyForm {
    key: Loaded<RecoveryKey>,
    is_needed: bool,
    copied: bool,
    /// The key is out of sight, and they type the end of it from their copy.
    checks: bool,
    ending: Entity<InputState>,
    busy: bool,
    trouble: Option<SharedString>,
}

impl KeyForm {
    fn new(is_needed: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.key, async move { session.recovery_key().await });
        let ending = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&ending, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.check(window, cx),
            InputEvent::Change => {
                this.trouble = None;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        Self { key: Loaded::Loading, is_needed, copied: false, checks: false, ending, busy: false, trouble: None }
    }

    fn recovery(&self, cx: &App) -> Option<Recovery> {
        self.key.ready().map(|key| Recovery::new(&cx.global::<Account>().me.hub.name, key))
    }

    fn print(&mut self, cx: &mut Context<Self>) {
        let Some(recovery) = self.recovery(cx) else { return };
        print(recovery.sheet(RELEASES, &words::date(Timestamp::now())), cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(recovery) = self.recovery(cx) else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(recovery.text()));
        self.copied = true;
        cx.notify();
    }

    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ending = self.ending.read(cx).value().trim().to_owned();
        if self.busy || ending.is_empty() {
            return;
        }
        self.busy = true;
        let session = Account::session(cx);
        let checked = online(cx, async move { session.check_recovery_key(Secret::new(ending)).await });
        cx.spawn_in(window, async move |this, cx| {
            let checked = checked.await;
            this.update_in(cx, |this, window, cx| match checked {
                Ok(()) => close_dialog(window, cx),
                Err(error) => {
                    this.busy = false;
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
        cx.notify();
    }

    fn turn_to(&mut self, checks: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.checks = checks;
        self.trouble = None;
        if checks {
            window.focus(&self.ending.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn checking(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let words = "Enter the last 4 characters of the key from your copy.";
        let field = Field::new(&self.ending, "Last 4 characters").error(self.trouble.clone()).disabled(self.busy);
        self.words(words, cx).child(FormGroup::new().child(field)).child(dialog_buttons(
            Button::new("done", "Done")
                .primary()
                .busy(self.busy)
                .disabled(self.ending.read(cx).value().trim().is_empty())
                .on_click(cx.listener(|this, _, window, cx| this.check(window, cx))),
            Button::new("back", "Back")
                .leads_back()
                .on_click(cx.listener(|this, _, window, cx| this.turn_to(false, window, cx))),
            None,
            cx,
        ))
    }

    fn words(&self, words: &'static str, cx: &App) -> gpui_kit::Div {
        let style = cx.style();
        let words = div().text_body(&style).text_color(style.colors.text_secondary).child(words);
        div().flex().flex_col().gap(px(16.)).child(words)
    }
}

impl Render for KeyForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(recovery) = self.recovery(cx) else { return self.key.show(cx, |_| div().into_any_element()) };
        if self.checks {
            return self.checking(cx).into_any_element();
        }
        let style = cx.style();
        let words = "You need this key to restore a backup if the hub breaks. Without it, nobody can open your backups. \
                     Print it or save it in a password manager, and don't share it. It opens everyone's private data.";
        let printer = PRINTS_SECRETS.then(|| {
            Button::new("print-key", "Print")
                .icon(Icon::Named("printer"))
                .on_click(cx.listener(|this, _, _, cx| this.print(cx)))
        });
        let copy = Button::new("copy-key", if self.copied { "Copied" } else { "Copy" })
            .icon(if self.copied { Icon::Check } else { Icon::Copy })
            .on_click(cx.listener(|this, _, _, cx| this.copy(cx)));
        let services: Vec<&str> = recovery.services().collect();
        let also = (!services.is_empty()).then(|| {
            let words = format!("Includes your sign-in details for {}.", words::listed(&services));
            div().flex_1().min_w_0().text_caption(&style).child(words)
        });
        let buttons = div().flex().items_center().gap(px(8.)).children(printer).child(copy).children(also);
        let next = match self.is_needed {
            true => dialog_buttons(
                Button::new("next", "Next")
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| this.turn_to(true, window, cx))),
                Button::new("later", "Later").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            )
            .into_any_element(),
            false => dialog_buttons(
                Button::new("close", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx)),
                div(),
                None,
                cx,
            )
            .into_any_element(),
        };
        self.words(words, cx).child(secret_groups(&recovery.key, cx)).child(buttons).child(next).into_any_element()
    }
}
