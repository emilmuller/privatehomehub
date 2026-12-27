//! Getting back in without the password, and making sure that this works the next time.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Window, div, px};
use hub_app::{
    online,
    words::{explain, until},
};
use hub_client::{
    Error, Hub, NewCode,
    protocol::{LinkDetails, Me, normalize_username},
};
use hub_pages_ui::{KEEP, print_button};
use hub_ui::{
    ActiveStyle, Button, CopyButton, Icon, InView, Link, StyledText, motion::Appears, progress_ring, secret_groups,
    smooth, switch,
};
use jiff::Timestamp;

use super::{
    Ask, Step, Welcome,
    view::{GAP, column, heading},
};
use crate::remember::Known;

/// How many letters and digits the recovery key of the backups has, which people may take for this.
const BACKUP_KEY: usize = 14 * 4;

/// How often it looks whether a code works by now.
const LOOKS_EVERY: Duration = Duration::from_secs(60);

impl Welcome {
    /// They don't remember their password.
    pub(super) fn use_recovery_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Step::SignIn { hub, who } = &self.step {
            let step = Step::Recover { hub: hub.clone(), who: who.clone() };
            self.help = InView::default();
            self.go_to(step, window, cx);
        }
    }

    pub(super) fn submit_recovery_code(&mut self, hub: Hub, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.form.text(Ask::RecoveryCode, cx);
        if code.trim().is_empty() {
            return self.complain(Ask::RecoveryCode, "Enter your recovery code.", window, cx);
        }
        if code.chars().filter(char::is_ascii_alphanumeric).count() == BACKUP_KEY {
            let words = "This is the recovery key for the hub's backups. It can't open an account.";
            return self.complain(Ask::RecoveryCode, words, window, cx);
        }
        let look = {
            let hub = hub.clone();
            async move { hub.open_code(&code).await }
        };
        self.wait_for(look, window, cx, |this, (link, details), window, cx| {
            this.open_link(hub, link, details, window, cx);
        });
    }

    /// Goes on as soon as the code of this page works.
    pub(super) fn wait_until_it_works(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Waits { hub, link, .. } = &self.step else { return };
        let (hub, link) = (hub.clone(), link.clone());
        self.keep_trying = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOKS_EVERY).await;
                let look = {
                    let (hub, link) = (hub.clone(), link.clone());
                    async move { hub.inspect(&link).await }
                };
                let Ok(look) = this.update(cx, |_, cx| online(cx, look)) else { return };
                let seen = look.await;
                let (hub, link) = (hub.clone(), link.clone());
                let shown = this.update_in(cx, |_, window, cx| {
                    // Going on replaces this very task, so that must not happen from inside it.
                    cx.defer_in(window, move |this, window, cx| match seen {
                        Ok(details) if !waits(&details) => {
                            this.step = Step::Looking;
                            this.open_link(hub, link, details, window, cx);
                        }
                        // Somebody has denied it.
                        Err(error @ Error::Refused(_)) => {
                            this.go_back(window, cx);
                            this.trouble = Some(explain(&error).into());
                            cx.notify();
                        }
                        _ => {}
                    });
                });
                if shown.is_err() {
                    return;
                }
            }
        }));
    }

    pub(super) fn submit_new_recovery_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Whoever presses Enter once too often must not lose the code.
        let Step::NewRecoveryCode { account, code: None, .. } = &self.step else { return };
        let session = account.session.clone();
        self.wait_for(async move { session.new_recovery_code().await }, window, cx, |this, new, _, _| {
            if let Step::NewRecoveryCode { code, .. } = &mut this.step {
                *code = Some(new);
            }
        });
    }

    /// From the page with a new recovery code, or without one.
    fn leave_new_recovery_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Step::NewRecoveryCode { account, new_here, .. } = &self.step {
            let (account, new_here) = (account.clone(), *new_here);
            self.ask_next(account, new_here, window, cx);
        }
    }

    pub(super) fn recover(&self, home: &str, who: Option<&Known>, cx: &mut Context<Self>) -> Div {
        let text = format!("Enter your recovery code to choose a new password for {home}.");
        let typed = normalize_username(&self.form.text(Ask::Username, cx)).ok();
        let username = who.map(|known| known.person.username.clone()).or(typed);
        let help = cx.listener(|this, _, _, cx| {
            (this.shows_help, this.help) = (!this.shows_help, InView::default());
            cx.notify();
        });
        let ways = self.shows_help.then(|| {
            let ways = other_ways(username.as_deref().unwrap_or("USERNAME"), cx);
            div().relative().child(self.help.mark(&self.scroll)).child(ways)
        });
        column()
            .child(heading("Account recovery", text, cx))
            .child(self.notice(cx))
            .child(
                self.field(Ask::RecoveryCode, "Recovery code")
                    .icon(Icon::Key)
                    .hint("Three or six groups of four letters and digits."),
            )
            .child(self.go_on("Continue", cx))
            .child(div().flex().child(Link::new("no-code", "I don't have a recovery code", help)))
            .child(smooth("help").in_gap(GAP).children(ways))
    }

    pub(super) fn waits(&self, opens_at: Timestamp, cx: &mut Context<Self>) -> Div {
        let text = format!(
            "It works from {}. Until then, you're notified on all your devices and can deny it, in case someone else \
             asked for it.",
            until(opens_at)
        );
        column()
            .child(heading("Your code doesn't work yet", text, cx))
            .child(self.notice(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_body(&cx.style())
                    .child(progress_ring("waits", px(18.), cx))
                    .child(div().flex_1().min_w_0().child("Leave this page open, or enter the code again later.")),
            )
            .child(div().text_caption(&cx.style()).child("The waiting time only counts while the hub is on."))
    }

    /// For whoever comes back with a recovery code.
    pub(super) fn sign_out_others(&self, cx: &mut Context<Self>) -> Div {
        let pick = cx.listener(|this, on: &bool, _, cx| {
            this.signs_out_others = *on;
            cx.notify();
        });
        let on = self.signs_out_others;
        let choice =
            switch("sign-out-others", "Sign out my other devices", on, cx, move |on, window, cx| pick(&on, window, cx));
        let about = "Keep this on if you lost a device or someone else may know your password.";
        let about = div().text_caption(&cx.style()).child(about);
        div().flex().flex_col().gap(px(6.)).child(div().flex().child(choice)).child(about)
    }

    pub(super) fn new_recovery_code(&self, me: &Me, code: Option<&NewCode>, cx: &mut Context<Self>) -> Div {
        let Some(code) = code else {
            let text = "If you forget your password or lose your devices, this code signs you in. Your data is private, so \
                        an administrator can't reset your password.";
            let not_now = cx.listener(|this, _, window, cx| this.leave_new_recovery_code(window, cx));
            return column()
                .child(heading("Create a recovery code", text, cx))
                .child(self.notice(cx))
                .child(self.go_on("Create recovery code", cx))
                .child(div().flex().child(Link::new("not-now", "Not now", not_now)));
        };
        let saved = cx.listener(|this, _, window, cx| this.leave_new_recovery_code(window, cx));
        column()
            .child(heading("Save your recovery code", KEEP, cx))
            .child(secret_groups(&code.code, cx))
            .child(div().flex().gap(px(8.)).child(print_button(code.clone(), me.clone())).child(CopyButton::new(
                "copy",
                "Copy code",
                code.code.clone(),
            )))
            .child(Button::new("saved", "I've saved it").primary().large().wide().on_click(saved))
    }
}

/// Whether the code that this is about still has to wait.
fn waits(details: &LinkDetails) -> bool {
    details.recovery.as_ref().is_some_and(|recovery| recovery.opens_at.is_some())
}

/// What helps those who have no code, the best first.
fn other_ways(username: &str, cx: &Context<Welcome>) -> Div {
    let style = cx.style();
    let command = format!("homehub-server recover {username}");
    let command = div().text_code(&style).child(command).into_any_element();
    let ways: [(_, _, Option<AnyElement>); 5] = [
        (
            "Another device where you're signed in",
            "Create a recovery code there under “Sign-in and security”. It works after 24 hours.",
            None,
        ),
        (
            "A recovery contact",
            "If you chose someone, ask them to create a code for you under “Sign-in and security”.",
            None,
        ),
        ("A child account", "Whoever manages your account can reset your password under “People”.", None),
        (
            "Your own hub",
            "If you're its owner, run this command on the hub's computer. The code works after 3 days.",
            Some(command),
        ),
        (
            "A new account",
            "If nothing else works, an administrator can create a new account for you. Your old private data stays \
             locked.",
            None,
        ),
    ];
    div().flex().flex_col().gap(px(14.)).children(ways.into_iter().enumerate().map(|(turn, (title, text, more))| {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().text_label(&style).child(title))
            .child(div().text_note(&style).child(text))
            .children(more)
            .appears(("way", turn))
    }))
}
