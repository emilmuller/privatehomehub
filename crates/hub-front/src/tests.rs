use std::collections::HashMap;

use hub_notice::Asked;
use hub_protocol::{
    front::{ChosenBy, HomeKind, HomePlaced, HomeSize, HomeThing, Wish},
    notices::{Thing, ThingKind},
};
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

use crate::{
    Fronts, Offer, Worth, ask,
    choose::{Last, MOST, Pick, Table, decided, leave_out_unwanted, panes, say_once},
};

use HomeKind::Photo;
use HomeSize::{Background, Large, Medium, Small};

fn offer(kind: HomeKind, worth: Worth, sizes: &'static [HomeSize]) -> Offer {
    let name = format!("{kind:?}");
    Offer::new(kind, name.clone(), sizes).worth(worth, format!("{name} is there"))
}

fn table(offers: Vec<Offer>) -> Table {
    Table { offers, wishes: HashMap::new(), last: Last::default() }
}

/// What a home has on a usual day.
fn usual() -> Table {
    table(vec![
        offer(HomeKind::Day, Worth::Usual, &[Large, Medium]),
        offer(HomeKind::Upcoming, Worth::Usual, &[Medium, Small, Large]),
        offer(HomeKind::Weather, Worth::Useful, &[Small, Medium, Large]),
        offer(HomeKind::House, Worth::Little, &[Small]),
        offer(HomeKind::Photo, Worth::Usual, &[Background, Medium]),
        offer(HomeKind::Background, Worth::Little, &[Background]),
    ])
}

fn notice(id: &str, worth: Worth) -> Offer {
    let thing = HomeThing::new(HomeKind::Notice, id);
    Offer::new(thing, id, &[Medium]).worth(worth, "Something is late").sort(format!("notice:late:{worth:?}"))
}

fn pick(key: &str, size: HomeSize) -> Pick {
    Pick { key: key.into(), size, why: "Because".into(), by: ChosenBy::Assistant }
}

fn seen(placed: &[HomePlaced]) -> Vec<(String, HomeSize)> {
    placed.iter().map(|placed| (placed.name.clone(), placed.size)).collect()
}

fn names(placed: &[HomePlaced]) -> Vec<&str> {
    placed.iter().map(|placed| placed.name.as_str()).collect()
}

fn asked(now: &str) -> Asked {
    let now = now.parse().unwrap();
    Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true }
}

#[test]
fn rules_show_what_is_worth_a_look() {
    let table = usual();
    let (things, others) = table.settle(&table.by_rules());
    // The house has nothing to say, and there is enough without it.
    let right = [("Day", Large), ("Weather", Small), ("Upcoming", Medium), ("Photo", Background)];
    assert_eq!(seen(&things), right.map(|(name, size)| (name.to_owned(), size)));
    assert_eq!(others.iter().map(|other| other.name.as_str()).collect::<Vec<_>>(), ["House", "Background"]);
}

#[test]
fn there_is_always_something_in_the_background() {
    // The assistant left it out, or the page was kept without it.
    let mut table = usual();
    let chosen = [pick("day", Large), pick("weather", Medium), pick("upcoming", Medium), pick("house", Small)];
    let behind = |table: &Table| table.settle(&chosen).0.last().map(|last| (last.name.clone(), last.size)).unwrap();
    assert_eq!(behind(&table), ("Photo".into(), Background));
    // What was there before stays, if it is worth the same.
    table.offers[5].worth = Worth::Usual;
    table.last.picks = vec![pick("background", Background)];
    assert_eq!(behind(&table), ("Background".into(), Background));
    // Somebody never wants to see the photo, or none of them.
    let never = Wish { show: Some(false), ..Wish::default() };
    table.last.picks.clear();
    table.wishes = HashMap::from([("photo".into(), never)]);
    assert_eq!(behind(&table), ("Background".into(), Background));
    table.wishes = ["photo", "background"].map(|name| (name.into(), never)).into();
    assert_eq!(behind(&table), ("House".into(), Small));
}

#[test]
fn one_of_many_is_only_there_for_whoever_wants_it() {
    let lamp = |id: &str| Offer::new(HomeThing::new(HomeKind::Device, id), id, &[Small, Medium]).only_wanted();
    let mut table = usual();
    table.offers.extend(["Desk", "Hall", "Porch"].map(lamp));
    let (always, never) = (Wish { show: Some(true), size: Some(Medium) }, Wish { show: Some(false), size: None });
    table.wishes = HashMap::from([("device:Hall".into(), always), ("device:Porch".into(), never)]);
    leave_out_unwanted(&mut table.offers, &table.wishes);
    let (things, others) = table.settle(&table.by_rules());
    assert!(seen(&things).contains(&("Hall".to_owned(), Medium)));
    // Nobody has to look through all lamps to see what else there is.
    assert!(
        !things
            .iter()
            .map(|placed| &placed.name)
            .chain(others.iter().map(|other| &other.name))
            .any(|name| name == "Desk" || name == "Porch")
    );
}

#[test]
fn danger_is_above_everything() {
    let mut table = usual();
    table.offers.push(notice("Late", Worth::Urgent));
    table.offers.push(notice("Smoke", Worth::Danger));
    let hidden = Wish { show: Some(false), ..Wish::default() };
    table.wishes = HashMap::from([("notice:Smoke".into(), hidden)]);
    for picks in [table.by_rules(), table.until_chosen(), vec![pick("weather", Small)], vec![]] {
        let (things, _) = table.settle(&picks);
        assert_eq!((things[0].name.as_str(), things[0].urgent), ("Smoke", true));
        assert_eq!(things.iter().filter(|placed| placed.name == "Smoke").count(), 1);
    }
}

#[test]
fn rules_leave_things_where_they_were() {
    let mut table = usual();
    table.offers[2].worth = Worth::Usual;
    table.last.picks = vec![pick("day", Large), pick("weather", Small), pick("upcoming", Medium)];
    assert_eq!(
        table.by_rules().iter().map(|pick| pick.key.as_str()).collect::<Vec<_>>(),
        ["day", "weather", "upcoming", "photo"]
    );
}

#[test]
fn only_news_changes_a_page_until_there_is_a_new_choice() {
    let mut table = usual();
    table.last = Last {
        picks: vec![pick("upcoming", Large), pick("weather", Medium), pick("house", Small)],
        worth: table.offers.iter().map(|offer| (offer.key(), offer.worth)).collect(),
        is_now: true,
        ..Last::default()
    };
    // The assistant left out the day, and that is no news.
    assert_eq!(names(&table.settle(&table.until_chosen()).0), ["Upcoming", "Weather", "House", "Photo"]);
    table.offers.push(notice("Bins", Worth::Matters));
    table.offers.push(offer(HomeKind::Wall, Worth::Useful, &[Medium]));
    table.offers[2].worth = Worth::Usual;
    table.offers.remove(3);
    let (things, _) = table.settle(&table.until_chosen());
    assert_eq!(names(&things), ["Bins", "Upcoming", "Weather", "Wall", "Photo"]);
    let why = |index: usize| (things[index].why.as_str(), things[index].by);
    assert_eq!(why(1), ("Because", ChosenBy::Assistant));
    assert_eq!(why(2), ("Weather is there", ChosenBy::Assistant));
    // The next morning is another page.
    table.last.is_now = false;
    assert_eq!(names(&table.settle(&table.until_chosen()).0)[..2], ["Day", "Bins"]);
}

#[test]
fn what_is_urgent_is_there_whatever_was_chosen() {
    let mut table = usual();
    table.offers.push(notice("a", Worth::Urgent));
    let (things, _) = table.settle(&[pick("day", Large), pick("weather", Small)]);
    assert_eq!(names(&things), ["Day", "a", "Weather", "Photo"]);
    assert!(things[1].urgent);
}

#[test]
fn what_somebody_always_or_never_wants_counts_more() {
    let mut table = usual();
    let wishes = [("house", true), ("weather", false), ("background", true)];
    table.wishes = wishes.map(|(name, show)| (name.into(), Wish { show: Some(show), ..Wish::default() })).into();
    let chosen = [pick("day", Large), pick("weather", Small), pick("upcoming", Large), pick("photo", Background)];
    let (things, others) = table.settle(&chosen);
    let right = [("Day", Large), ("Upcoming", Large), ("House", Small), ("Background", Background)];
    assert_eq!(seen(&things), right.map(|(name, size)| (name.to_owned(), size)));
    assert_eq!(things[0].by, ChosenBy::Assistant);
    assert_eq!(things[2].by, ChosenBy::Person);
    // The photo was chosen, but something else is behind the page already.
    assert_eq!(others.iter().map(|other| other.name.as_str()).collect::<Vec<_>>(), ["Weather", "Photo"]);
}

#[test]
fn a_page_stays_small() {
    let screen = |index: usize| {
        let thing = HomeThing::new(HomeKind::Screen, index);
        Offer::new(thing, format!("Screen {index}"), &[Small]).worth(Worth::Useful, "It is new")
    };
    let mut table = usual();
    table.offers.extend((0..6).map(screen));
    let of = |things: &[HomePlaced]| panes(things.iter().map(|placed| &placed.thing).filter(|it| it.kind != Photo));
    assert_eq!(of(&table.settle(&table.by_rules()).0), MOST);
    let many: Vec<Pick> = (0..6).map(|index| pick(&format!("screen:{index}"), Small)).collect();
    assert_eq!(names(&table.settle(&many).0), ["Screen 0", "Screen 1", "Screen 2", "Screen 3", "Photo"]);
    // What somebody can do something about shares one place.
    table.offers.extend((0..3).map(|index| notice(&index.to_string(), Worth::Matters)));
    let notices = (0..3).map(|_| pick("notice:late:Matters", Medium));
    let (things, _) = table.settle(&notices.chain(many).collect::<Vec<_>>());
    assert_eq!(names(&things), ["0", "1", "2", "Screen 0", "Screen 1", "Screen 2", "Photo"]);
    // One of them is enough for the others to come along, as far as there is room.
    table.offers.push(notice("3", Worth::Matters));
    let (things, _) = table.settle(&[pick("weather", Small), pick("notice:late:Matters", Medium), pick("day", Large)]);
    assert_eq!(names(&things), ["Weather", "0", "1", "2", "Day", "Photo"]);
    // What somebody asked for is there in any case.
    let always = |index: usize| (format!("screen:{index}"), Wish { show: Some(true), ..Wish::default() });
    table.wishes = (0..6).map(always).collect();
    assert_eq!(of(&table.settle(&[]).0), 6);
}

#[test]
fn nobody_reads_the_same_twice() {
    let football = || Thing::new(ThingKind::Event, "football@2026-12-24");
    let snow = |id: &str| Thing::new(ThingKind::Weather, id);
    let worth = |says: &[Thing], notice_says: Option<Thing>, weather: Worth, wishes: &HashMap<String, Wish>| {
        let mut offers = usual().offers;
        offers.push(notice("a", Worth::Matters).tells(notice_says));
        offers[0].tells = says.to_vec();
        offers[1].tells = vec![football()];
        (offers[2].tells, offers[2].worth) = (vec![snow("")], weather);
        say_once(&mut offers, wishes);
        (offers[1].worth, offers[2].worth)
    };
    use Worth::{Little, Matters, Useful, Usual};
    let none = HashMap::new();
    assert_eq!(worth(&[], None, Useful, &none), (Usual, Useful));
    assert_eq!(worth(&[football()], None, Useful, &none), (Little, Useful));
    assert_eq!(worth(&[football(), snow("")], None, Useful, &none), (Little, Little));
    assert_eq!(worth(&[], Some(snow("heavy-snow")), Useful, &none), (Usual, Little));
    assert_eq!(worth(&[snow("")], None, Matters, &none), (Usual, Matters));
    // Nobody reads what is hidden.
    let hidden = HashMap::from([("day".into(), Wish { show: Some(false), ..Wish::default() })]);
    assert_eq!(worth(&[football()], None, Useful, &hidden), (Usual, Useful));
}

#[test]
fn only_one_thing_is_in_the_background() {
    let table = usual();
    let chosen = [pick("background", Background), pick("photo", Background), pick("day", Large)];
    let (things, others) = table.settle(&chosen);
    assert_eq!(names(&things), ["Day", "Background"]);
    assert!(others.iter().any(|other| other.name == "Photo"));
}

#[test]
fn what_somebody_chose_last_counts() {
    let at = |second: i64| Timestamp::from_second(second).unwrap();
    let mut table = usual();
    let mut page = |photo: Option<i64>, earth: Option<i64>, wishes: &[(&str, Option<bool>, i64)]| {
        table.offers[4].chosen_at = photo.map(at);
        table.offers[5].chosen_at = earth.map(at);
        let wishes = wishes
            .iter()
            .map(|(name, show, second)| ((*name).to_owned(), (Wish { show: *show, ..Wish::default() }, at(*second))));
        table.wishes = decided(&table.offers, wishes.collect());
        let (things, _) = table.settle(&table.by_rules());
        let behind = things.last().unwrap();
        (behind.name.clone(), behind.wish.show)
    };
    let photo = |show| ("Photo".to_owned(), show);
    let earth = |show| ("Background".to_owned(), show);
    assert_eq!(page(None, None, &[]), photo(None));
    assert_eq!(page(None, Some(1), &[]), earth(Some(true)));
    assert_eq!(page(Some(2), Some(1), &[]), photo(Some(true)));
    assert_eq!(page(None, Some(2), &[("photo", Some(true), 1)]), earth(Some(true)));
    assert_eq!(page(None, Some(2), &[("photo", Some(true), 3)]), photo(Some(true)));
    // They hid it before they chose another one.
    assert_eq!(page(None, Some(2), &[("background", Some(false), 1)]), earth(Some(true)));
    assert_eq!(page(None, Some(2), &[("background", Some(false), 3)]), photo(None));
    // They want it to be chosen for them again.
    assert_eq!(page(None, Some(2), &[("background", None, 3)]), photo(None));
}

#[test]
fn reads_what_the_assistant_chose() {
    let mut table = usual();
    table.offers.push(notice("a", Worth::Matters));
    table.offers.push(notice("b", Worth::Matters));
    let answer = "Here is the page:\n2, medium: Football is at 16:30.\n[3], Small: Snow from 14:00 — take care!\n\
                  9, small: There is no such thing\n1, huge: No such size\n7, medium\n7, small\n7, medium\n5, background: x";
    let picks = ask::read(&table, answer).unwrap();
    let read: Vec<_> = picks.iter().map(|pick| (pick.key.as_str(), pick.size, pick.why.as_str())).collect();
    assert_eq!(
        read,
        [
            ("upcoming", Medium, "Football is at 16:30"),
            // Nobody talks like that.
            ("weather", Small, ""),
            // There are two of this sort.
            ("notice:late:Matters", Medium, ""),
            ("notice:late:Matters", Medium, ""),
            // What it says about a picture that it has not seen is a guess.
            ("photo", Background, ""),
        ]
    );
    assert_eq!(ask::read(&table, "I cannot do that."), None);
    assert_eq!(ask::read(&table, "5, background: Only a photo"), None);
}

#[test]
fn a_new_choice_changes_only_what_is_new() {
    let mut table = usual();
    let worth = |table: &Table| table.offers.iter().map(|offer| (offer.key(), offer.worth)).collect();
    table.last = Last {
        situation: String::new(),
        picks: vec![pick("day", Large), pick("weather", Small), pick("upcoming", Medium), pick("photo", Background)],
        worth: worth(&table),
        is_now: true,
    };
    table.offers.push(notice("a", Worth::Matters));
    let read = |table: &Table, answer: &str| -> Vec<(String, HomeSize)> {
        ask::read(table, answer).unwrap().into_iter().map(|pick| (pick.key, pick.size)).collect()
    };
    let is = |known: &[(&str, HomeSize)]| -> Vec<(String, HomeSize)> {
        known.iter().map(|(key, size)| ((*key).to_owned(), *size)).collect()
    };
    let late = "notice:late:Matters";
    // Only the notice is new. The rest has other places and sizes for no reason, and the photo is gone.
    let answer = "1, large: a\n7, medium: b\n2, small: c\n3, medium: d\nnone, background: e";
    let right = [("day", Large), (late, Medium), ("weather", Small), ("upcoming", Medium), ("photo", Background)];
    assert_eq!(read(&table, answer), is(&right));
    // What is worth something else now may change.
    table.offers[2].worth = Worth::Matters;
    let right = [("day", Large), (late, Medium), ("upcoming", Medium), ("weather", Medium), ("photo", Background)];
    assert_eq!(read(&table, answer), is(&right));
    // At another time of the day everything may.
    table.last.is_now = false;
    let right = [("day", Large), (late, Medium), ("upcoming", Small), ("weather", Medium)];
    assert_eq!(read(&table, answer), is(&right));
}

#[test]
fn a_size_that_is_not_there_becomes_one_that_is() {
    let mut table = usual();
    table.offers.insert(1, offer(HomeKind::Schedule, Worth::Useful, &[Large]));
    let picks = ask::read(&table, "1, large: a\n2, medium: only large\n4, small: c\n6, background: d").unwrap();
    let picks: Vec<_> = picks.iter().map(|pick| (pick.key.as_str(), pick.size)).collect();
    assert_eq!(picks, [("day", Large), ("schedule", Large), ("weather", Small), ("photo", Background)]);
}

#[test]
fn the_assistant_is_told_what_there_is() {
    let mut table = usual();
    table.offers[2] = table.offers[2].clone().facts("4 degrees.\nSnow from 14:00");
    table.wishes = HashMap::from([
        ("photo".into(), Wish { show: Some(false), ..Wish::default() }),
        ("day".into(), Wish { show: Some(true), ..Wish::default() }),
    ]);
    table.last.picks = vec![pick("weather", Small), pick("photo", Background)];
    let habits = ask::habits(&table, &["house".into(), "screen:gone".into()]);
    let facts = ask::facts(&table, &asked("2026-12-24T07:05:00Z"), &habits);
    assert_eq!(
        facts,
        "It is Thursday, 24 December, 07:05 (morning).\n\nWhat could be there:\n\
         1. Day (large or medium; as usual).\n\
         2. Upcoming (medium or small or large; as usual).\n\
         3. Weather (small or medium or large; useful today). Says: 4 degrees. Snow from 14:00\n\
         4. House (only small; little to see).\n\
         5. Background (only background; little to see).\n\n\
         For the background: 5.\n\n\
         Always there, because they want it: 1.\n\n\
         What they often open at this time of the day: House.\n\n\
         There now, in this order:\n3, small (Weather)\n"
    );
}

#[test]
fn nothing_moves_while_nothing_is_different() {
    let situation = |now: &str, table: &Table| Fronts::situation(&asked(now), table);
    let (table, mut other) = (usual(), usual());
    let morning = situation("2026-12-24T07:05:00Z", &table);
    // Other words about the same are no reason.
    other.offers[2] = other.offers[2].clone().facts("5 degrees");
    other.offers.reverse();
    assert_eq!(situation("2026-12-23T08:00:00Z", &other), morning);
    // These are.
    assert_ne!(situation("2026-12-24T18:00:00Z", &table), morning);
    assert_ne!(situation("2026-12-26T07:05:00Z", &table), morning);
    other.offers[2].worth = Worth::Matters;
    assert_ne!(situation("2026-12-24T07:05:00Z", &other), morning);
    other = usual();
    other.wishes.insert("photo".into(), Wish { show: Some(false), ..Wish::default() });
    assert_ne!(situation("2026-12-24T07:05:00Z", &other), morning);
}

#[test]
fn a_size_that_somebody_chose_counts_more_than_any_other() {
    let mut table = usual();
    let large = Wish { size: Some(Large), ..Wish::default() };
    table.wishes = HashMap::from([("house".into(), large), ("photo".into(), large)]);
    let (things, _) = table.settle(&[pick("weather", Medium), pick("house", Small)]);
    let size = |name: &str| things.iter().find(|placed| placed.name == name).unwrap().size;
    assert_eq!((size("Weather"), size("House")), (Medium, Large));
    assert_eq!(size("Photo"), Background, "what is behind everything stays there");
}
