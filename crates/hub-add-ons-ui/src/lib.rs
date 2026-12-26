//! Pages that homes send each other as a copy, for people: [`AddOnsList`] is the list of them in the settings, [`open`]
//! shows what one of them can access before anybody adds it, and [`send`] sends one to another home.

mod list;
mod parts;
mod review;
mod send;
mod trying;

use gpui_kit::{App, SharedString};
use hub_app::{Account, did_not_work, go_to_screen, online};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        add_ons::{Added, Arrived},
    },
};
use hub_elements_ui::Pressed;
use uuid::Uuid;

pub use list::AddOnsList;
pub use review::open;
pub use send::send;

/// Where the list is, for whoever leads there.
pub const PLACE: &str = "Add-ons";

fn name(what: &str, id: Uuid) -> SharedString {
    format!("{what}-{id}").into()
}

/// Asks the hub to change something. What goes wrong is said at the bottom of the window.
fn change<F>(failed: &'static str, call: impl FnOnce(Session) -> F, cx: &mut App)
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    let answer = online(cx, call(Account::session(cx)));
    cx.spawn(async move |cx| {
        if let Err(error) = answer.await {
            cx.update(|cx| did_not_work(failed, &error, cx));
        }
    })
    .detach();
}

fn decline(id: Uuid, cx: &mut App) {
    change("Couldn't decline the add-on.", async move |session| session.decline_add_on(id).await, cx);
}

fn end_trial(id: Uuid, cx: &mut App) {
    change("Couldn't end the trial.", async move |session| session.end_add_on_trial(id).await, cx);
}

/// Adds it for these people. A new page can be undone, and an update as well, in the changes of the settings.
async fn add(session: Session, arrived: Uuid, audience: Audience) -> Result<Added, Error> {
    session.add_add_on(arrived, audience).await
}

/// After it was added: shows the page, and Ctrl+Z removes it again.
fn is_added(added: &Added, is_new: bool, cx: &mut App) {
    let screen = added.screen;
    if is_new {
        hub_app::can_undo(async move |session: Session| session.remove_screen(screen).await, cx);
    }
    go_to_screen(screen, cx);
}

/// Has the assistant build a page of this home that does the same. It reads the add-on as information. The words are not
/// those of the person, because the name in them comes from the other home.
fn build_own(arrived: &Arrived, cx: &mut App) {
    let words = format!(
        "Build a page of our own that does what the add-on “{}” does, and that fits what we have already. Look at the \
         add-on first. Its ID is {}.",
        arrived.name, arrived.id
    );
    let on = format!("Add-on “{}” from {}, with the button “Build your own”", arrived.name, arrived.from);
    hub_chat_ui::press(Pressed { words, on }, cx);
}
