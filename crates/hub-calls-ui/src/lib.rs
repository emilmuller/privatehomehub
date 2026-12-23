//! The windows in which people call each other.
//!
//! [`Calls`] knows what is going on and opens and closes the windows for it: `ringing` while somebody calls, `window`
//! for the call itself. The work is done by `hub-calls`, on threads of its own, so a call goes on undisturbed whatever
//! the app is busy with.

mod chosen;
mod grid;
mod picture;
mod quiet;
mod ringing;
mod window;

use std::{sync::Arc, time::Duration};

use futures::{Stream, StreamExt, stream};
use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Context, Entity, Global, WeakEntity};
use hub_app::{Account, Loaded, Online, follow};
use hub_calls::{CallView, Caller, Chats, Devices, Ending, Entered, Entering, From, Setup, Stage};
use hub_client::{
    Chats as Client, Session,
    messenger::{CallEnd, ChatView, Content, Heard, MemberRole, MemberView, Reach},
    protocol::chats::{CALLS, GoingCall, JoinCall, JoinedCall, LeftCall},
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

pub use ringing::GREEN;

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
    /// The calls that go on in groups, also those that nobody joined on this device.
    going: Loaded<Vec<GoingCall>>,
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
#[derive(Clone)]
struct Bridge {
    client: Client,
    session: Session,
    online: Handle,
    endings: UnboundedSender<Ending>,
    /// What to tell the others, one after the other.
    signals: UnboundedSender<(Uuid, Vec<u8>)>,
}

impl Chats for Bridge {
    fn signal(&self, chat: Uuid, data: Vec<u8>) {
        _ = self.signals.send((chat, data));
    }

    fn key(&self, chat: Uuid, call: Uuid) -> Option<(u64, Zeroizing<[u8; 32]>)> {
        self.client.call_key(chat, call).ok()
    }

    fn over(&self, chat: Uuid, video: bool, ending: Ending) {
        // Nobody listens any more once somebody signed out.
        _ = self.endings.send(ending);
        self.write(chat, video, ending);
    }

    fn is_group(&self, chat: Uuid) -> bool {
        self.client.view().borrow().chats.iter().any(|it| it.id == chat && others(it).count() > 1)
    }

    fn goes_through_hub(&self, chat: Uuid) -> bool {
        let mut chats = self.client.view().borrow().chats.clone().into_iter();
        // The devices of different homes only reach each other through their hubs.
        chats.any(|it| it.id == chat && (others(&it).count() > 1 || others(&it).any(|who| who.home.is_some())))
    }

    fn enter(&self, entering: Entering, answer: Box<dyn FnOnce(Option<Entered>) + Send>) {
        let (session, endings) = (self.session.clone(), self.endings.clone());
        self.online.spawn(async move {
            let Entering { chat, call, video, part, terms } = entering;
            let join = JoinCall { call, video, part: part.to_vec().into(), terms };
            answer(match session.join_call(chat, &join).await {
                Ok(JoinedCall { call, terms, others, .. }) => {
                    Some(Entered { chat, call, is_first: others.is_empty(), terms })
                }
                Err(error) => {
                    tracing::warn!(%error, "the hub lets nobody into a call");
                    _ = endings.send(Ending::NoWay);
                    None
                }
            });
        });
    }

    fn leave(&self, chat: Uuid, video: bool) {
        let this = self.clone();
        self.online.spawn(async move {
            match this.session.leave_call(chat).await {
                Ok(LeftCall { was_last: true, seconds }) => {
                    let talked = |seconds| Ending::Done { lasted: Duration::from_secs(u64::from(seconds)) };
                    // Between two people, whoever called says it.
                    if !this.is_group(chat) {
                        return;
                    }
                    this.write(chat, video, seconds.map_or(Ending::Missed, talked));
                }
                Ok(_) => {}
                // It notices by itself after a while.
                Err(error) => tracing::debug!(%error, "the hub does not know that somebody left a call"),
            }
        });
    }
}

impl Bridge {
    /// Leaves in the chat that there was a call.
    fn write(&self, chat: Uuid, video: bool, ending: Ending) {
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
            // Homes make up the numbers of their accounts, so only the mark of an address stands for one person.
            account: client.me().mark(),
            device: client.device(),
            pretend: std::env::var_os(PRETEND).is_some(),
            devices: chosen::load(),
            ..Setup::default()
        };
        let (endings, ended) = unbounded_channel();
        let (signals, mut open) = unbounded_channel::<(Uuid, Vec<u8>)>();
        let telling = client.clone();
        Online::handle(cx).spawn(async move {
            while let Some((chat, data)) = open.recv().await {
                if let Err(error) = telling.signal(chat, &data).await {
                    tracing::warn!(%error, "the others could not be told something about a call");
                }
            }
        });
        let bridge = Bridge {
            client: client.clone(),
            session: Account::session(cx),
            online: Online::handle(cx),
            endings,
            signals,
        };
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
        Loaded::follow(
            cx,
            &[CALLS],
            |this: &mut Self| &mut this.going,
            |session| async move { session.going_calls().await },
        );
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
            devices: chosen::load(),
            ending: None,
            going: Loaded::Loading,
        }
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Heard(Heard { chat, from, device, data }) => {
                self.caller.hear(From { chat, account: from.mark(), device }, &data);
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

    fn use_devices(&mut self, change: impl FnOnce(&mut Devices)) {
        change(&mut self.devices);
        chosen::save(&self.devices);
        self.caller.use_devices(self.devices.clone());
    }

    fn chat(&self, id: Uuid) -> Option<Arc<ChatView>> {
        self.client.view().borrow().chats.iter().find(|chat| chat.id == id).cloned()
    }

    /// Who is at the other end, as a name and a person to show the picture of. In a group that is whoever called.
    fn other(&self, call: &CallView) -> Other {
        let Some(chat) = self.chat(call.chat) else { return Other::default() };
        let mut all = others(&chat);
        let other = all.clone().find(|member| member.address.mark() == call.by).or_else(|| all.next());
        let other = other.map(Other::from).unwrap_or_default();
        if call.group { Other { group: Some(chat.title.clone()), ..other } } else { other }
    }

    /// Somebody in the chat of a call.
    fn member(&self, call: &CallView, who: Uuid) -> Other {
        let chat = self.chat(call.chat);
        let member = chat.as_ref().and_then(|it| it.members.iter().find(|member| member.address.mark() == who));
        member.map(Other::from).unwrap_or_default()
    }

    /// Everybody who may come into a call.
    fn invited(&self, call: &CallView) -> Vec<Other> {
        self.chat(call.chat).map(|chat| others(&chat).map(Other::from).collect()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Other {
    name: String,
    person: Option<Uuid>,
    /// The name of the chat, if there are more people in it.
    group: Option<String>,
}

impl Other {
    /// Whom a call is with.
    fn title(&self) -> &str {
        self.group.as_deref().unwrap_or(&self.name)
    }
}

impl std::convert::From<&MemberView> for Other {
    fn from(member: &MemberView) -> Self {
        Self { name: member.name.clone(), person: member.person, group: None }
    }
}

fn others(chat: &ChatView) -> impl Iterator<Item = &MemberView> + Clone {
    chat.members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai)
}

/// Whether there is anybody in this chat to call.
pub fn can_call(chat: &ChatView) -> bool {
    !chat.gone && others(chat).any(|who| who.reach == Reach::Here)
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
    pub fn everywhere(&self) -> Vec<(Uuid, usize)> {
        let active = self.active().map(|call| (call.chat, call.others.len()));
        let going = self.going.ready().into_iter().flatten().map(|call| (call.chat, call.people.len()));
        active.into_iter().chain(going).collect()
    }
}

/// What goes on in a chat, or `None` if nobody talks there. It changes with [`Calls::everywhere`].
pub fn going(chat: Uuid, cx: &App) -> Option<Going> {
    let calls = cx.try_global::<Now>()?.0.upgrade()?;
    let calls = calls.read(cx);
    if let Some(active) = calls.active().filter(|call| call.chat == chat) {
        return Some(Going { people: active.others.len() + 1, video: active.video, is_here: true });
    }
    let going = calls.going.ready()?.iter().find(|call| call.chat == chat)?;
    let mut people = going.people.clone();
    people.sort_unstable();
    people.dedup();
    Some(Going { people: people.len(), video: going.video, is_here: false })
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
