use gpui_kit::prelude::*;
use gpui_kit::{BorrowAppContext, Context, Entity, SharedString, Subscription, Window, div};
use hub_app::{Account, SignedOut, online};
use hub_ui::{ActiveStyle, Style, StyledText};

use crate::{remember, shell::Shell, welcome::Welcome};

/// The window. Shows the way in, and after that the hub itself.
pub struct Desktop {
    stage: Stage,
    _subscriptions: Vec<Subscription>,
}

enum Stage {
    Welcome(Entity<Welcome>),
    Inside(Entity<Shell>),
}

/// What the way in and the hub itself tell the window.
pub enum Going {
    Inside(Account),
    Out,
}

impl Desktop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::from(Style::follow_system(window, cx));
        subscriptions.push(cx.observe_global_in::<SignedOut>(window, |this, window, cx| {
            let signed_out = std::mem::take(&mut cx.global_mut::<SignedOut>().0);
            if signed_out && matches!(this.stage, Stage::Inside(_)) {
                this.leave(Some("You were signed out on this device.".into()), window, cx);
            }
        }));
        let welcome = cx.new(|cx| Welcome::new(window, cx));
        cx.subscribe_in(&welcome, window, Self::go).detach();
        Self { stage: Stage::Welcome(welcome), _subscriptions: subscriptions }
    }

    fn go<V: 'static>(&mut self, _: &Entity<V>, going: &Going, window: &mut Window, cx: &mut Context<Self>) {
        match going {
            Going::Inside(account) => {
                cx.set_global(account.clone());
                let shell = cx.new(|cx| Shell::new(window, cx));
                cx.subscribe_in(&shell, window, Self::go).detach();
                self.stage = Stage::Inside(shell);
                cx.notify();
            }
            Going::Out => {
                let session = Account::session(cx);
                // The hub forgets this device. Without a connection it still may not be used again from here.
                online(cx, async move {
                    if let Err(error) = session.sign_out().await {
                        tracing::warn!(%error, "the hub did not hear that this device signed out");
                    }
                })
                .detach();
                self.leave(None, window, cx);
            }
        }
    }

    fn leave(&mut self, reason: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        remember::forget_session(cx).detach();
        let welcome = cx.new(|cx| Welcome::signed_out(reason, window, cx));
        cx.subscribe_in(&welcome, window, Self::go).detach();
        self.stage = Stage::Welcome(welcome);
        cx.notify();
    }
}

impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        div().size_full().bg(style.colors.window).font_family(style.text_font.clone()).text_body(&style).map(|this| {
            match &self.stage {
                Stage::Welcome(welcome) => this.child(welcome.clone()),
                Stage::Inside(shell) => this.child(shell.clone()),
            }
        })
    }
}
