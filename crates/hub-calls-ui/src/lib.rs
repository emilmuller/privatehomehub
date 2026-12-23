//! The windows in which people call each other.
//!
//! [`Calls`] knows what is going on and opens and closes the windows for it: `ringing` while somebody calls, `window`
//! for the call itself. The work is done by `hub-calls`, on threads of its own, so a call goes on undisturbed whatever
//! the app is busy with.

mod picture;
mod quiet;
mod ringing;
mod window;

use std::{sync::Arc, time::Duration};

use futures::{Stream, StreamExt, stream};
use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Context, Entity, Global, WeakEntity};
use hub_app::{Online, follow};
use hub_calls::{CallView, Caller, Chats, Devices, Ending, From, Setup, Stage};
use hub_client::{
    Chats as Client,
    messenger::{CallEnd, ChatView, Content, Heard, MemberRole},
};
use tokio::{
    runtime::Handle,
    sync::{
        broadcast::error::RecvError,
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    },
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Set this to try calls with made-up sound and pictures. No microphone and no camera is opened then.
const PRETEND: &str = "HOMEHUB_PRETEND_CALLS";

/// The calls of whoever is signed in.
pub struct Calls {
    client: Client,
    caller: Caller,
    calls: Vec<CallView>,
    /// The windows that ring, by call.
    ringing: Vec<(Uuid, AnyWindowHandle)>,
    /// Calls that rang, or that nobody was disturbed with.
    seen: Vec<Uuid>,
    window: Option<AnyWindowHandle>,
    is_opening: bool,
    devices: Devices,
    /// How the last call that began here ended.
    ending: Option<Ending>,
}

struct Now(WeakEntity<Calls>);

impl Global for Now {}

enum News {
    Heard(Heard),
    Calls(Vec<CallView>),
    Chats,
    Ended(Ending),
}

/// Lets the engine speak through the chats.
struct Bridge {
    client: Client,
    online: Handle,
    endings: UnboundedSender<Ending>,
}

impl Chats for Bridge {
    fn signal(&self, chat: Uuid, data: Vec<u8>) {
        let client = self.client.clone();
        self.online.spawn(async move {
            if let Err(error) = client.signal(chat, &data).await {
                tracing::warn!(%error, "the others could not be told something about a call");
            }
        });
    }

    fn key(&self, chat: Uuid, call: Uuid) -> Option<(u64, Zeroizing<[u8; 32]>)> {
        self.client.call_key(chat, call).ok()
    }

    fn over(&self, chat: Uuid, video: bool, ending: Ending) {
        // Nobody listens any more once somebody signed out.
        _ = self.endings.send(ending);
        let end = match ending {
            Ending::Done { lasted } => CallEnd::Talked { seconds: lasted.as_secs().max(1) as u32 },
            Ending::Missed => CallEnd::Missed,
            Ending::Declined => CallEnd::Declined,
            Ending::NoWay => CallEnd::Failed,
            Ending::Elsewhere => return,
        };
        if let Err(error) = self.client.say(chat, Content::Call { video, end }) {
            tracing::warn!(%error, "the chat does not know about a call");
        }
    }
}

/// Everything that the hub, the chats and the engine say, in one stream.
fn news(client: &Client, caller: &Caller, ended: UnboundedReceiver<Ending>) -> impl Stream<Item = News> + Send + use<> {
    let heard = stream::unfold(client.signals(), |mut signals| async move {
        loop {
            match signals.recv().await {
                Ok(heard) => return Some((News::Heard(heard), signals)),
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return None,
            }
        }
    });
    let calls = stream::unfold(caller.calls(), |mut calls| async move {
        calls.changed().await.ok()?;
        let now = calls.borrow_and_update().clone();
        Some((News::Calls(now), calls))
    });
    let chats = stream::unfold(client.view(), |mut view| async move {
        view.changed().await.ok()?;
        view.mark_unchanged();
        Some((News::Chats, view))
    });
    let ended = stream::unfold(ended, |mut ended| async move { Some((News::Ended(ended.recv().await?), ended)) });
    stream::select_all([heard.boxed(), calls.boxed(), chats.boxed(), ended.boxed()])
}

impl Calls {
    /// Listens for calls in these chats, for as long as somebody holds what comes back. `None` if this device cannot call.
    pub fn listen(client: Client, cx: &mut App) -> Option<Entity<Self>> {
        let setup = Setup {
            account: client.me().account,
            device: client.device(),
            pretend: std::env::var_os(PRETEND).is_some(),
            ..Setup::default()
        };
        let (endings, ended) = unbounded_channel();
        let bridge = Bridge { client: client.clone(), online: Online::handle(cx), endings };
        let caller = Caller::start(setup, bridge);
        let caller = caller.inspect_err(|error| tracing::error!(%error, "there can be no calls")).ok()?;
        let calls = cx.new(|cx| Self::new(client, caller, ended, cx));
        cx.set_global(Now(calls.downgrade()));
        Some(calls)
    }

    fn new(client: Client, caller: Caller, ended: UnboundedReceiver<Ending>, cx: &mut Context<Self>) -> Self {
        let mut news = follow(cx, news(&client, &caller, ended));
        cx.spawn(async move |this, cx| {
            while let Some(news) = news.recv().await {
                let heard = this.update(cx, |this, cx| this.hear(news, cx));
                if heard.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            // Whoever signs out hangs up.
            let ringing = this.ringing.drain(..).map(|(_, window)| window);
            for window in ringing.chain(this.window.take()).collect::<Vec<_>>() {
                cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
            }
        })
        .detach();
        Self {
            client,
            caller,
            calls: Vec::new(),
            ringing: Vec::new(),
            seen: Vec::new(),
            window: None,
            is_opening: false,
            devices: Devices::default(),
            ending: None,
        }
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Heard(Heard { chat, from, device, data }) => {
                self.caller.hear(From { chat, account: from.account, device }, &data);
            }
            News::Chats => self.caller.look_at_keys(),
            News::Ended(ending) => {
                self.ending = Some(ending);
                cx.notify();
            }
            News::Calls(calls) => {
                self.calls = calls;
                self.open_and_close(cx);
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
            window::open(cx.weak_entity(), active.video, cx);
        }
    }

    pub fn active(&self) -> Option<&CallView> {
        self.calls.iter().find(|call| call.stage != Stage::Ringing)
    }

    fn call(&self, id: Uuid) -> Option<&CallView> {
        self.calls.iter().find(|call| call.id == id)
    }

    fn use_devices(&mut self, change: impl FnOnce(&mut Devices)) {
        change(&mut self.devices);
        self.caller.use_devices(self.devices.clone());
    }

    fn chat(&self, id: Uuid) -> Option<Arc<ChatView>> {
        self.client.view().borrow().chats.iter().find(|chat| chat.id == id).cloned()
    }

    /// Who is at the other end, as a name and a person to show the picture of.
    fn other(&self, call: &CallView) -> Other {
        let Some(chat) = self.chat(call.chat) else { return Other::default() };
        let mut others = chat.members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai);
        let other = others.clone().find(|member| member.address.account == call.by).or_else(|| others.next());
        other.map(|other| Other { name: other.name.clone(), person: other.person }).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Other {
    name: String,
    person: Option<Uuid>,
}

/// Whether this chat can be called: for now, those with one other person in them.
pub fn can_call(chat: &ChatView) -> bool {
    let others = chat.members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai);
    !chat.gone && others.count() == 1
}

/// Calls everybody in a chat, or shows the call that is going on there.
pub fn call(chat: Uuid, video: bool, cx: &mut App) {
    let Some(calls) = cx.try_global::<Now>().and_then(|now| now.0.upgrade()) else { return };
    let this = calls.read(cx);
    this.caller.call(chat, video);
    if let Some(window) = this.window {
        cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.activate_window())));
    }
}

/// `0:07`, `12:30` or `1:02:03`.
fn time(lasted: Duration) -> String {
    let seconds = lasted.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}
