//! Signing in with a browser, on a computer that may be somebody else's.
//!
//! The hub serves a page for that. Until somebody has signed in there, the page can do what is in here and in
//! `/auth/login`, and hears nothing about the home.
//!
//! Somebody who is signed in on another device does not have to type their password. The page shows a code, and they type
//! that into the app. What follows from the code is `hub_crypto::approval`: the hub finds the page by it, and cannot open
//! what the app seals for the page.

use serde::{Deserialize, Serialize};
use std::time::Duration;

use crate::{Bytes, NewDevice, SignedIn};

/// How long a code is good for.
pub const APPROVAL_LASTS: Duration = Duration::from_secs(10 * 60);

/// A page shows a code, and waits until somebody has typed it. The hub answers after a while in any case, and the page
/// asks again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskForApproval {
    /// Follows from the code.
    pub id: Bytes,
    pub device: NewDevice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Approval {
    Waiting,
    Denied,
    Allowed {
        signed_in: Box<SignedIn>,
        /// Sealed with what follows from the code.
        account_key: Bytes,
    },
}

/// Somebody has typed a code into the app.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindBrowser {
    pub id: Bytes,
}

/// The browser that shows the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundBrowser {
    /// Such as `Chrome on Windows`.
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnswerBrowser {
    pub id: Bytes,
    /// Nothing if it may not come in.
    pub account_key: Option<Bytes>,
}
