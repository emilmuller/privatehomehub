//! Who sees a post: always everybody at home, and other homes if somebody says so.

use gpui_kit::{App, Entity};
use hub_app::{Loaded, keep};
use hub_client::protocol::homes::{HOMES, HomeState, Homes, OtherHome};
use uuid::Uuid;

/// The homes that are connected with this one. All posts share this.
pub struct Friends(Loaded<Homes>);

impl Friends {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            Loaded::follow(cx, &[HOMES], |this: &mut Self| &mut this.0, |session| async move { session.homes().await });
            Self(Loaded::Loading)
        })
    }

    fn all(&self) -> &[OtherHome] {
        self.0.ready().map(|homes| homes.homes.as_slice()).unwrap_or_default()
    }

    /// Those that a post can go to.
    pub fn connected(&self) -> impl Iterator<Item = &OtherHome> {
        self.all().iter().filter(|home| !matches!(home.state, HomeState::Ended { .. }))
    }

    pub fn names(&self, homes: &[Uuid]) -> Vec<String> {
        self.all().iter().filter(|home| homes.contains(&home.id)).map(|home| home.name.clone()).collect()
    }
}
