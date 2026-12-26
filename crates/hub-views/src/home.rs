//! What stands on Home. The hub chooses that, and says why. Nothing moves while somebody looks at it, see [`meanwhile`].

use hub_protocol::front::{ChosenBy, HomeKind, HomeOther, HomePage, HomePlaced, HomeSize, HomeThing, Wish};

/// The panes, in the order in which they were chosen. Everything that needs attention shares one, which stands where the
/// first of it is.
pub fn panes(mut things: Vec<HomePlaced>) -> Vec<HomePlaced> {
    let mut has_notices = false;
    things.retain(|placed| placed.thing.kind != HomeKind::Notice || !std::mem::replace(&mut has_notices, true));
    things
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

/// How many are before something in the background, which is behind all of them.
fn in_front(things: &[HomePlaced]) -> usize {
    things.iter().filter(|placed| placed.size != HomeSize::Background).count()
}

/// What somebody decided, before the hub has put it together.
pub fn obey(page: &mut HomePage, thing: &HomeThing, wish: Wish) {
    if let Some(other) = page.others.iter_mut().find(|other| other.thing == *thing) {
        other.wish = wish;
    }
    if wish.show == Some(false) {
        page.things.retain(|placed| placed.thing != *thing);
    }
    // Only the background has one place and one size. Where anything else goes is up to the hub.
    let is_back = thing.kind == HomeKind::Background && wish.show == Some(true);
    if let Some(at) = page.others.iter().position(|other| is_back && other.thing == *thing) {
        let HomeOther { thing, name, wish, .. } = page.others.remove(at);
        page.things.truncate(in_front(&page.things));
        page.things.push(HomePlaced {
            thing,
            name,
            size: HomeSize::Background,
            why: String::new(),
            by: ChosenBy::Person,
            urgent: false,
            wish,
        });
    }
    if let Some(placed) = page.things.iter_mut().find(|placed| placed.thing == *thing) {
        placed.wish = wish;
        placed.size = wish.size.unwrap_or(placed.size);
    }
}

/// What changes while somebody is looking: what is no longer there goes, and what cannot wait comes, or what they have just
/// asked for, or what was `gone` and is there again. Everything else keeps its place and its size.
pub fn meanwhile(shown: &HomePage, gone: &[(usize, HomePlaced)], new: &HomePage) -> HomePage {
    let now = |placed: &HomePlaced| {
        if let Some(now) = new.things.iter().find(|now| now.thing == placed.thing) {
            return Some(HomePlaced { size: now.wish.size.unwrap_or(placed.size), ..now.clone() });
        }
        let other = new.others.iter().find(|other| other.thing == placed.thing)?;
        (other.wish.show != Some(false)).then(|| placed.clone())
    };
    let mut things: Vec<HomePlaced> = shown.things.iter().filter_map(now).collect();
    // The last one that went knows best where it was.
    for (at, back) in gone.iter().rev().filter_map(|(at, placed)| Some((*at, now(placed)?))) {
        // Another one can be behind the others by now.
        if back.size != HomeSize::Background || in_front(&things) == things.len() {
            things.insert(at.min(things.len()), back);
        }
    }
    // Such as a photo that they chose in another window.
    for (at, placed) in new.things.iter().enumerate().filter(|(_, placed)| placed.wish.show == Some(true)) {
        let before = shown.others.iter().find(|other| other.thing == placed.thing);
        let is_there = things.iter().any(|there| there.thing == placed.thing);
        if is_there || before.is_none_or(|before| before.wish.show == Some(true)) {
            continue;
        }
        let last = in_front(&things);
        if placed.size == HomeSize::Background {
            things.truncate(last);
            things.push(placed.clone());
        } else {
            things.insert(at.min(last), placed.clone());
        }
    }
    let is_new = |placed: &&HomePlaced| placed.urgent && things.iter().all(|there| there.thing != placed.thing);
    // Only what is dangerous takes the whole width, above the welcome. Whatever else is urgent stands beside that.
    let (above, beside): (Vec<HomePlaced>, Vec<HomePlaced>) =
        new.things.iter().filter(is_new).cloned().partition(|placed| placed.size == HomeSize::Large);
    let is_first = |placed: &&HomePlaced| placed.thing.kind == HomeKind::Day || placed.urgent;
    let first = things.iter().take_while(is_first).count();
    things.splice(first..first, beside);
    things.splice(0..0, above);
    HomePage { things, others: new.others.clone(), automatic: new.automatic }
}

/// Why it is there, in one sentence.
pub fn why(placed: &HomePlaced) -> &str {
    match (placed.by, placed.wish.show) {
        (_, Some(true)) => "You always show this",
        (ChosenBy::Person, _) => "You chose this",
        _ if placed.why.is_empty() => &placed.name,
        _ => &placed.why,
    }
}

/// The same, with who chose it in a line of its own.
pub fn why_and_who(placed: &HomePlaced) -> String {
    let who = match placed.by {
        _ if placed.wish.show == Some(true) => "",
        ChosenBy::Person => "",
        ChosenBy::Assistant => "\nChosen by the assistant",
        ChosenBy::Rules => "\nChosen automatically, without AI",
    };
    format!("{}{who}", why(placed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(kind: HomeKind, size: HomeSize) -> HomePlaced {
        HomePlaced {
            thing: kind.into(),
            name: format!("{kind:?}"),
            size,
            why: String::new(),
            by: ChosenBy::Assistant,
            urgent: false,
            wish: Wish::default(),
        }
    }

    fn page(things: Vec<HomePlaced>, others: &[HomeKind]) -> HomePage {
        let other = |kind: &HomeKind| HomeOther {
            thing: (*kind).into(),
            name: String::new(),
            why: String::new(),
            passing: false,
            wish: Wish::default(),
        };
        HomePage { things, others: others.iter().map(other).collect(), automatic: true }
    }

    fn kinds(page: &HomePage) -> Vec<HomeKind> {
        page.things.iter().map(|placed| placed.thing.kind).collect()
    }

    use HomeKind::{Day, House, Notice, Photo, Upcoming, Weather};
    use HomeSize::{Background, Large, Medium, Small};

    #[test]
    fn nothing_moves_while_somebody_is_looking() {
        let shown = page(
            vec![placed(Day, Large), placed(Weather, Small), placed(House, Small), placed(Photo, Background)],
            &[Upcoming],
        );
        let urgent = HomePlaced { urgent: true, ..placed(Notice, Medium) };
        let new = page(vec![placed(Upcoming, Medium), placed(Weather, Large), urgent, placed(Day, Large)], &[Photo]);
        let now = meanwhile(&shown, &[], &new);
        // The house has nothing to show any more. The photo was not chosen again, but nothing is wrong with it.
        assert_eq!(kinds(&now), [Day, Notice, Weather, Photo]);
        assert_eq!(now.things[2].size, Small);
        // It comes once.
        assert_eq!(kinds(&meanwhile(&now, &[], &new)), [Day, Notice, Weather, Photo]);
        let danger = HomePlaced { urgent: true, thing: HomeThing::new(Notice, "smoke"), ..placed(Notice, Large) };
        let now = meanwhile(&now, &[], &page(vec![danger.clone()], &[Day, Weather, Photo]));
        assert_eq!(kinds(&now), [Notice, Day, Weather, Photo]);
        assert_eq!(now.things[0], danger);
    }

    #[test]
    fn what_somebody_asks_for_elsewhere_comes_at_once() {
        let shown = page(
            vec![placed(Day, Large), placed(House, Small), placed(Photo, Background)],
            &[HomeKind::Background, Weather],
        );
        let always =
            |kind, size| HomePlaced { wish: Wish { show: Some(true), ..Wish::default() }, ..placed(kind, size) };
        let scene = always(HomeKind::Background, Background);
        let new = page(vec![placed(Day, Large), scene.clone()], &[House, Photo, Weather]);
        let now = meanwhile(&shown, &[], &new);
        assert_eq!(kinds(&now), [Day, House, HomeKind::Background]);
        let new = page(vec![placed(Day, Large), always(Weather, Small), scene], &[House, Photo]);
        let now = meanwhile(&now, &[(2, placed(Photo, Background))], &new);
        assert_eq!(kinds(&now), [Day, Weather, House, HomeKind::Background]);
    }

    #[test]
    fn what_was_gone_comes_back_where_it_was() {
        let shown = page(vec![placed(Day, Large), placed(House, Small), placed(Photo, Background)], &[]);
        let gone = [(1, placed(Weather, Small)), (2, placed(Upcoming, Medium))];
        // It is there again, whether the hub would choose it now or not.
        let new = page(vec![placed(Day, Large), placed(Upcoming, Large)], &[House, Weather, Photo]);
        let now = meanwhile(&shown, &gone, &new);
        assert_eq!(kinds(&now), [Day, Weather, House, Upcoming, Photo]);
        assert_eq!(now.things[3].size, Medium);
        // It is not if somebody hid it.
        let mut new = page(vec![placed(Day, Large)], &[House, Weather, Photo]);
        new.others[1].wish.show = Some(false);
        assert_eq!(kinds(&meanwhile(&shown, &gone, &new)), [Day, House, Photo]);
    }

    #[test]
    fn what_somebody_hides_goes_at_once() {
        let mut it = page(vec![placed(Day, Large), placed(Weather, Small), placed(Photo, Background)], &[]);
        obey(&mut it, &Weather.into(), Wish { show: Some(false), ..Wish::default() });
        assert_eq!(kinds(&it), [Day, Photo]);
        obey(&mut it, &Day.into(), Wish { show: Some(true), ..Wish::default() });
        assert_eq!(it.things[0].wish.show, Some(true));
    }

    #[test]
    fn what_needs_attention_shares_a_pane() {
        let (weather, late, bill) = (placed(Weather, Small), placed(Notice, Medium), placed(Notice, Medium));
        assert_eq!(panes(vec![late.clone(), weather.clone(), bill]), [late, weather]);
    }

    #[test]
    fn a_size_that_somebody_chose_counts_at_once() {
        let mut it = page(vec![placed(Weather, Small)], &[]);
        let large = Wish { size: Some(Large), ..Wish::default() };
        obey(&mut it, &Weather.into(), large);
        assert_eq!(it.things[0].size, Large);
        // The hub agrees a moment later, and somebody still looks at it.
        let mut new = page(vec![placed(Weather, Medium)], &[]);
        assert_eq!(meanwhile(&it, &[], &new).things[0].size, Large, "nothing changes by itself");
        new.things[0].wish = Wish { size: Some(Small), ..Wish::default() };
        assert_eq!(meanwhile(&it, &[], &new).things[0].size, Small);
    }

    #[test]
    fn a_background_that_was_hidden_is_back_at_once() {
        let mut it = page(vec![placed(Day, Large)], &[Weather, HomeKind::Background]);
        for kind in [Weather, HomeKind::Background] {
            obey(&mut it, &kind.into(), Wish { show: Some(true), ..Wish::default() });
        }
        // The hub finds a place for the weather.
        assert_eq!(kinds(&it), [Day, HomeKind::Background]);
        assert_eq!((it.things[1].size, it.things[1].wish.show), (Background, Some(true)));
    }
}
