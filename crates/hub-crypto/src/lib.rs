//! The cryptography of Private Home Hub, wrapped so that the rest of the code cannot easily misuse it.
//!
//! * [`password`]: sign-in with OPAQUE (RFC 9807). The hub never sees a password, and an app finds out whether it is
//!   talking to the real hub.
//! * [`device`]: every signed-in device signs its requests with its own key (DPoP, RFC 9449), so a stolen session
//!   token is worthless elsewhere.
//! * [`account`]: the secret all of a user's end-to-end encryption will hang on, stored on the hub only in locked form.
//! * [`approval`]: letting a browser in that shows a code.
//! * [`away`]: what a device is called when it is not at home.
//! * [`locker`]: seals anything with a key of 256 bits.
//! * [`recovery`]: getting back into an account with a recovery code.
//!
//! Only well reviewed implementations are used: `opaque-ke` and `argon2` for passwords, `hub-primitives` for the rest.

pub mod account;
pub mod approval;
pub mod arrival;
pub mod away;
pub mod device;
pub mod locker;
pub mod passkey;
pub mod password;
pub mod recovery;
pub mod secret;
