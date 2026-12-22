use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyView, Context, Entity, SharedString, StyleRefinement, Subscription, Window, div,
};
use hub_app::{Account, SignedOut, online};
use hub_ui::{
    ActiveStyle, Backdrop, Style, StyledText,
    motion::{PAGE, settle},
};

use crate::{remember, shell::Shell, welcome::Welcome};

/// The window. Shows the way in, and after that the hub itself, in front of the house.
pub struct Desktop {
    backdrop: Entity<Backdrop>,
    stage: Stage,
    /// The way in, for as long as it takes to fade away.
    behind_us: Option<Entity<Welcome>>,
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
        let backdrop = cx.new(|cx| Backdrop::new(false, window, cx));
        Self { backdrop, stage: Stage::Welcome(welcome), behind_us: None, _subscriptions: subscriptions }
    }

    fn go<V: 'static>(&mut self, _: &Entity<V>, going: &Going, window: &mut Window, cx: &mut Context<Self>) {
        match going {
            Going::Inside(account) => {
                account.clone().enter(cx);
                let shell = cx.new(|cx| Shell::new(self.backdrop.clone(), window, cx));
                cx.subscribe_in(&shell, window, Self::go).detach();
                // Somebody is home.
                self.backdrop.update(cx, |backdrop, cx| backdrop.turn_lights(true, cx));
                if let Stage::Welcome(welcome) = std::mem::replace(&mut self.stage, Stage::Inside(shell)) {
                    self.behind_us = Some(welcome);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(PAGE).await;
                        this.update(cx, |this, cx| {
                            this.behind_us = None;
                            cx.notify();
                        })
                    })
                    .detach();
                }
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
        Account::leave(cx);
        remember::forget_session(cx).detach();
        let welcome = cx.new(|cx| Welcome::signed_out(reason, window, cx));
        cx.subscribe_in(&welcome, window, Self::go).detach();
        self.stage = Stage::Welcome(welcome);
        self.backdrop.update(cx, |backdrop, cx| {
            backdrop.turn_lights(false, cx);
            backdrop.focus(true, cx);
        });
        cx.notify();
    }
}

impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let fading = self.behind_us.clone().map(|welcome| {
            div().absolute().inset_0().child(welcome).with_animation(
                "behind-us",
                Animation::new(PAGE).with_easing(settle),
                |this, t| this.opacity(1. - t),
            )
        });
        div()
            .relative()
            .size_full()
            .bg(style.colors.window)
            .font_family(style.text_font.clone())
            .text_body(&style)
            .child(self.backdrop.clone())
            .child(div().absolute().inset_0().map(|this| match &self.stage {
                Stage::Welcome(welcome) => this.child(welcome.clone()),
                // Only drawn again when something in it changes, and not for every flake of snow behind it.
                Stage::Inside(shell) => {
                    this.child(AnyView::from(shell.clone()).cached(StyleRefinement::default().size_full()))
                }
            }))
            .children(fading)
    }
}
