//! What a node has to remember when it is off: who it is, and how far it has counted. The others in the network ignore a
//! node that starts to count from the beginning, because somebody could be repeating what they have once overheard.

#[cfg(not(target_env = "msvc"))]
use openthread::{Settings, SettingsError, sys::OT_SETTINGS_KEY_ACTIVE_DATASET};
use serde::{Deserialize, Serialize};

/// What OpenThread calls the dataset of the network.
const DATASET: u16 = 1;
#[cfg(not(target_env = "msvc"))]
const _: () = assert!(DATASET as u32 == OT_SETTINGS_KEY_ACTIVE_DATASET as u32);

/// It has the keys of the network in it, so it belongs in the safe.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved(Vec<(u16, Vec<u8>)>);

impl Saved {
    /// The dataset of the network, which may have changed since this node joined.
    pub fn dataset(&self) -> Option<&[u8]> {
        self.0.iter().find(|(key, _)| *key == DATASET).map(|(_, value)| value.as_slice())
    }
}

/// Hears of everything that has to be remembered, each time that it changes.
pub type Keep = Box<dyn FnMut(&Saved) + Send>;

#[cfg(not(target_env = "msvc"))]
pub(crate) struct Memory {
    pub saved: Saved,
    pub keep: Keep,
}

#[cfg(not(target_env = "msvc"))]
impl Memory {
    fn place(&self, key: u16, index: usize) -> Option<usize> {
        self.saved.0.iter().enumerate().filter(|(_, (known, _))| *known == key).nth(index).map(|(place, _)| place)
    }

    fn keep(&mut self) {
        (self.keep)(&self.saved);
    }
}

#[cfg(not(target_env = "msvc"))]
impl Settings for Memory {
    fn init(&mut self, _: &[u16]) {}

    fn get(&mut self, key: u16, index: usize, buffer: &mut [u8]) -> Result<Option<usize>, SettingsError> {
        let Some(place) = self.place(key, index) else { return Ok(None) };
        let value = &self.saved.0[place].1;
        let length = value.len().min(buffer.len());
        buffer[..length].copy_from_slice(&value[..length]);
        Ok(Some(value.len()))
    }

    fn add(&mut self, key: u16, value: &[u8]) -> Result<(), SettingsError> {
        self.saved.0.push((key, value.to_vec()));
        self.keep();
        Ok(())
    }

    fn remove(&mut self, key: u16, index: Option<usize>) -> Result<bool, SettingsError> {
        let before = self.saved.0.len();
        match index {
            Some(index) => {
                if let Some(place) = self.place(key, index) {
                    self.saved.0.remove(place);
                }
            }
            None => self.saved.0.retain(|(known, _)| *known != key),
        }
        let is_there = self.saved.0.len() < before;
        if is_there {
            self.keep();
        }
        Ok(is_there)
    }

    fn set(&mut self, key: u16, value: &[u8]) -> Result<(), SettingsError> {
        self.saved.0.retain(|(known, _)| *known != key);
        self.add(key, value)
    }

    fn clear(&mut self) -> Result<(), SettingsError> {
        self.saved.0.clear();
        self.keep();
        Ok(())
    }

    fn deinit(&mut self) {}
}

#[cfg(all(test, not(target_env = "msvc")))]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn one_key_can_have_several_values() {
        let (tell, told) = channel();
        let keep = Box::new(move |saved: &Saved| tell.send(saved.clone()).unwrap());
        let mut memory = Memory { saved: Saved::default(), keep };
        let mut read = [0; 8];
        memory.add(1, b"one").unwrap();
        memory.add(2, b"other").unwrap();
        memory.add(1, b"two").unwrap();
        assert_eq!(memory.get(1, 1, &mut read), Ok(Some(3)));
        assert_eq!(&read[..3], b"two");
        assert_eq!(memory.remove(1, Some(0)), Ok(true));
        assert_eq!(memory.get(1, 0, &mut read), Ok(Some(3)));
        assert_eq!(&read[..3], b"two");
        assert_eq!(memory.remove(1, Some(1)), Ok(false));
        memory.set(2, b"new").unwrap();
        assert_eq!(memory.get(2, 1, &mut read), Ok(None));
        // It hears of each change, and of nothing else.
        assert_eq!(told.try_iter().count(), 5);
    }
}
