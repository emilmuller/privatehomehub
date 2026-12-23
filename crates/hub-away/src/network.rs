use iroh::Watcher;
use n0_watcher::Direct;
use netwatch::netmon::{Monitor, State};

use crate::{AwayError, Result};

/// The networks that this device is in.
pub struct Network {
    _monitor: Monitor,
    states: Direct<State>,
    now: State,
}

impl Network {
    pub async fn watch() -> Result<Self> {
        let monitor = Monitor::new().await.map_err(AwayError::setup)?;
        let mut states = monitor.interface_state();
        let now = states.get();
        Ok(Self { _monitor: monitor, states, now })
    }

    /// Waits until this device is in another network or woke up.
    pub async fn changed(&mut self) -> Result<()> {
        loop {
            let before = std::mem::replace(&mut self.now, self.states.updated().await.map_err(AwayError::setup)?);
            if self.now.is_major_change(&before) || self.now.last_unsuspend != before.last_unsuspend {
                return Ok(());
            }
        }
    }
}
