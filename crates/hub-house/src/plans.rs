//! What somebody has planned for a device: a command that it gets at a later time, also while the hub is gone.
//!
//! This is for real devices, for those that the hub reaches through a plugin, and for lamps that are made of them. What an
//! automation makes plans by itself (`later.ts` in `packages/home`), because its automation has to know what comes.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use hub_protocol::house::{Command, Later};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use tokio::{sync::Notify, time::sleep};

use crate::{
    SmartHome, SmartHomeError,
    automations::{APP, PLAN},
    home::{NO_LONGER, part_of, refused},
};

/// How they are called where everything about the automations is kept.
const PLANS: &str = "plans";
/// For one device. Nobody plans more than that by hand.
const MOST: usize = 50;
/// A lamp that should have gone on three hours ago stays off. That was the plan for another time.
const LATE: SignedDuration = SignedDuration::from_mins(10);
/// A device that doesn't answer may be back in a moment.
const AGAIN: Duration = Duration::from_secs(30);
/// The time of the computer can change while nobody looks.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// By the keys of their rows, each in the order of the time.
type All = BTreeMap<String, Vec<Later>>;

#[derive(Default)]
pub(crate) struct Plans {
    all: Mutex<All>,
    changed: Notify,
}

impl Plans {
    pub fn of(&self, row: &str) -> Vec<Later> {
        self.all.lock().get(row).cloned().unwrap_or_default()
    }
}

impl SmartHome {
    pub(crate) fn load_plans(&self) -> Result<(), SmartHomeError> {
        let all: All = self.0.store.rules(PLANS)?.unwrap_or_default();
        let rows: Vec<String> = all.keys().cloned().collect();
        *self.0.plans.all.lock() = all;
        rows.iter().for_each(|row| self.has_plans(row));
        Ok(())
    }

    /// Changes what is planned for a part of a device, and shows it.
    fn change_plans(&self, row: &str, change: impl FnOnce(&mut Vec<Later>)) -> Result<(), SmartHomeError> {
        {
            let mut all = self.0.plans.all.lock();
            change(all.entry(row.into()).or_default());
            all.retain(|_, plans| !plans.is_empty());
            self.0.store.keep_rules(PLANS, &*all)?;
        }
        self.0.plans.changed.notify_one();
        self.has_plans(row);
        Ok(())
    }

    /// Plans what the command `later` says, or cancels it.
    pub(crate) fn plan(&self, row: &str, command: &Command) -> Result<(), SmartHomeError> {
        let is_there =
            part_of(row).is_some_and(|(id, _)| self.0.guests.is_player(id).is_some() || self.0.devices.lock().contains_key(&id));
        if !is_there {
            return refused(NO_LONGER);
        }
        if command.plans().is_some() && self.0.plans.of(row).len() >= MOST {
            return refused(format!(
                "There are {MOST} scheduled changes for this device already. Cancel some of them first."
            ));
        }
        self.change_plans(row, |plans| Later::change(plans, command))?;
        self.remember(row, &self.readable(command), APP, None);
        Ok(())
    }

    /// Does what is planned when it's time, for as long as the home is there.
    pub async fn keep_plans(self) {
        let home = Arc::downgrade(&self.0);
        drop(self);
        loop {
            let Some(home) = home.upgrade().map(SmartHome) else { return };
            let now = Timestamp::now();
            let due: Vec<(String, Later)> = {
                let all = home.0.plans.all.lock();
                let due = |(row, plans): (&String, &Vec<Later>)| {
                    let due = plans.iter().filter(|plan| plan.at <= now).cloned();
                    due.map(|plan| (row.clone(), plan)).collect::<Vec<_>>()
                };
                all.iter().flat_map(due).collect()
            };
            for (row, plan) in due {
                let gone = home.change_plans(&row, |plans| plans.retain(|other| *other != plan));
                if let Err(error) = gone {
                    tracing::error!(%error, "What is planned can't be changed");
                }
                if now.duration_since(plan.at) > LATE {
                    let why = "The hub was off at the scheduled time";
                    home.remember(&row, &plan.command, PLAN, Some(why));
                } else {
                    tokio::spawn(carry_out(home.clone(), row, plan));
                }
            }
            let next = home.0.plans.all.lock().values().filter_map(|plans| Some(plans.first()?.at)).min();
            let wait = next.map_or(LOOK_EVERY, |next| {
                Duration::try_from(next.duration_since(Timestamp::now())).unwrap_or_default().min(LOOK_EVERY)
            });
            let plans = home.0.clone();
            drop(home);
            // Somebody may plan something for a time before that.
            tokio::select! {
                () = plans.plans.changed.notified() => {}
                () = sleep(wait) => {}
            }
        }
    }

    fn is_reachable(&self, row: &str) -> bool {
        let Some((id, _)) = part_of(row) else { return false };
        if let Some(device) = self.0.devices.lock().get(&id) {
            return device.rows.iter().any(|one| one.key == row && one.reachable);
        }
        self.0.guests.all.lock().get(&id).is_some_and(|guest| guest.known.guest.row.reachable)
    }
}

/// Waits a while for a device that doesn't answer.
async fn carry_out(home: SmartHome, row: String, plan: Later) {
    while !home.is_reachable(&row) && Timestamp::now().duration_since(plan.at) < LATE {
        sleep(AGAIN).await;
    }
    if let Err(error) = home.order_as(&row, &plan.command, PLAN).await {
        tracing::warn!(%error, "Something planned didn't work");
    }
}

#[cfg(test)]
mod tests {
    use hub_house_line::{Appliance, Guest, News, Row, RuleFile};
    use hub_protocol::house::{DeviceKind, LATER};
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    const HEATER: Uuid = Uuid::from_u128(7);

    fn heater(reachable: bool) -> Guest {
        let can = ["on", "off", "target"].map(String::from).to_vec();
        let (key, name) = (Guest::key(HEATER), "Heat pump".into());
        let row = Row { key, name, kind: DeviceKind::Climate, can, is_on: Some(false), reachable, ..Row::default() };
        Guest { id: HEATER, row, through: "A plugin".into() }
    }

    fn begin(folder: &std::path::Path, reachable: bool) -> SmartHome {
        let home = SmartHome::open(folder).unwrap();
        home.start_rules().unwrap();
        home.hear_guests(vec![heater(reachable)], true).unwrap();
        home
    }

    fn planned(home: &SmartHome) -> Vec<String> {
        home.0.plans.of(&Guest::key(HEATER)).iter().map(|plan| plan.command.name.clone()).collect()
    }

    fn history(home: &SmartHome) -> Vec<serde_json::Value> {
        home.look(HEATER).unwrap().happened.into_iter().map(|one| one.value).collect()
    }

    #[tokio::test]
    async fn what_is_planned_happens_at_its_time() {
        let folder = tempfile::tempdir().unwrap();
        let home = begin(folder.path(), true);
        let (_, mut news) = home.follow();
        let key = Guest::key(HEATER);
        let soon = Timestamp::now() + Duration::from_secs(1);
        let later = soon + SignedDuration::from_hours(3);
        for plan in
            [Command::new("off").later(later), Command::to("target", 21).later(soon), Command::new("on").later(later)]
        {
            home.order(&key, &plan).await.unwrap();
        }
        assert_eq!(planned(&home), ["target", "on"], "only one of them can happen");
        home.order(&key, &Command::to("target", 17).later(later)).await.unwrap();
        let cancels = home.0.plans.of(&key).iter().find(|plan| plan.command.name == "on").unwrap().cancels();
        home.order(&key, &cancels).await.unwrap();
        // The next start knows them too.
        home.stop_rules();
        drop((home, news));
        let home = begin(folder.path(), true);
        assert_eq!(planned(&home), ["target", "target"]);
        (_, news) = home.follow();
        tokio::spawn(home.clone().keep_plans());
        let (mut shown, mut is_done) = (Vec::new(), false);
        while !is_done || shown.last() != Some(&1) {
            match tokio::time::timeout(Duration::from_secs(10), news.recv()).await.unwrap().unwrap() {
                News::Wish { wish, command, device } => {
                    assert!(Timestamp::now() >= soon);
                    assert_eq!((device, command), (HEATER, Command::to("target", 21)));
                    home.guest_did(wish, None);
                    is_done = true;
                }
                News::Guests { guests } => {
                    shown.extend(guests.iter().filter_map(|one| Some(one.later.as_ref()?.len())))
                }
                _ => {}
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let last = history(&home).pop().unwrap();
        assert_eq!(last, json!({ "Command": "Target 21", "Started by": "Schedule" }));
        home.order(&key, &Command::new(LATER)).await.unwrap();
        assert_eq!(planned(&home), [""; 0]);
    }

    #[tokio::test]
    async fn a_lamp_on_a_plug_has_plans_of_its_own() {
        let folder = tempfile::tempdir().unwrap();
        let home = begin(folder.path(), true);
        let id = Uuid::from_u128(9);
        let (name, parts) = ("Lava lamp".into(), vec![Guest::key(HEATER)]);
        let lamp = Appliance { id, name, kind: DeviceKind::Light, parts, ..Appliance::default() };
        home.set_appliances(vec![lamp]).unwrap();
        let plans = |id: Uuid| {
            let all = home.0.guests.all.lock();
            let row = all[&id].row();
            assert_eq!(row.can.iter().filter(|name| *name == LATER).count(), 1);
            row.details.later.len()
        };
        assert_eq!((plans(id), plans(HEATER)), (0, 0));
        let soon = Timestamp::now() + Duration::from_millis(300);
        home.order(&Appliance::key(id), &Command::new("on").later(soon)).await.unwrap();
        assert_eq!((plans(id), plans(HEATER)), (1, 0));
        let (_, mut news) = home.follow();
        tokio::spawn(home.clone().keep_plans());
        let wish = async {
            loop {
                if let News::Wish { device, command, .. } = news.recv().await.unwrap() {
                    return (device, command);
                }
            }
        };
        let wish = tokio::time::timeout(Duration::from_secs(10), wish).await.unwrap();
        assert_eq!((wish, plans(id)), ((HEATER, Command::new("on")), 0), "its plug does it");
    }

    #[tokio::test]
    async fn what_an_automation_will_want_is_next_to_what_is_planned() {
        let folder = tempfile::tempdir().unwrap();
        let home = begin(folder.path(), true);
        let id = Uuid::from_u128(9);
        let (name, parts) = ("Lava lamp".into(), vec![Guest::key(HEATER)]);
        let lamp = Appliance { id, name, kind: DeviceKind::Light, parts, ..Appliance::default() };
        home.set_appliances(vec![lamp]).unwrap();
        // It goes on in an hour or two, and off an hour later.
        let hour = |hours: i64| {
            let at = Timestamp::now() + SignedDuration::from_hours(hours);
            home.0.rules.zone().to_datetime(at).strftime("%H:00").to_string()
        };
        let code = format!(
            "import {{ keep, time }} from \"home\";\nimport {{ lavaLamp }} from \"devices\";\n\
             keep(lavaLamp.isOn, () => time.isBetween(\"{}\", \"{}\"));",
            hour(2),
            hour(3)
        );
        let (name, version) = ("evening".into(), "1".into());
        let file = RuleFile { name, version, code, devices: vec!["lavaLamp".into()], ..RuleFile::default() };
        while home.in_code().await.unwrap().names.get(&id).is_none_or(|name| name != "lavaLamp") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        home.set_rules(vec![file]).unwrap();
        let comes = |id: Uuid| home.0.guests.all.lock()[&id].row().details.later;
        let wait = async {
            while comes(id).is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait).await.unwrap();
        let tomorrow = Timestamp::now() + SignedDuration::from_hours(24);
        home.order(&Appliance::key(id), &Command::new("off").later(tomorrow)).await.unwrap();
        let said: Vec<_> =
            comes(id).into_iter().map(|one| (one.command.name, one.is_planned, one.automation)).collect();
        let evening = || Some("evening".to_owned());
        let (on, off) = (("on".into(), false, evening()), ("off".into(), false, evening()));
        assert_eq!(said, [on, off, ("off".into(), true, None)]);
        assert!(comes(HEATER).is_empty(), "its plug only does what the lamp wants");
        home.set_rules(Vec::new()).unwrap();
        while comes(id).len() > 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(comes(id)[0].is_planned);
    }

    #[tokio::test]
    async fn a_plan_that_is_long_over_does_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let home = begin(folder.path(), true);
        let at = Timestamp::now() - SignedDuration::from_hours(1);
        let plan = Later { is_planned: true, ..Later::new(at, Command::new("on")) };
        home.change_plans(&Guest::key(HEATER), |plans| plans.push(plan)).unwrap();
        tokio::spawn(home.clone().keep_plans());
        while !planned(&home).is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let why =
            json!({ "Command": "On", "Started by": "Schedule", "Problem": "The hub was off at the scheduled time" });
        assert_eq!(history(&home), [why]);
    }
}
