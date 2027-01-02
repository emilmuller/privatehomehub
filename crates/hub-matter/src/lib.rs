//! Talks to Matter devices, as the controller of a home.
//!
//! [`Keys`] make a home. They can be new, or those of a home that Home Assistant has set up, whose devices then obey the
//! hub without being added again. A [`Controller`] keeps in touch with each device by itself: it finds it, subscribes to
//! everything it says, notices when it has gone silent, and tries again. What it hears comes out as [`Heard`].
//!
//! It doesn't know how a device is connected. Whoever starts it gives it a [`Wire`] that carries messages, such as the
//! hub's own Thread antenna (`hub-thread`) or the network at home, and says where each device is ([`Place`]).
//!
//! New devices come into the home with [`Controller::add`]. It takes the [`Code`] that is printed on them, or an
//! [`Invitation`] from another home.
//!
//! Values are what devices send, by number ([`Value`]). What they mean is another matter, and somebody else's.

mod adding;
pub mod bridge;
mod code;
mod controller;
mod firmware;
mod invite;
mod keys;
mod memory;
#[cfg(feature = "pretend")]
pub mod pretend;
mod radio;
mod report;
mod table;
mod talk;
mod value;
mod versions;
mod wire;

use std::convert::Infallible;

// Both only have to be there: rs-matter gets its clock and its locks from them.
use critical_section as _;
use embassy_time as _;
use rand_core::{TryCryptoRng, TryRng};
use rs_matter::{
    Matter,
    crypto::{Crypto, default_crypto},
    dm::devices::test::{TEST_DEV_ATT, TEST_DEV_COMM, TEST_DEV_DET},
};

pub use adding::{AddError, Introduction, Networks, New, Packets, Step, Way, Wifi};
pub use code::{Code, CodeError, Mark};
pub use controller::{Contact, Controller, Heard, MatterError, State, Status};
pub use firmware::{Firmware, UpdateError, UpdateStep};
pub use hub_matter_standard::Value;
pub use invite::Invitation;
pub use keys::{Keys, KeysError};
pub use memory::Memory;
pub use report::{Attribute, Clock, Happened, Priority, Said, Where};
pub use versions::Versions;
pub use wire::{Datagram, Pace, Place, Reaches, Wire, name_of, node_of};

pub(crate) struct Random;

impl TryRng for Random {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut bytes = [0; 4];
        hub_primitives::random(&mut bytes);
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut bytes = [0; 8];
        hub_primitives::random(&mut bytes);
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, bytes: &mut [u8]) -> Result<(), Infallible> {
        hub_primitives::random(bytes);
        Ok(())
    }
}

impl TryCryptoRng for Random {}

pub(crate) fn crypto() -> impl Crypto {
    // The key at the end is what a device shows to say who made it. A controller has nobody to show it to.
    default_crypto(Random, rs_matter::crypto::TEST_DAC_PRIVKEY)
}

/// A node of Matter that belongs to no home yet. It is big, so it is on the heap.
pub(crate) fn matter() -> Box<Matter<'static>> {
    // Only somebody who wants to add this node to a home would look at these, and nobody can.
    let matter = Box::new(Matter::new(&TEST_DEV_DET, TEST_DEV_COMM, &TEST_DEV_ATT, 0));
    // Devices still talk in sessions from before a restart, which must not be taken for new ones.
    let Ok(number) = Random.try_next_u32();
    matter.with_state(|state| state.sessions.count_from(number as u16));
    matter
}
