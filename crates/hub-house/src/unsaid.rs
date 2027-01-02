//! Values that a device has and doesn't tell by itself when they change, such as how good its connection is and the voltage
//! of its battery. The hub asks for them when somebody looks at the device, and otherwise once a day.

use std::{convert::Infallible, time::Duration};

use futures::{StreamExt, stream::FuturesUnordered};
use hub_matter::{Contact, Controller, MatterError, Said, State, Where};
use jiff::{SignedDuration, Timestamp};
use tokio::time::{MissedTickBehavior, interval};
use uuid::Uuid;

use crate::{
    home::{Device, SmartHome},
    matter::{
        Values,
        cluster::{DIAGNOSTICS, ETHERNET, POWER_SOURCE, SOFTWARE, THREAD, WIFI},
    },
};

const THEIRS: [u32; 6] = [POWER_SOURCE, DIAGNOSTICS, SOFTWARE, THREAD, WIFI, ETHERNET];
const EVERY: SignedDuration = SignedDuration::from_hours(24);
/// The device didn't answer.
const AGAIN: SignedDuration = SignedDuration::from_mins(30);
/// Whoever keeps looking at a device doesn't get them more often, because that costs its battery something.
const FRESH: SignedDuration = SignedDuration::from_secs(30);
/// How often to see whether it's time.
const PAUSE: Duration = Duration::from_secs(10);

/// When a device has to be asked.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unsaid {
    heard: Option<Timestamp>,
    is_wanted: bool,
    next: Timestamp,
}

impl Unsaid {
    /// A device has said everything that is new since the last time, and `values` are those from before.
    pub fn connected(&mut self, values: &Values, said: &[Said], at: Timestamp) {
        let is_said = |one: &Where| said.iter().any(|said| Some(said.attribute.cluster) == one.cluster);
        if theirs(values).iter().all(is_said) {
            self.is_heard(at);
        } else {
            (self.heard, self.next) = (None, at);
        }
    }

    /// Somebody looks at the device. Says whether it has to be asked for that.
    pub fn is_looked_at(&mut self, at: Timestamp) -> bool {
        self.is_wanted = self.heard.is_none_or(|heard| at.duration_since(heard) > FRESH);
        self.is_wanted
    }

    fn is_heard(&mut self, at: Timestamp) {
        (self.heard, self.next) = (Some(at), at.checked_add(EVERY).unwrap_or(at));
    }
}

/// What to ask a device for.
fn theirs(values: &Values) -> Vec<Where> {
    let mut all: Vec<_> = values.0.keys().filter(|at| THEIRS.contains(&at.cluster)).collect();
    all.dedup_by_key(|at| (at.endpoint, at.cluster));
    all.into_iter()
        .map(|at| Where { endpoint: Some(at.endpoint), cluster: Some(at.cluster), attribute: None })
        .collect()
}

/// A device with what it's asked for.
type Question = (Uuid, u64, Vec<Where>);

impl SmartHome {
    /// Asks the devices for as long as they can be reached.
    pub(crate) async fn ask_unsaid(&self, devices: &Controller) -> Infallible {
        let ask = |(id, node, what): Question| async move { self.answered(id, devices.read(node, what).await) };
        let (mut asked, mut pause) = (FuturesUnordered::new(), interval(PAUSE));
        pause.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                // Somebody waits for these, so they don't wait for each other.
                () = self.0.looks.notified() => asked.extend(self.looked_at().into_iter().map(ask)),
                // The others come one by one.
                _ = pause.tick(), if asked.is_empty() => asked.extend(self.overdue(Timestamp::now()).map(ask)),
                Some(()) = asked.next() => {}
            }
        }
    }

    fn looked_at(&self) -> Vec<Question> {
        let mut devices = self.0.devices.lock();
        let ask = |(id, device): (&Uuid, &mut Device)| {
            let is_wanted = std::mem::take(&mut device.unsaid.is_wanted);
            (is_wanted && is_there(device)).then(|| question(*id, device))
        };
        devices.iter_mut().filter_map(ask).collect()
    }

    /// The next one that it's time for. All devices that come back after a break are more important.
    fn overdue(&self, now: Timestamp) -> Option<Question> {
        let devices = self.0.devices.lock();
        let is_coming = |contact: &Contact| match contact.state {
            State::Connected => contact.every.is_none(),
            state => state == State::Connecting,
        };
        if devices.values().any(|device| is_coming(&device.contact)) {
            return None;
        }
        let mut overdue = devices.iter().filter(|(_, device)| is_there(device) && device.unsaid.next <= now);
        overdue.next().map(|(id, device)| question(*id, device))
    }

    fn answered(&self, id: Uuid, answer: Result<Vec<Said>, MatterError>) {
        let mut devices = self.0.devices.lock();
        let (Some(device), now) = (devices.get_mut(&id), Timestamp::now()) else { return };
        match answer {
            Ok(said) => {
                device.unsaid.is_heard(now);
                self.said(device, said, true, now);
                (device.is_new, device.is_untold) = (true, true);
                self.show(device);
            }
            Err(error) => {
                tracing::debug!(name = device.known.name, %error, "A device didn't say how it runs");
                device.unsaid.next = now.checked_add(AGAIN).unwrap_or(now);
            }
        }
    }
}

/// Right after a restart, a device only counts as connected because it was before. It has more important things to say then.
fn is_there(device: &Device) -> bool {
    device.contact.state == State::Connected && device.contact.every.is_some()
}

fn question(id: Uuid, device: &Device) -> Question {
    (id, device.known.node, theirs(&device.values))
}
