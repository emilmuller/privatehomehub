//! The accounts that people have at other services, such as Google or iCloud. Somebody signs in once, and the hub then does
//! as much with the account as they want.
//!
//! - [`Steps`] is the way from an email address to an account that is in use. It has a dialog of its own, see
//!   [`add_account`] and [`look_at`], and can also be a part of another one.
//! - [`SignInForm`] knows how every service wants people to sign in.
//! - [`offer_part`] is how mail and the calendars say what people can choose about their [`Part`].
//! - [`AccountList`] is all accounts and what each is used for, on the page with everything that is connected.

mod form;
mod list;
mod look;
mod parts;
mod steps;

pub use form::{Asks, SignInForm, Signed};
pub use list::AccountList;
pub use look::{help, service_head, service_tile, service_tiles};
pub use parts::{Enter, PartSettings, offer_part};
pub use steps::{Look, Steps, Went, account_row, add_account, add_account_at, add_account_called, look_at};

use gpui_kit::App;
use hub_app::{CONNECTIONS, go_to_and};
use hub_client::protocol::accounts::Part;
use uuid::Uuid;

/// The id of a service that people have to name themselves.
pub const OTHER: &str = "other";

/// Shows what is the matter with an account, wherever somebody is in the app.
pub fn sign_in_again(account: Uuid, cx: &mut App) {
    go_to_and(CONNECTIONS, move |window, cx| look_at(account, Look::SignIn, window, cx), cx);
}

/// The parts that somebody chooses here, in the order in which people see them. The settings of the assistant have
/// [`Part::Models`], next to the other models.
const PARTS: [Part; 2] = [Part::Mail, Part::Calendars];
