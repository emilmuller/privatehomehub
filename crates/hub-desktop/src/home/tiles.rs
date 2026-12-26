//! Which panes there are on Home, and how wide each of them is.

use gpui_kit::{SharedString, px};
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize};
use hub_ui::Wide;

use super::things::name;

/// A number, or a picture and a few words.
const SMALL: Wide = Wide { least: px(150.), share: 0.62, most: px(240.) };
/// A list, or the next hours.
const MEDIUM: Wide = Wide { least: px(240.), share: 1., most: px(420.) };
/// More beside each other, or rows with buttons.
const LARGE: Wide = Wide { least: px(340.), share: 1.5, most: px(640.) };

/// What stands on one pane.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Pane {
    /// Everything that somebody can do something about, one below the other.
    ToDo(Vec<HomePlaced>),
    One(HomePlaced),
}

impl Pane {
    /// All of them, in the order in which they were chosen. What is to do stands where the first of it is.
    pub fn of(things: Vec<HomePlaced>) -> Vec<Self> {
        let mut panes: Vec<Self> = Vec::new();
        for placed in things {
            if !matches!(placed.thing.kind, HomeKind::Notice | HomeKind::SetUp) {
                panes.push(Self::One(placed));
            } else if let Some(all) = panes.iter_mut().find_map(|pane| match pane {
                Self::ToDo(all) => Some(all),
                Self::One(_) => None,
            }) {
                all.push(placed);
            } else {
                panes.push(Self::ToDo(vec![placed]));
            }
        }
        panes
    }

    /// The same for as long as it is on the page.
    pub fn key(&self) -> SharedString {
        match self {
            Self::ToDo(_) => "to-do".into(),
            Self::One(placed) => name(&placed.thing),
        }
    }

    /// A list that is as narrow as a number would only show how its words begin.
    pub fn wide(&self, is_list: bool) -> Wide {
        match self {
            Self::ToDo(all) if all.len() > 1 => LARGE,
            Self::ToDo(_) => MEDIUM,
            Self::One(placed) => match placed.size {
                HomeSize::Small if is_list => MEDIUM,
                HomeSize::Small => SMALL,
                HomeSize::Large => LARGE,
                HomeSize::Medium | HomeSize::Background => MEDIUM,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::front::{ChosenBy, HomeThing, Wish};

    use super::*;

    #[test]
    fn everything_to_do_shares_a_pane() {
        let placed = |kind, id| HomePlaced {
            thing: HomeThing::new(kind, id),
            name: String::new(),
            size: HomeSize::Medium,
            why: String::new(),
            by: ChosenBy::Rules,
            urgent: false,
            wish: Wish::default(),
        };
        let (weather, late) = (placed(HomeKind::Weather, ""), placed(HomeKind::Notice, "late"));
        let family = placed(HomeKind::SetUp, "family");
        let panes = Pane::of(vec![late.clone(), weather.clone(), family.clone()]);
        assert_eq!(panes, [Pane::ToDo(vec![late, family]), Pane::One(weather)]);
    }
}
