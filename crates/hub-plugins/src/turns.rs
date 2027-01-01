//! Commands for the same device wait for each other, so that the last one is also the last one that arrives.

use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

use parking_lot::Mutex;
use uuid::Uuid;

#[derive(Default)]
pub struct Turns(Mutex<HashMap<Uuid, Weak<OfDevice>>>);

#[derive(Default)]
pub struct OfDevice {
    /// Whoever asks first is first.
    pub at_work: tokio::sync::Mutex<()>,
    /// How many there were of each command.
    asked: Mutex<HashMap<String, u64>>,
}

pub struct Turn {
    pub device: Arc<OfDevice>,
    command: String,
    number: u64,
}

impl Turns {
    pub fn take(&self, device: Uuid, command: &str) -> Turn {
        let mut all = self.0.lock();
        all.retain(|_, device| device.strong_count() > 0);
        let known = all.get(&device).and_then(Weak::upgrade);
        let of_device = known.unwrap_or_default();
        all.insert(device, Arc::downgrade(&of_device));
        let number = {
            let mut asked = of_device.asked.lock();
            let number = asked.entry(command.into()).or_default();
            *number += 1;
            *number
        };
        Turn { device: of_device, command: command.into(), number }
    }
}

impl Turn {
    /// Whether nobody has asked for the same again since then.
    pub fn is_newest(&self) -> bool {
        self.device.asked.lock().get(&self.command) == Some(&self.number)
    }
}
