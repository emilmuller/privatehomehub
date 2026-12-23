use std::time::Duration;

use hub_calls::{Caller, Chats, Ending, Entered, Entering, From, Setup};
use hub_client::{
    Chats as Client, Session,
    messenger::{CallEnd, ChatView, Content, MemberRole, MemberView},
    protocol::chats::{JoinCall, JoinedCall, LeftCall},
};
use tokio::{
    runtime::Handle,
    sync::{
        broadcast::error::RecvError,
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    },
    task::JoinSet,
};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Everybody in a chat whom a call could reach.
pub fn others(chat: &ChatView) -> impl Iterator<Item = &MemberView> + Clone {
    chat.members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai)
}

/// The calls of somebody who is signed in, in all of their chats. They end when this is dropped.
pub struct Phone {
    pub caller: Caller,
    /// Brings to the calls what happens in the chats and on the network.
    _work: JoinSet<()>,
}

impl Phone {
    /// `setup` does not have to say who this is. How calls ended that began here comes out of the channel.
    pub fn start(
        session: Session,
        client: Client,
        setup: Setup,
        online: &Handle,
    ) -> std::io::Result<(Self, UnboundedReceiver<Ending>)> {
        // Homes make up the numbers of their accounts, so only the mark of an address stands for one person.
        let setup = Setup { account: client.me().mark(), device: client.device(), ..setup };
        let (endings, ended) = unbounded_channel();
        let (signals, mut open) = unbounded_channel::<(Uuid, Vec<u8>)>();
        let (mut heard, mut view, mut turned) = (client.signals(), client.view(), session.hub().turned());
        let bridge = Bridge { client: client.clone(), session, online: online.clone(), endings, signals };
        let caller = Caller::start(setup, bridge)?;
        let mut work = JoinSet::new();
        work.spawn_on(
            async move {
                while let Some((chat, data)) = open.recv().await {
                    if let Err(error) = client.signal(chat, &data).await {
                        tracing::warn!(%error, "the others could not be told something about a call");
                    }
                }
            },
            online,
        );
        let hears = caller.clone();
        work.spawn_on(
            async move {
                loop {
                    match heard.recv().await {
                        Ok(it) => {
                            hears.hear(From { chat: it.chat, account: it.from.mark(), device: it.device }, &it.data);
                        }
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => return,
                    }
                }
            },
            online,
        );
        let looks = caller.clone();
        work.spawn_on(
            async move {
                while view.changed().await.is_ok() {
                    view.mark_unchanged();
                    looks.look_at_keys();
                }
            },
            online,
        );
        let moves = caller.clone();
        work.spawn_on(
            async move {
                while turned.changed().await.is_ok() {
                    moves.moved();
                }
            },
            online,
        );
        Ok((Self { caller, _work: work }, ended))
    }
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
        if self.is_away() {
            return true;
        }
        let mut chats = self.client.view().borrow().chats.clone().into_iter();
        // The devices of different homes only reach each other through their hubs.
        chats.any(|it| it.id == chat && (others(&it).count() > 1 || others(&it).any(|who| who.home.is_some())))
    }

    fn is_away(&self) -> bool {
        self.session.hub().is_away()
    }

    fn enter(&self, entering: Entering, answer: Box<dyn FnOnce(Option<Entered>) + Send>) {
        let (session, endings) = (self.session.clone(), self.endings.clone());
        self.online.spawn(async move {
            let Entering { chat, call, video, part, terms, again } = entering;
            let join = JoinCall { call, video, part: part.to_vec().into(), terms, flow: None };
            answer(match crate::join(&session, chat, join).await {
                Ok(JoinedCall { call, terms, others, .. }) => {
                    Some(Entered { chat, call, is_first: others.is_empty(), terms })
                }
                Err(error) => {
                    tracing::warn!(%error, "the hub lets nobody into a call");
                    if !again {
                        _ = endings.send(Ending::NoWay);
                    }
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
