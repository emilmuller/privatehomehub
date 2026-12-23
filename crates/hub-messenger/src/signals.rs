//! Short messages between devices that are only of use right now, such as those that make a call ring.
//!
//! Letters would be too slow for that and would stay for good. A signal is sealed with a key that everybody in the
//! chat works out from the group itself, which is another one after each change of the group. Nobody outside can
//! open it, nobody who left, and nobody who comes later. The device that sends it signs it, so that members cannot
//! speak for each other either.

use std::collections::HashMap;

use hub_crypto::locker::Locker;
use hub_protocol::{
    Bytes,
    chats::{NewSignal, SealedSignal},
};
use jiff::{SignedDuration, Timestamp};
use openmls_traits::{OpenMlsProvider, crypto::OpenMlsCrypto};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Error,
    group::{Device, SUITE},
    identity::Address,
};

/// Signals are filled up to a multiple of this, so that their length says little.
const PADDING: usize = 512;
/// Of ML-DSA-44.
const SIGNATURE_BYTES: usize = 2420;
/// The hub forgets signals within a minute. This is for a hub that wants to play tricks, and generous because the
/// clocks of computers can be hours off.
const TOO_OLD: SignedDuration = SignedDuration::from_hours(24);

/// Something another device said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    pub chat: Uuid,
    pub from: Address,
    pub device: Uuid,
    pub data: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct Signed {
    /// When it was sent, in microseconds. Counts up, so that nobody can bring back an old one.
    number: i64,
    data: Bytes,
}

/// The number of the newest signal of each device in each chat.
#[derive(Default)]
pub(crate) struct Signals {
    numbers: HashMap<(Uuid, Address, Uuid), i64>,
}

impl Signals {
    pub fn seal(
        &mut self,
        device: &mut Device,
        chat: Uuid,
        data: &[u8],
        about: Option<Uuid>,
    ) -> Result<NewSignal, Error> {
        let (epoch, key) = device.signal_key(chat)?;
        let (address, me) = (device.certificate.address, device.certificate.device);
        let last = self.numbers.get(&(chat, address, me)).copied().unwrap_or(0);
        let number = Timestamp::now().as_microsecond().max(last + 1);
        let mut signed = serde_json::to_vec(&Signed { number, data: data.to_vec().into() }).expect("plain data");
        // JSON does not mind spaces at the end.
        signed.resize(signed.len().next_multiple_of(PADDING), b' ');
        let signature = device.sign(&to_sign(chat, epoch, me, &signed))?;
        let data = Locker::new(&key).seal(&place(chat, epoch), &[signature, signed].concat());
        self.numbers.insert((chat, address, me), number);
        Ok(NewSignal { epoch, about, data: data.into() })
    }

    pub fn open(&mut self, device: &mut Device, sealed: &SealedSignal) -> Result<Heard, Error> {
        let SealedSignal { chat, epoch, address: from, device: sender, .. } = *sealed;
        let key = device.signal_key_of(chat, epoch)?;
        let device_key = device.sender(chat, from, sender)?;
        let opened = Locker::new(&key)
            .open(&place(chat, epoch), sealed.data.as_ref())
            .map_err(|_| Error::Forged("a signal nobody sealed"))?;
        let (signature, signed) = opened.split_at_checked(SIGNATURE_BYTES).ok_or(Error::Forged("a short signal"))?;
        let message = to_sign(chat, epoch, sender, signed);
        let crypto = device.provider.crypto();
        crypto
            .verify_signature(SUITE.signature_algorithm(), &message, &device_key, signature)
            .map_err(|_| Error::Forged("a signal from somebody else"))?;
        let Signed { number, data } =
            serde_json::from_slice(signed).map_err(|_| Error::Forged("a signal that makes no sense"))?;
        let sent = Timestamp::from_microsecond(number).map_err(|_| Error::Forged("a signal from no time"))?;
        let last = self.numbers.get(&(chat, from, sender)).copied().unwrap_or(0);
        if number <= last || Timestamp::now().duration_since(sent).abs() > TOO_OLD {
            return Err(Error::Forged("an old signal"));
        }
        self.numbers.insert((chat, from, sender), number);
        Ok(Heard { chat, from, device: sender, data: data.as_ref().to_vec() })
    }
}

fn place(chat: Uuid, epoch: u64) -> Vec<u8> {
    [b"private home hub signal v1".as_slice(), chat.as_bytes(), &epoch.to_be_bytes()].concat()
}

fn to_sign(chat: Uuid, epoch: u64, device: Uuid, signed: &[u8]) -> Vec<u8> {
    [place(chat, epoch).as_slice(), device.as_bytes(), signed].concat()
}
