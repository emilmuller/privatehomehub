//! What calls need from the system besides sound and pictures, on devices and on the hub: sockets, and being woken up
//! in time.

mod punctual;
mod sockets;

pub use punctual::Punctual;
pub use sockets::Sockets;
