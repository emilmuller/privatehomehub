//! What a device does every week at the same times, in words.

use hub_protocol::house::{Day, Device, SetSchedule, WeekSchedule, WeeklyChange};
use hub_words::Region;
use jiff::civil::Weekday;

use super::{
    main_of, name_within,
    scenes::{as_in, how_in_scene},
};

/// So many days in a row are better said as a span.
const SPAN: usize = 3;

/// Such as `Every day`, `Mon–Fri`, `Weekends` and `Mon, Wed`.
pub fn days(on: &[Day], first: Weekday) -> String {
    let is_on = |day: &Day| on.is_empty() || on.contains(day);
    let week: Vec<Day> = Day::from(first).collect();
    let chosen: Vec<Day> = week.iter().copied().filter(is_on).collect();
    if chosen.len() == week.len() {
        return "Every day".into();
    }
    if chosen.len() == 2 && chosen.iter().all(|day| day.is_weekend()) {
        return "Weekends".into();
    }
    let runs = week.chunk_by(|one, next| is_on(one) == is_on(next)).filter(|run| is_on(&run[0]));
    let words = runs.flat_map(|run| match run {
        [first, .., last] if run.len() >= SPAN => vec![format!("{}–{}", short(*first), short(*last))],
        _ => run.iter().map(|day| short(*day).to_owned()).collect(),
    });
    words.collect::<Vec<_>>().join(", ")
}

/// `Mon` for Monday.
pub fn short(day: Day) -> &'static str {
    &day.name()[..3]
}

/// What a device is set to at one of the times, such as `Heat, 21°, Fan speed (2)`.
pub fn becomes(change: &WeeklyChange, main: &Device, all: &[Device], region: &Region) -> String {
    let one = |device: &Device, to| {
        let how = how_in_scene(&as_in(device, to), region);
        if device.id == main.id { how } else { format!("{} ({how})", name_within(device, main)) }
    };
    let mut set: Vec<_> =
        change.to.iter().filter_map(|one| all.iter().find(|it| it.id == one.device).zip(Some(one))).collect();
    set.sort_by_key(|(device, _)| device.id != main.id);
    let words: Vec<String> = set.into_iter().map(|(device, to)| one(device, &to.to)).collect();
    // Everything that it sets is gone.
    if words.is_empty() { "No longer possible".into() } else { words.join(", ") }
}

/// The schedules of a device, and of what is on its page, such as its settings. Without those that were changed in code.
pub fn of_device<'a>(
    main: &Device,
    schedules: &'a [WeekSchedule],
    all: &[Device],
) -> Vec<(&'a WeekSchedule, &'a SetSchedule)> {
    let is_its = |set: &SetSchedule| {
        set.device == main.id
            || all
                .iter()
                .find(|it| it.id == set.device)
                .and_then(|it| main_of(it, all))
                .is_some_and(|it| it.id == main.id)
    };
    schedules.iter().filter_map(|one| Some((one, one.setup.as_ref().filter(|set| is_its(set))?))).collect()
}

/// By time, and for the same time by day.
pub fn sort(changes: &mut [WeeklyChange], first: Weekday) {
    let place =
        |change: &WeeklyChange| Day::from(first).position(|day| change.days.is_empty() || change.days.contains(&day));
    changes.sort_by_key(|change| (change.at, place(change)));
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::{Command, InScene};
    use jiff::civil::time;
    use serde_json::json;
    use uuid::Uuid;

    use super::super::tests::device;
    use super::*;

    #[test]
    fn days_are_short() {
        use Day::*;
        let say = |on: &[Day]| days(on, Weekday::Monday);
        assert_eq!(say(&[]), "Every day");
        assert_eq!(say(&Day::ALL), "Every day");
        assert_eq!(say(&[Friday, Monday, Tuesday, Wednesday, Thursday]), "Mon–Fri");
        assert_eq!(say(&[Sunday, Saturday]), "Weekends");
        assert_eq!(say(&[Monday, Tuesday]), "Mon, Tue");
        assert_eq!(say(&[Monday, Wednesday, Friday, Saturday, Sunday]), "Mon, Wed, Fri–Sun");
        let on = [Sunday, Monday, Tuesday, Thursday];
        assert_eq!(days(&on, Weekday::Sunday), "Sun–Tue, Thu");
        assert_eq!(days(&on, Weekday::Monday), "Mon, Tue, Thu, Sun");
    }

    #[test]
    fn a_change_says_what_it_sets() {
        let (pump, fan) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let all = [
            device(json!({
                "id": pump, "name": "Hall heat pump", "kind": "climate", "can": ["on", "off", "mode", "target"], "unit": "°C",
                "is_on": false, "mode": "off", "target": 19, "details": { "thing": "one", "modes": ["off", "heat"] },
            })),
            device(json!({
                "id": fan, "name": "Hall heat pump fan speed", "kind": "setting", "can": ["mode"], "mode": "auto",
                "details": { "thing": "one", "modes": ["auto", "1", "2"] },
            })),
        ];
        let region = Region::from_locale("nb-NO");
        let heats = vec![Command::to("mode", "heat"), Command::to("target", 21.)];
        let to = vec![
            InScene { device: fan, to: vec![Command::to("mode", "2")] },
            InScene { device: pump, to: heats },
            InScene { device: Uuid::from_u128(9), to: vec![Command::new("on")] },
        ];
        let change = WeeklyChange { at: time(6, 30, 0, 0), days: vec![Day::Monday], to };
        let words = becomes(&change, &all[0], &all, &region);
        assert!(words.starts_with("Heat") && words.contains("21") && words.ends_with(", Fan speed (2)"), "{words}");
        let gone = WeeklyChange { to: vec![change.to[2].clone()], ..change.clone() };
        assert_eq!(becomes(&gone, &all[0], &all, &region), "No longer possible");

        let automation = Uuid::from_u128(5);
        let of =
            |device| WeekSchedule { automation, setup: Some(SetSchedule { device, changes: vec![change.clone()] }) };
        let schedules = [of(pump), of(fan), of(Uuid::from_u128(9)), WeekSchedule { automation, setup: None }];
        assert_eq!(of_device(&all[0], &schedules, &all).len(), 2);

        let mut changes = vec![
            WeeklyChange { at: time(22, 0, 0, 0), ..change.clone() },
            WeeklyChange { days: vec![Day::Sunday], ..change.clone() },
            change.clone(),
        ];
        sort(&mut changes, Weekday::Monday);
        assert_eq!(changes[0].days, [Day::Monday]);
        sort(&mut changes, Weekday::Sunday);
        assert_eq!((&changes[0].days[..], changes[2].at), (&[Day::Sunday][..], time(22, 0, 0, 0)));
    }
}
