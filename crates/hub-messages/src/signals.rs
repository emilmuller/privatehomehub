//! Signals between devices, such as those that make a call ring. The hub cannot open them, passes them on at once, and
//! has them in memory for a minute, for devices that were away for a moment.

use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};

use hub_protocol::chats::{NewSignal, SIGNALS, SealedSignal};
use jiff::Timestamp;
use parking_lot::Mutex;
use uuid::Uuid;

use crate::{Messages, MessagesError, Result, Sender};

const KEEP: Duration = Duration::from_secs(60);
/// An answer of the AI with everything it shows has to fit in.
const LARGEST: usize = 512 * 1024;
/// How many one person can send in a minute. A call needs about five.
const MOST: usize = 300;

/// In the order in which they came.
pub(crate) type Signals = Mutex<VecDeque<(Instant, SealedSignal)>>;

impl Messages {
    /// Everything after `number` in the chats of this person, but not what this device said itself.
    pub async fn signals(&self, me: Sender, number: i64) -> Result<Vec<SealedSignal>> {
        let chats: Vec<Uuid> = sqlx::query_scalar("select chat from members where home = $1 and account = $2")
            .bind(&me.address.home.0[..])
            .bind(me.address.account)
            .fetch_all(&self.0.pool)
            .await?;
        let locked = self.locked(me.address, None).await?;
        let chats: HashSet<Uuid> = chats.into_iter().filter(|chat| !locked.contains(chat)).collect();
        let kept = self.0.signals.lock();
        let is_news = |signal: &&SealedSignal| {
            let is_mine = (signal.address, signal.device) == (me.address, me.device);
            signal.number > number && !is_mine && chats.contains(&signal.chat)
        };
        let fresh = kept.iter().filter(|(at, _)| at.elapsed() < KEEP).map(|(_, signal)| signal);
        Ok(fresh.filter(is_news).cloned().collect())
    }

    pub(crate) async fn keep_signal(&self, me: Sender, chat: Uuid, new: &NewSignal) -> Result<()> {
        if new.data.0.len() > LARGEST {
            return Err(MessagesError::bad("That is too large for a signal"));
        }
        if self.epoch(me, chat).await? != new.epoch {
            // Whoever sends it does not know yet who is in the chat.
            return Err(MessagesError::Conflict);
        }
        {
            let mut kept = self.0.signals.lock();
            let last = kept.back().map_or(0, |(_, signal)| signal.number);
            while kept.front().is_some_and(|(at, _)| at.elapsed() >= KEEP) {
                kept.pop_front();
            }
            if new.about.is_some() {
                let is_old = |old: &SealedSignal| {
                    (old.address, old.device, old.chat, old.about) == (me.address, me.device, chat, new.about)
                };
                kept.retain(|(_, signal)| !is_old(signal));
            }
            if kept.iter().filter(|(_, signal)| signal.address == me.address).count() >= MOST {
                return Err(MessagesError::bad("Too many signals"));
            }
            // Goes on counting up when the hub starts again.
            let number = Timestamp::now().as_microsecond().max(last + 1);
            let Sender { address, device } = me;
            let NewSignal { epoch, about, data } = new.clone();
            let signal = SealedSignal { number, chat, address, device, epoch, about, data };
            kept.push_back((Instant::now(), signal));
        }
        self.tell_here(chat, SIGNALS).await
    }
}
