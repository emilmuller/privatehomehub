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

/// Everybody who sees it, in as few words as there is room for beside a time.
pub fn in_words(names: &[String]) -> String {
    match names {
        [] => "Only my home".into(),
        [one] => format!("My home and {one}"),
        [one, other] => format!("My home, {one} and {other}"),
        [one, rest @ ..] => format!("My home, {one} and {} more", rest.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_homes_are_counted() {
        let names = |names: &[&str]| in_words(&names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>());
        assert_eq!(names(&[]), "Only my home");
        assert_eq!(names(&["The Hansens"]), "My home and The Hansens");
        assert_eq!(names(&["The Hansens", "Grandma", "Eva"]), "My home, The Hansens and 2 more");
    }
}
