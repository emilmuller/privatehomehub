//! The windows in which people call each other.
//!
//! [`Calls`] knows what is going on and opens and closes the windows for it: `ringing` while somebody calls, `window`
//! for the call itself. `guests` is about people who come with a meeting link. The work is done by `hub-calls`, on
//! threads of its own, so a call goes on undisturbed whatever the app is busy with.

mod backgrounds;
mod chosen;
mod devices;
mod effects;
mod grid;
mod guests;
mod mirror;
mod picture;
mod quiet;
mod ringing;
mod settings;
mod share;
pub mod voice;
mod window;

use std::{path::PathBuf, sync::Arc};

use futures::{Stream, StreamExt, stream};
use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Context, Entity, Global, WeakEntity};
use hub_app::{Account, HubIs, Loaded, Online, StaysOn, Watched, follow, on_change, others_watch, run_with, stay_on};
use hub_call_in::{Phone, Waiting};
use hub_calls::{CallView, Caller, Devices, Ending, Look, Person, Setup, Stage};
use hub_client::{
    Chats as Client,
    messenger::ChatView,
    protocol::{
        chats::{CALLS, GoingCall},
        meet::GUESTS,
    },
};
use hub_views::{
    calls::{self, Other, how_many},
    chat::others,
};
use tokio::sync::{mpsc::UnboundedReceiver, watch::Receiver};
use uuid::Uuid;

pub use effects::open_effects;
pub use guests::{MeetingLink, can_join, change_meeting, meet, meeting_link, plan_meeting};
pub use ringing::green;
pub use settings::CALL_SETTINGS;

/// Set this to try calls with made-up sound and pictures. No microphone and no camera is opened then. If it is the path of
/// a photo, that is what the made-up camera sees.
const PRETEND: &str = "HOMEHUB_PRETEND_CALLS";

fn pretends() -> Option<PathBuf> {
    std::env::var_os(PRETEND).map(PathBuf::from)
}

/// The calls of whoever is signed in.
pub struct Calls {
    client: Client,
    caller: Caller,
    phone: Phone,
    calls: Vec<CallView>,
    /// The windows that ring, by call.
    ringing: Vec<(Uuid, AnyWindowHandle)>,
    /// Calls that rang, or that nobody was disturbed with.
    seen: Vec<Uuid>,
    window: Option<AnyWindowHandle>,
    is_opening: bool,
    devices: Devices,
    look: Look,
    /// How the last call that began here ended.
    ending: Option<Ending>,
    /// The computer does not go to sleep in the middle of a call.
    stays_on: Option<StaysOn>,
    /// The others see everything that comes up on this screen.
    shares_screen: Option<Watched>,
    /// The calls that go on in groups, also those that nobody joined on this device.
    going: Loaded<Vec<GoingCall>>,
    door: guests::Door,
}

/// The calls of whoever is signed in. `None` if this computer cannot make any, and not there at all until that is known.
struct Now(Option<WeakEntity<Calls>>);

impl Global for Now {}

enum News {
    Calls(Vec<CallView>),
    Ended(Ending),
    Waiting(Vec<Waiting>),
}

/// Everything that the engine says, in one stream.
fn news(phone: &Phone, ended: UnboundedReceiver<Ending>) -> impl Stream<Item = News> + Send + use<> {
    let ended = stream::unfold(ended, |mut ended| async move { Some((News::Ended(ended.recv().await?), ended)) });
    let calls = changes(phone.caller.calls()).map(News::Calls);
    let waiting = changes(phone.guests.waiting()).map(News::Waiting);
    stream::select(stream::select(calls, waiting), ended)
}

fn changes<T: Clone + Send + Sync + 'static>(value: Receiver<T>) -> impl Stream<Item = T> + Send + use<T> {
    stream::unfold(value, |mut value| async move {
        value.changed().await.ok()?;
        let now = value.borrow_and_update().clone();
        Some((now, value))
    })
}

impl Calls {
    /// Listens for calls in these chats, for as long as somebody holds what comes back. `None` if this device cannot call.
    pub fn listen(client: Client, cx: &mut App) -> Option<Entity<Self>> {
        let pretend = pretends();
        let pretend_view = pretend.clone().filter(|view| view.is_file());
        let setup = Setup { pretend: pretend.is_some(), pretend_view, devices: chosen::devices(), ..Setup::default() };
        let phone = Phone::start(Account::session(cx), client.clone(), setup, &Online::handle(cx));
        let calls = phone
            .inspect_err(|error| tracing::error!(%error, "there can be no calls"))
            .ok()
            .map(|(phone, ended)| cx.new(|cx| Self::new(client, phone, ended, cx)));
        cx.set_global(Now(calls.as_ref().map(Entity::downgrade)));
        calls
    }

    fn new(client: Client, phone: Phone, ended: UnboundedReceiver<Ending>, cx: &mut Context<Self>) -> Self {
        let look = chosen::look(cx);
        phone.caller.use_look(look.clone());
        let mut news = follow(cx, news(&phone, ended));
        let hears = cx.spawn(async move |this, cx| {
            while let Some(news) = news.recv().await {
                let heard = this.update(cx, |this, cx| this.hear(news, cx));
                if heard.is_err() {
                    return;
                }
            }
        });
        run_with(hears, cx);
        Loaded::follow(
            cx,
            &[CALLS],
            |this: &mut Self| &mut this.going,
            |session| async move { session.going_calls().await },
        );
        cx.observe_global::<HubIs>(|this: &mut Self, cx| {
            if *cx.global::<HubIs>() == HubIs::Away {
                this.caller.out_of_touch();
            }
            cx.notify();
        })
        .detach();
        on_change(cx, &[GUESTS], |this: &mut Self, _| this.phone.guests.look());
        // It depends on who is in which call, too.
        cx.observe_self(Self::see_to_door).detach();
        cx.on_release(|this, cx| {
            // Whoever signs out hangs up.
            let ringing = this.ringing.drain(..).map(|(_, window)| window);
            for window in ringing.chain(this.window.take()).chain(this.door.close()).collect::<Vec<_>>() {
                cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
            }
        })
        .detach();
        Self {
            client,
            caller: phone.caller.clone(),
            phone,
            calls: Vec::new(),
            ringing: Vec::new(),
            seen: Vec::new(),
            window: None,
            is_opening: false,
            devices: chosen::devices(),
            look,
            ending: None,
            stays_on: None,
            shares_screen: None,
            going: Loaded::Loading,
            door: guests::Door::default(),
        }
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Ended(ending) => {
                self.ending = Some(ending);
                cx.notify();
            }
            News::Calls(calls) => {
                self.calls = calls;
                self.open_and_close(cx);
                cx.notify();
            }
            News::Waiting(waiting) => {
                self.hear_guests(waiting);
                cx.notify();
            }
        }
    }

    /// Makes the windows fit what is going on.
    fn open_and_close(&mut self, cx: &mut Context<Self>) {
        let is_ringing = |id: Uuid| self.calls.iter().any(|call| call.id == id && call.stage == Stage::Ringing);
        let active = self.calls.iter().find(|call| call.stage != Stage::Ringing).cloned();
        let gone: Vec<AnyWindowHandle> =
            self.ringing.extract_if(.., |(call, _)| !is_ringing(*call)).map(|(_, window)| window).collect();
        if active.is_none() {
            // It says how the call ended, and closes itself.
            self.window = None;
        }
        if active.is_some() != self.stays_on.is_some() {
            let video = active.as_ref().is_some_and(|call| call.video);
            self.stays_on = active.is_some().then(|| stay_on("Call in progress", video, cx));
        }
        let shares = active.as_ref().is_some_and(|call| call.giving.screen);
        if shares != self.shares_screen.is_some() {
            self.shares_screen = shares.then(|| others_watch(cx));
            cx.refresh_windows();
        }
        self.seen.retain(|seen| self.calls.iter().any(|call| call.id == *seen));
        for window in gone {
            cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
        }

        for call in self.calls.iter().filter(|call| call.stage == Stage::Ringing) {
            if self.seen.contains(&call.id) {
                continue;
            }
            self.seen.push(call.id);
            // A film or a game that fills the screen goes on. The chat says later that somebody called.
            if !quiet::is_quiet() {
                self.caller.ring(call.id);
                ringing::open(cx.weak_entity(), call.clone(), cx);
            }
        }
        // Somebody who takes another call goes on in the same window.
        if let Some(active) = active
            && self.window.is_none()
            && !self.is_opening
        {
            self.is_opening = true;
            self.ending = None;
            let going = self.going.ready().into_iter().flatten().find(|call| call.chat == active.chat);
            // Whoever joins without a camera still sees the others.
            let video = active.video || going.is_some_and(|call| call.video);
            window::open(cx.weak_entity(), video, cx);
        }
    }

    pub fn active(&self) -> Option<&CallView> {
        self.calls.iter().find(|call| call.stage != Stage::Ringing)
    }

    fn call(&self, id: Uuid) -> Option<&CallView> {
        self.calls.iter().find(|call| call.id == id)
    }

    /// Those of whoever is signed in. Nothing if this device cannot call, or not yet.
    fn here(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<Now>()?.0.as_ref()?.upgrade()
    }

    fn use_devices(&mut self, change: impl FnOnce(&mut Devices), cx: &mut Context<Self>) {
        change(&mut self.devices);
        cx.notify();
        chosen::save_devices(&self.devices);
        self.caller.use_devices(self.devices.clone());
    }

    /// Others see it with the next picture.
    fn change_look(&mut self, change: impl FnOnce(&mut Look), cx: &mut Context<Self>) {
        change(&mut self.look);
        chosen::save_look(&self.look, cx);
        self.caller.use_look(self.look.clone());
        cx.notify();
    }

    fn chat(&self, id: Uuid) -> Option<Arc<ChatView>> {
        self.client.view().borrow().chats.iter().find(|chat| chat.id == id).cloned()
    }

    /// Who is at the other end, as a name and a person to show the picture of. In a group that is whoever called.
    fn other(&self, call: &CallView) -> Other {
        self.chat(call.chat).map(|chat| Other::of(&chat, call.by, call.group)).unwrap_or_default()
    }

    /// Somebody in a call. Guests choose their names themselves, so it says that they are guests.
    fn member(&self, call: &CallView, who: &Person) -> Other {
        Other::in_call(self.chat(call.chat).as_deref(), who.account, who.guest.as_deref())
    }

    /// Everybody who may come into a call.
    fn invited(&self, call: &CallView) -> Vec<Other> {
        self.chat(call.chat).map(|chat| others(&chat).map(Other::from).collect()).unwrap_or_default()
    }
}

/// Whether there is anybody in this chat to call, and a hub that tells them.
pub fn can_call(chat: &ChatView, cx: &App) -> bool {
    *cx.global::<HubIs>() == HubIs::There && calls::can_call(chat)
}

/// Whether a meeting can begin in this chat, also while nobody else is in it. Others can come with a link.
pub fn can_meet(chat: &ChatView, cx: &App) -> bool {
    *cx.global::<HubIs>() == HubIs::There && calls::can_meet(chat)
}

/// The call that goes on in a chat, with how many people are in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Going {
    pub people: usize,
    /// Whether it is one with pictures.
    pub video: bool,
    /// Whether this device is in it.
    pub is_here: bool,
}

impl Calls {
    /// Every chat in which people talk, to notice when that changes.
    pub fn everywhere(&self, cx: &App) -> Vec<(Uuid, usize)> {
        let active = self.active().map(|call| (call.chat, call.others.len()));
        let going = self.known(cx).into_iter().flatten().map(|call| (call.chat, call.people.len() + call.guests));
        active.into_iter().chain(going).collect()
    }

    /// The calls that go on, or `None` while the hub does not answer, because by now they may be over.
    fn known(&self, cx: &App) -> Option<&Vec<GoingCall>> {
        self.going.ready().filter(|_| *cx.global::<HubIs>() == HubIs::There)
    }
}

/// What goes on in a chat, or `None` if nobody talks there. It changes with [`Calls::everywhere`].
pub fn going(chat: Uuid, cx: &App) -> Option<Going> {
    let calls = Calls::here(cx)?;
    let calls = calls.read(cx);
    if let Some(active) = calls.active().filter(|call| call.chat == chat) {
        return Some(Going { people: active.others.len() + 1, video: active.video, is_here: true });
    }
    let going = calls.known(cx)?.iter().find(|call| call.chat == chat)?;
    Some(Going { people: how_many(going), video: going.video, is_here: false })
}

/// Calls everybody in a chat, or shows the call that is going on there.
pub fn call(chat: Uuid, video: bool, cx: &mut App) {
    let Some(calls) = Calls::here(cx) else { return };
    let this = calls.read(cx);
    this.caller.call(chat, video);
    if let Some(window) = this.window {
        cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.activate_window())));
    }
}
