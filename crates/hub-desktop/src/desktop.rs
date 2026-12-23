use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, Context, Entity, SharedString, Subscription, Task, Window, div};
use hub_app::{Account, HomeLocation, frame, online, remember_window};
use hub_ui::{
    Backdrop, Style,
    motion::{PAGE, settle},
    set_rail,
};

use crate::{
    desk, look,
    remember::{self, Person},
    shell::{Place, Shell},
    welcome::{Arrival, Welcome},
};

/// A main window. Shows the way in, and after that the hub itself.
pub struct Desktop {
    backdrop: Entity<Backdrop>,
    stage: Stage,
    /// The way in, for as long as it takes to fade away.
    behind_us: Option<Entity<Welcome>>,
    /// Where to go once somebody is in.
    wanted: Option<Place>,
    _subscriptions: Vec<Subscription>,
}

enum Stage {
    Welcome(Entity<Welcome>),
    Inside(Entity<Shell>),
}

/// What the way in and the hub itself tell the window.
pub enum Going {
    Inside(Account),
    /// Out of the hub, and next time with the password again.
    Out,
    /// Somebody who used this computer before takes over.
    To(Person),
    /// Somebody new to this computer takes over.
    ToSomebody,
}

impl Desktop {
    /// `name` is under which its place on the screen is remembered, if it is.
    pub fn new(name: Option<SharedString>, wanted: Option<Place>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::from(Style::follow_system(window, cx));
        subscriptions.push(cx.observe_global::<HomeLocation>(|_, cx| look::save(cx)));
        subscriptions.push(cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                desk::used(window.window_handle().window_id(), cx);
            }
        }));
        subscriptions.extend(name.map(|name| remember_window(name, window, cx)));
        let is_in = Account::is_in(cx);
        let backdrop = cx.new(|cx| Backdrop::new(is_in, window, cx));
        let stage = if is_in {
            Stage::Inside(Self::shell(wanted, &backdrop, window, cx))
        } else {
            let welcome = cx.new(|cx| Welcome::new(Arrival::Start, Task::ready(()), window, cx));
            cx.subscribe_in(&welcome, window, Self::go).detach();
            Stage::Welcome(welcome)
        };
        Self { backdrop, stage, behind_us: None, wanted, _subscriptions: subscriptions }
    }

    fn shell(
        place: Option<Place>,
        backdrop: &Entity<Backdrop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Shell> {
        let place = place.unwrap_or_else(desk::first_place);
        let shell = cx.new(|cx| Shell::new(place, backdrop.clone(), window, cx));
        cx.subscribe_in(&shell, window, Self::go).detach();
        shell
    }

    /// What it shows, unless nobody is in.
    pub fn place(&self, cx: &gpui_kit::App) -> Option<Place> {
        match &self.stage {
            Stage::Inside(shell) => Some(shell.read(cx).place()),
            Stage::Welcome(_) => None,
        }
    }

    pub fn open(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        match &self.stage {
            Stage::Inside(shell) => shell.update(cx, |shell, cx| shell.open(place, window, cx)),
            Stage::Welcome(_) => self.wanted = Some(place),
        }
    }

    pub fn turn(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Stage::Inside(shell) = &self.stage {
            shell.update(cx, |shell, cx| match forward {
                true => shell.go_forward(window, cx),
                false => shell.go_back(window, cx),
            });
        }
    }

    fn go<V: 'static>(&mut self, _: &Entity<V>, going: &Going, window: &mut Window, cx: &mut Context<Self>) {
        match going {
            Going::Inside(account) => {
                account.clone().enter(cx);
                desk::come_in(cx);
                let shell = Self::shell(self.wanted.take(), &self.backdrop, window, cx);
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
                let ready = Self::sign_out(cx);
                desk::leave(Arrival::SignedOut(None), ready, cx);
            }
            Going::To(person) => {
                let ready = Self::step_aside(cx);
                desk::leave(Arrival::Person(person.clone()), ready, cx);
            }
            Going::ToSomebody => {
                let hub = Account::session(cx).hub().clone();
                let ready = Self::step_aside(cx);
                desk::leave(Arrival::Somebody(hub), ready, cx);
            }
        }
    }

    /// Makes room for somebody else. Whoever wants to be asked for their password is signed out.
    fn step_aside(cx: &Context<Self>) -> Task<()> {
        if remember::stays(&Account::session(cx)) == Some(true) { Task::ready(()) } else { Self::sign_out(cx) }
    }

    fn sign_out(cx: &Context<Self>) -> Task<()> {
        let session = Account::session(cx);
        let locked = remember::lock(&session, cx);
        // The hub forgets this device. Without a connection it still may not be used again from here.
        online(cx, async move {
            if let Err(error) = session.sign_out().await {
                tracing::warn!(%error, "the hub did not hear that this device signed out");
            }
        })
        .detach();
        locked
    }

    /// Back to the door. `ready` is done when whoever leaves has put their things away.
    pub fn to_the_door(&mut self, arrival: Arrival, ready: Task<()>, window: &mut Window, cx: &mut Context<Self>) {
        set_rail(gpui_kit::px(0.), window, cx);
        window.set_window_title(crate::NAME);
        let welcome = cx.new(|cx| Welcome::new(arrival, ready, window, cx));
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fading = self.behind_us.clone().map(|welcome| {
            div().absolute().inset_0().child(welcome).with_animation(
                "behind-us",
                Animation::new(PAGE).with_easing(settle),
                |this, t| this.opacity(1. - t),
            )
        });
        let content = div()
            .relative()
            .size_full()
            .child(self.backdrop.clone())
            .child(div().absolute().inset_0().map(|this| match &self.stage {
                Stage::Welcome(welcome) => this.child(welcome.clone()),
                Stage::Inside(shell) => this.child(shell.clone()),
            }))
            .children(fading);
        frame(content, window, cx)
    }
}
