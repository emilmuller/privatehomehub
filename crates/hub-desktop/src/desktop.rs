use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, App, Context, Entity, Subscription, Task, Window, div};
use hub_app::{
    Account, HomeLocation, HubIs, StaysOn, connection_line, follow_window, frame_on, keep_screen_on, online,
    remember_window,
};
use hub_ui::{
    Backdrop, Style, ground_for,
    motion::{ARRIVE, PAGE, Rise, settle},
    over_photo, set_night, set_title, show_window_menu,
};

use crate::{
    desk, drives,
    home::Home,
    look,
    remember::{self, Person, WayIn},
    welcome::{Arrival, Welcome},
};

/// The first window. Shows the way in, and after that Home.
pub struct Desktop {
    backdrop: Entity<Backdrop>,
    stage: Stage,
    /// The way in, for as long as it takes to fade away.
    behind_us: Option<Entity<Welcome>>,
    /// While Home fills the screen, because somebody has it hanging in the kitchen.
    stays_on: Option<StaysOn>,
    _subscriptions: Vec<Subscription>,
}

enum Stage {
    Welcome(Entity<Welcome>),
    Inside(Entity<Home>),
}

/// What the way in and Home tell the window.
pub enum Going {
    Inside(Account),
    /// Out of the hub, and next time with whatever they chose.
    Out,
    /// Somebody who used this computer before takes over.
    To(Person),
    /// Somebody new to this computer takes over.
    ToSomebody,
}

impl Desktop {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::from(Style::follow_system(window, cx));
        subscriptions.push(cx.observe_global::<HomeLocation>(|_, cx| look::save(cx)));
        subscriptions.push(follow_window(window, cx));
        subscriptions.push(remember_window(desk::HOME.into(), window, cx));
        subscriptions.push(cx.observe_global::<HubIs>(|_, cx| cx.notify()));
        let is_in = Account::is_in(cx);
        let backdrop = cx.new(|cx| Backdrop::new(window, cx));
        // It would only be there for a moment.
        if !look::is_earth_on_home(cx) {
            backdrop.update(cx, |backdrop, cx| backdrop.wait_for_photo(window, cx));
        }
        let stage = if is_in {
            Stage::Inside(Self::home(&backdrop, window, cx))
        } else {
            let welcome = cx.new(|cx| Welcome::new(Arrival::Start, Task::ready(()), window, cx));
            cx.subscribe_in(&welcome, window, Self::go).detach();
            // Whoever stays signed in is inside before they would see any of it.
            cx.observe_in(&welcome, window, |this, welcome, window, cx| {
                if !welcome.read(cx).may_walk_in() && matches!(this.stage, Stage::Welcome(_)) {
                    this.backdrop.update(cx, |backdrop, cx| backdrop.show_earth(window, cx));
                    if desk::is_hidden(cx) {
                        cx.defer(desk::show_door);
                    }
                }
            })
            .detach();
            set_night(true, cx);
            Stage::Welcome(welcome)
        };
        Self { backdrop, stage, behind_us: None, stays_on: None, _subscriptions: subscriptions }
    }

    fn home(backdrop: &Entity<Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Entity<Home> {
        show_window_menu(window, cx);
        set_title(&cx.global::<Account>().me.hub.name.clone(), window);
        let backdrop = backdrop.clone();
        let home = cx.new(|cx| Home::new(backdrop, window, cx));
        cx.subscribe_in(&home, window, Self::go).detach();
        home
    }

    fn go<V: 'static>(&mut self, _: &Entity<V>, going: &Going, window: &mut Window, cx: &mut Context<Self>) {
        match going {
            Going::Inside(account) => {
                account.clone().enter(cx);
                drives::settle(&account.session, cx);
                let stays = desk::come_in(cx);
                set_night(false, cx);
                if !stays {
                    return;
                }
                self.backdrop.update(cx, |backdrop, cx| backdrop.come_down(cx));
                let home = Self::home(&self.backdrop, window, cx);
                if let Stage::Welcome(welcome) = std::mem::replace(&mut self.stage, Stage::Inside(home)) {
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
                let ready = sign_out(cx);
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

    /// Makes room for somebody else. Whoever does not want them to get in is signed out.
    fn step_aside(cx: &mut Context<Self>) -> Task<()> {
        let is_open = remember::way_in(&Account::session(cx)) == Some(WayIn::Open);
        if is_open { Task::ready(()) } else { sign_out(cx) }
    }

    /// Back to the door. `ready` is done when whoever leaves has put their things away.
    pub fn to_the_door(&mut self, arrival: Arrival, ready: Task<()>, window: &mut Window, cx: &mut Context<Self>) {
        set_title(crate::NAME, window);
        set_night(true, cx);
        let welcome = cx.new(|cx| Welcome::new(arrival, ready, window, cx));
        cx.subscribe_in(&welcome, window, Self::go).detach();
        self.stage = Stage::Welcome(welcome);
        self.backdrop.update(cx, |backdrop, cx| backdrop.leave(window, cx));
        cx.notify();
    }
}

/// From now on it takes the code, the passkey or the password. Done when this computer has put away what is theirs.
pub fn sign_out(cx: &mut App) -> Task<()> {
    let session = Account::session(cx);
    let locked = remember::lock(&session, cx);
    // The last files still have to get there.
    let folder = drives::leave(&session, cx);
    let comes_back = remember::way_in(&session).is_some_and(WayIn::locks);
    // The hub forgets this device, unless a code or a passkey still gets in. Without a connection it may not be used
    // again from here either way.
    online(cx, async move {
        folder.await;
        if comes_back && session.lock().await.is_ok() {
            return;
        }
        if let Err(error) = session.sign_out().await {
            tracing::warn!(%error, "the hub did not hear that this device signed out");
        }
    })
    .detach();
    locked
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_on_show = window.is_fullscreen() && matches!(self.stage, Stage::Inside(_));
        if is_on_show != self.stays_on.is_some() {
            self.stays_on = is_on_show.then(|| keep_screen_on("Home in full screen", cx));
        }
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
                Stage::Inside(home) => {
                    this.child(div().size_full().child(home.clone()).rise_for(ARRIVE, 0., "inside", 0))
                }
            }))
            .children(fading);
        // The picture goes on below what is on it.
        let is_on_picture = matches!(&self.stage, Stage::Inside(home) if home.read(cx).is_on_picture());
        let connection = match is_on_picture {
            true => over_photo(cx, |cx| connection_line(cx)).into_any_element(),
            false => connection_line(cx).into_any_element(),
        };
        // The words on it are white by day as well.
        frame_on(ground_for(move |_| is_on_picture), content, window, cx).child(connection)
    }
}
