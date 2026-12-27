//! Calls that go through a hub: those of groups, and those with people in other homes. This only decides who may come in.
//! `hub-relay` passes on what is said, sealed as it is.
//!
//! A call is on the hub that keeps the chat. Devices of other homes come in through their own hub, which passes on their
//! packets.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use hub_homes::{FromHome, Parcel};
use hub_protocol::{
    HubKey,
    chats::{CALLS, GoingCall, JoinCall, JoinedCall, LeftCall},
};
use hub_reach::{Flow, FlowsWith};
use hub_relay::{Joining, Passing, RelayError, Way};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::{sync::oneshot, time::timeout};
use uuid::Uuid;

use crate::{
    Messages, MessagesError, Result, Sender,
    between::{By, MOST_PEOPLE},
    hub_key,
};

/// Even somebody who says nothing sends something every few seconds. After this long, they are gone.
const SILENCE: Duration = Duration::from_secs(30);

/// What this hub does for calls on other hubs.
#[derive(Default)]
pub(crate) struct FarCalls {
    /// The devices here that are in one, by chat and device. The way of a device ends when this is dropped.
    ways: Mutex<HashMap<(Uuid, Uuid), oneshot::Sender<()>>>,
    /// What goes on there, as each home said it last, and when that was.
    going: Mutex<HashMap<Uuid, (Instant, Vec<GoingCall>)>>,
}

/// What a hub sends for a device that wants to come in.
#[derive(Serialize, Deserialize)]
pub(crate) struct FarJoin {
    /// The number under which both hubs find the packets of the device.
    flow: u64,
    join: JoinCall,
}

impl From<RelayError> for MessagesError {
    fn from(error: RelayError) -> Self {
        Self::bad(match error {
            RelayError::Full => "There are too many devices in this call",
            RelayError::Terms(_) => "The hub can't reach this device",
            RelayError::Closed => "Calls aren't available right now",
            RelayError::Empty => "There is no active call",
        })
    }
}

fn joining(me: Sender, chat: Uuid, join: JoinCall) -> Result<Joining> {
    let part = join.part.0.as_slice().try_into().map_err(|_| MessagesError::bad("That is not a part"))?;
    let JoinCall { call, video, terms, .. } = join;
    Ok(Joining { chat, call, video, who: me.address, device: me.device, part, terms })
}

fn answer(joined: hub_relay::Joined) -> JoinedCall {
    let hub_relay::Joined { call, seat, terms, others } = joined;
    JoinedCall { call, seat, terms, others }
}

fn way_through(flow: &Flow) -> Way {
    let sender = flow.sender();
    Arc::new(move |packet: &[u8]| _ = sender.send(packet))
}

/// Gives on what comes from the other hub until nothing does any more.
async fn bring(mut flow: Flow, arrived: impl Fn(&[u8])) {
    while let Ok(Some(packet)) = timeout(SILENCE, flow.receive()).await {
        arrived(&packet);
    }
}

/// What is between a device of this home and a call that another hub keeps.
enum Between {
    /// At home. These are its terms.
    Sockets(Passing, serde_json::Value),
    Way(Flow),
}

async fn pass_on(device: Between, hub: Flow) {
    match device {
        Between::Sockets(passing, _) => bring(hub, |packet| passing.arrived(packet)).await,
        Between::Way(device) => {
            let (to_device, to_hub) = (device.sender(), hub.sender());
            tokio::select! {
                () = bring(hub, |packet| _ = to_device.send(packet)) => {}
                () = bring(device, |packet| _ = to_hub.send(packet)) => {}
            }
        }
    }
}

impl Messages {
    /// Whether anybody is in a call that needs this hub.
    pub async fn has_calls(&self) -> bool {
        !self.0.calls.going().await.is_empty()
    }

    /// Lets this device into the call of a chat, and begins one if there is none. `away` is there for a device that is
    /// not at home.
    pub async fn join_call(
        &self,
        me: Sender,
        chat: Uuid,
        join: JoinCall,
        away: Option<FlowsWith>,
    ) -> Result<JoinedCall> {
        // Whoever is not in the chat could not open anything, but should not even know who talks.
        self.require_member(me, chat).await?;
        let device = match (join.flow, away) {
            (Some(number), Some(away)) => Some(away.open(number)),
            (None, _) => None,
            (Some(_), None) => return Err(MessagesError::bad("This device is at home")),
        };
        let joined = match (self.keeper(chat).await?, device) {
            (None, None) => answer(self.0.calls.join(joining(me, chat, join)?).await?),
            (None, Some(device)) => self.join_through(device, me, chat, join).await?,
            (Some(keeper), device) => self.join_there(keeper, me, chat, join, device).await?,
        };
        self.note_sent(me, chat, Parcel::Call);
        Ok(joined)
    }

    /// Lets a device into a call here that this hub only reaches through `flow`.
    async fn join_through(&self, flow: Flow, who: Sender, chat: Uuid, join: JoinCall) -> Result<JoinedCall> {
        let (joined, afar) = self.0.calls.join_from_afar(joining(who, chat, join)?, way_through(&flow)).await?;
        tokio::spawn(bring(flow, move |packet| afar.arrived(packet)));
        Ok(answer(joined))
    }

    /// Lets a device of this home into a call that another hub keeps. `device` is there when it is not at home itself.
    async fn join_there(
        &self,
        keeper: Uuid,
        me: Sender,
        chat: Uuid,
        join: JoinCall,
        device: Option<Flow>,
    ) -> Result<JoinedCall> {
        let number = Uuid::new_v4().as_u64_pair().0;
        let flow = self.0.homes.flow(keeper, number)?;
        let between = match device {
            // It has hidden where it is, and does with the packets what this hub would do.
            Some(device) => Between::Way(device),
            None => Between::Sockets(Passing::open(None, way_through(&flow)), join.terms.clone()),
        };
        let join = match &between {
            Between::Way(_) => JoinCall { flow: None, ..join },
            Between::Sockets(_, device) => JoinCall { terms: Passing::hide(device)?, ..join },
        };
        let asks = By { by: me, what: FarJoin { flow: number, join } };
        let mut joined: JoinedCall = self.0.homes.post(keeper, &format!("/chats/{chat}/call"), &asks).await?;
        if let Between::Sockets(passing, device) = &between {
            joined.terms = passing.agree(device, joined.terms)?;
        }

        let (stop, stopped) = oneshot::channel();
        // Ends the way that the device had before, if it lost it.
        self.0.far_calls.ways.lock().insert((chat, me.device), stop);
        let this = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = stopped => {}
                () = pass_on(between, flow) => {}
            }
            this.0.far_calls.ways.lock().retain(|_, way| !way.is_closed());
        });
        Ok(joined)
    }

    /// The same for a device in another home, whose hub asks.
    pub(crate) async fn join_from(&self, home: &FromHome, by: Sender, chat: Uuid, join: FarJoin) -> Result<JoinedCall> {
        self.require_member(by, chat).await?;
        let FarJoin { flow, join } = join;
        self.join_through(self.0.homes.flow(home.id, flow)?, by, chat, join).await
    }

    pub async fn leave_call(&self, me: Sender, chat: Uuid) -> Result<LeftCall> {
        if let Some(keeper) = self.keeper(chat).await? {
            self.0.far_calls.ways.lock().remove(&(chat, me.device));
            let path = format!("/chats/{chat}/call/left");
            return Ok(self.0.homes.post(keeper, &path, &By { by: me, what: () }).await?);
        }
        self.leave_here(me, chat).await
    }

    pub(crate) async fn leave_here(&self, who: Sender, chat: Uuid) -> Result<LeftCall> {
        let left = self.0.calls.leave(chat, who.address, who.device).await.ok_or(MessagesError::NotFound)?;
        Ok(LeftCall { was_last: left.was_last, seconds: left.lasted.map(|lasted| lasted.as_secs() as u32) })
    }

    /// The calls that go on in the chats of this person.
    pub async fn going_calls(&self, me: Sender) -> Result<Vec<GoingCall>> {
        let mut going: Vec<(HubKey, GoingCall)> =
            self.going_here().await.into_iter().map(|call| (self.0.key, call)).collect();
        {
            let far = self.0.far_calls.going.lock();
            for home in self.0.homes.connected() {
                let Some((since, calls)) = far.get(&home.id) else { continue };
                let more = since.elapsed().as_secs() as u32;
                going.extend(
                    calls.iter().map(|call| {
                        (home.key, GoingCall { seconds: call.seconds.saturating_add(more), ..call.clone() })
                    }),
                );
            }
        }
        if going.is_empty() {
            return Ok(Vec::new());
        }
        // Only the keeper knows about the calls of a chat.
        let chats = self.keepers(me).await?;
        let is_mine = |(keeper, call): &(HubKey, GoingCall)| chats.get(&call.chat) == Some(keeper);
        Ok(going.into_iter().filter(is_mine).map(|(_, call)| call).collect())
    }

    /// The chats of this person, with the home that keeps each.
    pub(crate) async fn keepers(&self, me: Sender) -> Result<HashMap<Uuid, HubKey>> {
        let chats: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
            "select c.id, c.keeper from members m join chats c on c.id = m.chat where m.home = $1 and m.account = $2",
        )
        .bind(&me.address.home.0[..])
        .bind(me.address.account)
        .fetch_all(&self.0.pool)
        .await?;
        let locked = self.locked(me.address, None).await?;
        let open = chats.into_iter().filter(|(chat, _)| !locked.contains(chat));
        Ok(open.map(|(chat, keeper)| (chat, hub_key(keeper))).collect())
    }

    async fn going_here(&self) -> Vec<GoingCall> {
        let going = self.0.calls.going().await.into_iter().map(|call| GoingCall {
            chat: call.chat,
            call: call.call,
            video: call.video,
            people: call.people,
            guests: call.guests.len(),
            seconds: call.lasted.as_secs() as u32,
        });
        going.collect()
    }

    /// The calls here that people of another home may come into.
    pub(crate) async fn going_for(&self, home: &FromHome) -> Result<Vec<GoingCall>> {
        let mut going = self.going_here().await;
        if !going.is_empty() {
            let theirs = self.visited(home).await?;
            going.retain(|call| theirs.iter().any(|(chat, _)| *chat == call.chat));
        }
        Ok(going)
    }

    /// Tells the members of a chat whenever somebody comes into its call or leaves it.
    pub(crate) async fn follow_calls(self) {
        let mut changed = self.0.changed_calls.lock().await;
        while let Some(chat) = changed.recv().await {
            self.0.guests.look_at_calls(&self.0.calls.going().await);
            if let Err(error) = self.tell_chat_and_homes(chat, CALLS).await {
                tracing::warn!("Nobody hears of a change in a call: {error}");
            }
        }
    }

    /// Tells everybody in a chat that is kept here that there is something new about a topic.
    pub(crate) async fn tell_chat_and_homes(&self, chat: Uuid, topic: &str) -> Result<()> {
        self.tell_here(chat, topic).await?;
        let members = self.members(chat).await?;
        let homes = self.0.homes.connected().into_iter();
        for home in homes.filter(|home| members.iter().any(|who| who.home == home.key)) {
            self.0.homes.tell(home.id, topic);
        }
        Ok(())
    }

    /// Asks another home which calls go on there.
    pub(crate) async fn learn_calls(&self, home: Uuid) -> Result<()> {
        let calls: Vec<GoingCall> = self.0.homes.list(home, "/chats/calls", MOST_PEOPLE).await?;
        for call in &calls {
            if matches!(self.keeper(call.chat).await, Err(MessagesError::NotFound)) {
                // It called before this hub heard of the chat.
                self.catch_up(home, call.chat).await?;
            }
        }
        self.keep_going(home, calls).await;
        Ok(())
    }

    /// Notes what goes on in another home, which is nothing if it cannot be reached.
    pub(crate) async fn keep_going(&self, home: Uuid, calls: Vec<GoingCall>) {
        let mut chats: Vec<Uuid> = calls.iter().map(|call| call.chat).collect();
        let before = self.0.far_calls.going.lock().insert(home, (Instant::now(), calls));
        chats.extend(before.into_iter().flat_map(|(_, calls)| calls).map(|call| call.chat));
        chats.sort_unstable();
        chats.dedup();
        for chat in chats {
            if let Err(error) = self.tell_here(chat, CALLS).await {
                tracing::warn!("Nobody hears of a call in another home: {error}");
            }
        }
    }
}
