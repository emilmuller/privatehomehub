use gpui_kit::{AnyView, App, BorrowAppContext, Global, Window};
use hub_client::protocol::Role;
use hub_ui::Icon;

use crate::Account;

/// A place to go in the app, such as the calendar. Every feature brings its own and the app lists them on the left.
#[derive(Clone, Copy)]
pub struct Section {
    /// For [`go_to`]. Never shown.
    pub id: &'static str,
    pub name: &'static str,
    pub icon: Icon,
    /// Only for whoever runs the hub. The hub checks this too, so it only keeps the list tidy.
    pub owner_only: bool,
    /// Makes the page. It is made anew at every visit, and may use everything between the navigation and the edge of
    /// the window. [`Account::session`] gives it the session.
    pub open: fn(&mut Window, &mut App) -> AnyView,
}

impl Section {
    pub fn is_for_me(&self, cx: &App) -> bool {
        !self.owner_only || cx.global::<Account>().me.role == Role::Owner
    }
}

/// Where somebody asked to go. The app watches it.
#[derive(Default)]
pub struct Destination(pub Option<&'static str>);

impl Global for Destination {}

/// Opens another section, from anywhere in the app.
pub fn go_to(section: &'static str, cx: &mut App) {
    cx.update_global::<Destination, _>(|destination, _| destination.0 = Some(section));
}
