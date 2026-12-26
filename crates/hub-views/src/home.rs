//! What stands on Home. The hub chooses that, and says why.

use hub_protocol::front::{HomeKind, HomePlaced};

/// What stands on one pane.
#[derive(Debug, Clone, PartialEq)]
pub enum Pane {
    /// Everything that somebody can do something about, one below the other.
    ToDo(Vec<HomePlaced>),
    One(HomePlaced),
}

/// All of them, in the order in which they were chosen. What is to do stands where the first of it is.
pub fn panes(things: Vec<HomePlaced>) -> Vec<Pane> {
    let mut panes: Vec<Pane> = Vec::new();
    for placed in things {
        if !matches!(placed.thing.kind, HomeKind::Notice | HomeKind::SetUp) {
            panes.push(Pane::One(placed));
        } else if let Some(all) = panes.iter_mut().find_map(|pane| match pane {
            Pane::ToDo(all) => Some(all),
            Pane::One(_) => None,
        }) {
            all.push(placed);
        } else {
            panes.push(Pane::ToDo(vec![placed]));
        }
    }
    panes
}

/// A welcome for somebody who looks at this hour.
pub fn greeting(name: &str, hour: i8) -> String {
    let greeting = match hour {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        18..=23 => "Good evening",
        _ => "Hello",
    };
    format!("{greeting}, {}", name.split_whitespace().next().unwrap_or(name))
}

#[cfg(test)]
mod tests {
    use hub_protocol::front::{ChosenBy, HomeSize, HomeThing, Wish};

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
        let panes = panes(vec![late.clone(), weather.clone(), family.clone()]);
        assert_eq!(panes, [Pane::ToDo(vec![late, family]), Pane::One(weather)]);
    }
}
