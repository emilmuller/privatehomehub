use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, App, Context, Entity, Subscription, Task, Window, div};
use hub_app::{
    Account, HomeBackground, HomeLocation, HubIs, StaysOn, connection_line, follow_window, frame_on, keep_screen_on,
    online, remember_window,
};
use hub_client::protocol::background::Background;
use hub_ui::{
    Backdrop, Style, ground_for,
    motion::{ARRIVE, PAGE, Rise, settle},
    over_photo, set_night, set_title, show_window_menu,
};

use uuid::Uuid;

use crate::{
    desk, drives,
    home::Home,
    look,
    remember::{self, WayIn},
    sign_in_photo,
    welcome::{Arrival, Welcome},
};

/// The first window. Shows the way in, and after that Home, on a computer that has one.
pub struct Desktop {
    backdrop: Entity<Backdrop>,
    stage: Stage,
    /// The way in, for as long as it takes to fade away.
    behind_us: Option<Entity<Welcome>>,
    /// While Home fills the screen, because somebody has it hanging in the kitchen.
    stays_on: Option<StaysOn>,
    /// Reads the photo for the sign-in, once for everybody who has to sign in.
    at_the_door: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

enum Stage {
    Welcome(Entity<Welcome>),
    Inside(Entity<Home>),
}

/// What the way in tells the window: somebody is in.
pub struct Inside(pub Account);

impl Desktop {
    pub fn new(arrival: Arrival, ready: Task<()>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::from(Style::follow_system(window, cx));
        subscriptions.push(cx.observe_global::<HomeLocation>(|_, cx| look::save(cx)));
        subscriptions.push(follow_window(window, cx));
        subscriptions.push(remember_window(desk::HOME.into(), window, cx));
        subscriptions.push(cx.observe_global::<HubIs>(|_, cx| cx.notify()));
        let is_in = Account::is_in(cx);
        let backdrop = cx.new(|cx| Backdrop::new(window, cx));
        let has_scene = if is_in { look::is_scene_on_home(cx) } else { chosen_photo(cx).is_none() };
        // It would only be there for a moment.
        if !has_scene {
            backdrop.update(cx, |backdrop, cx| backdrop.wait_for_photo(window, cx));
        }
        let stage = if is_in {
            Stage::Inside(Self::home(&backdrop, window, cx))
        } else {
            let welcome = cx.new(|cx| Welcome::new(arrival, ready, window, cx));
            cx.subscribe_in(&welcome, window, Self::come_in).detach();
            // Whoever stays signed in is inside before they would see any of it.
            cx.observe_in(&welcome, window, |this, welcome, window, cx| {
                if !welcome.read(cx).may_walk_in() && matches!(this.stage, Stage::Welcome(_)) {
                    this.show_at_the_door(window, cx);
                    if desk::is_hidden(cx) {
                        cx.defer(desk::show_door);
                    }
                }
            })
            .detach();
            set_night(true, cx);
            Stage::Welcome(welcome)
        };
        Self { backdrop, stage, behind_us: None, stays_on: None, at_the_door: None, _subscriptions: subscriptions }
    }

    fn home(backdrop: &Entity<Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Entity<Home> {
        show_window_menu(window, cx);
        set_title(&cx.global::<Account>().me.hub.name.clone(), window);
        let backdrop = backdrop.clone();
        cx.new(|cx| Home::new(backdrop, window, cx))
    }

    fn come_in(&mut self, _: &Entity<Welcome>, inside: &Inside, window: &mut Window, cx: &mut Context<Self>) {
        let Inside(account) = inside;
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

    /// Back to the door. `ready` is done when whoever leaves has put their things away.
    pub fn to_the_door(&mut self, arrival: Arrival, ready: Task<()>, window: &mut Window, cx: &mut Context<Self>) {
        set_title(crate::NAME, window);
        set_night(true, cx);
        let welcome = cx.new(|cx| Welcome::new(arrival, ready, window, cx));
        cx.subscribe_in(&welcome, window, Self::come_in).detach();
        self.stage = Stage::Welcome(welcome);
        let chosen = chosen_photo(cx);
        self.backdrop.update(cx, |backdrop, cx| backdrop.leave(chosen, window, cx));
        self.at_the_door = None;
        self.show_at_the_door(window, cx);
        cx.notify();
    }

    /// Shows the background of whoever was here last, now that somebody has to sign in.
    fn show_at_the_door(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.at_the_door.is_some() {
            return;
        }
        let Some(photo) = sign_in_photo::load(cx) else {
            return self.backdrop.update(cx, |backdrop, cx| backdrop.show_scene(window, cx));
        };
        self.at_the_door = Some(cx.spawn_in(window, async move |this, cx| {
            let photo = photo.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if matches!(this.stage, Stage::Welcome(_)) {
                    this.backdrop.update(cx, |backdrop, cx| backdrop.show(photo, window, cx));
                }
            });
        }));
    }
}

/// The photo of their own that whoever was here last has as the background.
fn chosen_photo(cx: &App) -> Option<Uuid> {
    match HomeBackground::get(cx) {
        Background::Photo(photo) => Some(photo),
        Background::PhotoOfTheDay | Background::Scene(_) => None,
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
