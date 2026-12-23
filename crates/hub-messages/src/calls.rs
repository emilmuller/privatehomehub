//! Calls of groups. This only decides who may come in. `hub-relay` passes on what is said, sealed as it is.

use hub_protocol::chats::{Address, CALLS, GoingCall, JoinCall, JoinedCall, LeftCall};
use hub_relay::{Joining, RelayError};
use tokio::sync::mpsc::UnboundedReceiver;
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender};

impl Messages {
    /// Lets this device into the call of a chat, and begins one if there is none.
    pub async fn join_call(&self, me: Sender, chat: Uuid, join: JoinCall) -> Result<JoinedCall> {
        // Whoever is not in the chat could not open anything, but should not even know who talks.
        self.epoch(me, chat).await?;
        if self.keeper(chat).await?.is_some() {
            return Err(MessagesError::bad("Groups with another home cannot call yet"));
        }
        let part = join.part.0.as_slice().try_into().map_err(|_| MessagesError::bad("That is not a part"))?;
        let Sender { address: Address { account, .. }, device } = me;
        let JoinCall { call, video, terms, .. } = join;
        let joined = self.0.calls.join(Joining { chat, call, video, account, device, part, terms }).await;
        let joined = joined.map_err(|error| match error {
            RelayError::Full => MessagesError::bad("There are too many devices in this call"),
            RelayError::Terms(_) => MessagesError::bad("The hub cannot reach this device"),
            RelayError::Closed => MessagesError::bad("Calls do not work at the moment"),
        })?;
        Ok(JoinedCall {
            call: joined.call,
            seat: joined.seat,
            terms: joined.terms,
            others: self.all_here(joined.others),
        })
    }

    fn all_here(&self, accounts: Vec<Uuid>) -> Vec<Address> {
        accounts.into_iter().map(|account| self.here(account)).collect()
    }

    pub async fn leave_call(&self, me: Sender, chat: Uuid) -> Result<LeftCall> {
        let left = self.0.calls.leave(chat, me.device).await.ok_or(MessagesError::NotFound)?;
        Ok(LeftCall { was_last: left.was_last, seconds: left.lasted.map(|lasted| lasted.as_secs() as u32) })
    }

    /// The calls that go on in the chats of this person.
    pub async fn going_calls(&self, me: Sender) -> Result<Vec<GoingCall>> {
        let going = self.0.calls.going().await;
        if going.is_empty() {
            return Ok(Vec::new());
        }
        let chats: Vec<Uuid> = sqlx::query_scalar("select chat from members where home = $1 and account = $2")
            .bind(&me.address.home.0[..])
            .bind(me.address.account)
            .fetch_all(&self.0.pool)
            .await?;
        let mine = going.into_iter().filter(|call| chats.contains(&call.chat));
        Ok(mine
            .map(|call| GoingCall {
                chat: call.chat,
                call: call.call,
                video: call.video,
                people: self.all_here(call.accounts),
                seconds: call.lasted.as_secs() as u32,
            })
            .collect())
    }

    /// Tells the members of a chat whenever somebody comes into its call or leaves it.
    pub(crate) async fn follow_calls(self, mut changed: UnboundedReceiver<Uuid>) {
        while let Some(chat) = changed.recv().await {
            if let Err(error) = self.tell_here(chat, CALLS).await {
                tracing::warn!("Nobody hears of a change in a call: {error}");
            }
        }
    }
}
