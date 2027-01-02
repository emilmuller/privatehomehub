//! The weekly schedules that people set up in the app, such as when a heat pump warms the house in the morning. Like a
//! scene, each one becomes an automation with the code that the assistant would write as well.

use std::{collections::BTreeSet, fmt::Write as _};

use hub_protocol::{
    Audience,
    house::{Day, SaveAutomation, SetSchedule, WeekSchedule, WeeklyChange},
};
use jiff::civil::Time;
use uuid::Uuid;

use crate::{
    Automations, Kept, Result, RulesError, Saved, Who,
    names::{Import, Imports, Names},
    scenes::{UNITS, devices_in, in_import, lines_for},
};

const MADE: &str = "/** The weekly schedule of “";
const END: &str = "”. */\n";
const MOST_CHANGES: usize = 100;

#[derive(Debug, Clone, Default, PartialEq)]
struct Written {
    /// What the device was called when somebody set it up. Only people read it.
    device: String,
    changes: Vec<Change>,
}

#[derive(Debug, Clone, PartialEq)]
struct Change {
    at: Time,
    days: BTreeSet<Day>,
    lines: Vec<(Import, String)>,
}

impl Written {
    fn write(&self) -> String {
        let lines = || self.changes.iter().flat_map(|change| &change.lines);
        let taken: Vec<&str> = ["at", "whenever"].into_iter().chain(UNITS).collect();
        let imports = Imports::new(lines().map(|(import, _)| import), &taken);
        let mut code = String::from("import { at, ");
        for unit in UNITS.iter().filter(|unit| lines().any(|(_, call)| call.contains(&format!("({unit}(")))) {
            let _ = write!(code, "{unit}, ");
        }
        let _ = write!(code, "whenever }} from \"home\";\n{}\n{MADE}{}{END}", imports.write(), self.device);
        for Change { at, days, lines } in &self.changes {
            let days: Vec<_> = days.iter().map(|day| format!("\"{}\"", day.name())).collect();
            let on = if days.is_empty() { String::new() } else { format!(", {{ on: [{}] }}", days.join(", ")) };
            let _ = writeln!(code, "whenever(at(\"{}\"{on}), () => {{", at.strftime("%H:%M"));
            for (device, call) in lines {
                let _ = writeln!(code, "  {}{call};", imports.local(device));
            }
            code += "});\n";
        }
        code
    }

    /// Only what was written like above.
    fn read(code: &str) -> Option<Self> {
        let imports = Imports::read(code);
        let (device, rest) = code.split_once(MADE)?.1.split_once(END)?;
        let change = |text: &str| {
            let (head, lines) = text.split_once("), () => {\n")?;
            let (at, on) = head.split_once(", ").map_or((head, None), |(at, on)| (at, Some(on)));
            let days = match on {
                Some(on) => serde_json::from_str(on.strip_prefix("{ on: ")?.strip_suffix(" }")?).ok()?,
                None => BTreeSet::new(),
            };
            let lines = lines.lines().map(|line| in_import(line, &imports)).collect::<Option<_>>()?;
            Some(Change { at: at.trim_matches('"').parse().ok()?, days, lines })
        };
        let changes = rest.split("});\n").filter(|text| !text.is_empty());
        let changes = changes.map(|text| change(text.strip_prefix("whenever(at(")?)).collect::<Option<_>>()?;
        let read = Self { device: device.to_owned(), changes };
        (read.write() == code).then_some(read)
    }

    /// As people have chosen it, without the devices that aren't there any more. None if nothing of it is left.
    fn setup(&self, names: &Names) -> Option<SetSchedule> {
        let change = |change: &Change| WeeklyChange {
            at: change.at,
            days: change.days.iter().copied().collect(),
            to: devices_in(&change.lines, names),
        };
        let changes: Vec<_> = self.changes.iter().map(change).filter(|change| !change.to.is_empty()).collect();
        let first = changes.first()?.to.first()?.device;
        // The device itself, if only one of its settings is in there.
        let first = names.all.iter().find(|device| device.id == first)?;
        let main = names.all.iter().filter(|device| device.is_one_with(first)).find(|one| one.name == self.device);
        Some(SetSchedule { device: main.unwrap_or(first).id, changes })
    }
}

fn is_schedule(code: &str) -> bool {
    code.contains(MADE)
}

impl Automations {
    /// The weekly schedules that this home has made.
    pub async fn schedules(&self, who: &Who) -> Result<Vec<WeekSchedule>> {
        let all = self.all(who).await?;
        let is_one = |kept: &&Kept| kept.audience == Audience::Home && is_schedule(&kept.row.code);
        if !all.iter().any(|kept| is_one(&kept)) {
            return Ok(Vec::new());
        }
        let names = self.names_in_code(&all).await?;
        let schedule = |kept: &Kept| WeekSchedule {
            automation: kept.row.automation,
            setup: Written::read(&kept.row.code).and_then(|written| written.setup(&names)),
        };
        Ok(all.iter().filter(is_one).map(schedule).collect())
    }

    /// Saves a new one, or changes the one of this automation. Without anything in it, it's removed, and there is no answer.
    pub async fn set_schedule(
        &self,
        who: &Who,
        automation: Option<Uuid>,
        new: SetSchedule,
    ) -> Result<Option<WeekSchedule>> {
        let refused = |words: String| Err(RulesError::Refused(words));
        if new.changes.len() > MOST_CHANGES {
            return refused(format!("A schedule can have at most {MOST_CHANGES} changes"));
        }
        let all = self.all(who).await?;
        if let Some(id) = automation {
            let kept = all.iter().find(|kept| kept.row.automation == id).ok_or(RulesError::NotFound)?;
            if Written::read(&kept.row.code).is_none() {
                return refused("The automation of this schedule does more. Tell the assistant what to change".into());
            }
            if new.changes.is_empty() {
                self.remove(who, id, "The weekly schedule is empty").await?;
                return Ok(None);
            }
        }
        if new.changes.is_empty() {
            return refused("Add a change to the schedule".into());
        }
        // A device may have been added just now.
        self.say_rooms(false).await?;
        let names = self.names_in_code(&all).await?;
        let device = names.all.iter().find(|one| one.id == new.device).ok_or(RulesError::NotFound)?;
        let mut changes = Vec::new();
        for WeeklyChange { at, days, to } in &new.changes {
            if to.is_empty() {
                return refused("Select what the schedule changes".into());
            }
            let days: BTreeSet<Day> = days.iter().copied().collect();
            // All seven are every day.
            let days = if days.len() == Day::ALL.len() { BTreeSet::new() } else { days };
            changes.push(Change { at: *at, days, lines: lines_for(&names, to, "A schedule")? });
        }
        changes.sort_by_key(|change| (change.at, change.days.clone()));
        let called = device.name.replace("*/", "").replace(['“', '”', '\n'], "");
        let written = Written { device: called, changes };
        let save = SaveAutomation {
            id: automation,
            name: automation.is_none().then(|| format!("Weekly schedule of {}", device.name)),
            about: automation.is_none().then(|| "Sets the device at the same times every week.".into()),
            code: Some(written.write()),
            audience: Some(Audience::Home),
            ..SaveAutomation::default()
        };
        // The devices were looked at here, so the types are right.
        let Saved { automation, checked, .. } = self.save_as(who, save, false).await?;
        match automation {
            Some(automation) => Ok(Some(WeekSchedule { automation: automation.id, setup: written.setup(&names) })),
            None => refused(checked.mistakes.into_iter().next().map(|mistake| mistake.words).unwrap_or_default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use hub_typescript::compile;

    use super::*;

    #[test]
    fn what_was_written_is_read_again() {
        let pump = Import::new("devices", "hallPump");
        // It has the name of something that the file needs itself.
        let at = Import::new("devices", "at");
        let change = |at: &str, days: &[Day], lines: &[(&Import, &str)]| Change {
            at: at.parse().unwrap(),
            days: days.iter().copied().collect(),
            lines: lines.iter().map(|(import, call)| ((*import).clone(), (*call).to_owned())).collect(),
        };
        let written = Written {
            device: "Hall pump".into(),
            changes: vec![
                change(
                    "06:30",
                    &[Day::Monday, Day::Friday],
                    &[(&pump, ".mode.set(\"heat\")"), (&pump, ".targetTemperature.set(celsius(21))")],
                ),
                change("22:00", &[], &[(&pump, ".turnOff()"), (&at, ".mode.set(\"1\")")]),
            ],
        };
        let code = written.write();
        let expected = "import { at, celsius, whenever } from \"home\";\nimport { at as atDevice, hallPump } from \
                        \"devices\";\n\n/** The weekly schedule of “Hall pump”. */\nwhenever(at(\"06:30\", { on: \
                        [\"Monday\", \"Friday\"] }), () => {\n  hallPump.mode.set(\"heat\");\n  \
                        hallPump.targetTemperature.set(celsius(21));\n});\nwhenever(at(\"22:00\"), () => {\n  \
                        hallPump.turnOff();\n  atDevice.mode.set(\"1\");\n});\n";
        assert_eq!(code, expected);
        compile(&code, |_| true).unwrap_or_else(|mistakes| panic!("{mistakes:?} in\n{code}"));
        assert_eq!(Written::read(&code), Some(written));
        for more in
            [format!("{code}// Mine\n"), code.replace("  hallPump.turnOff();", "  if (true) hallPump.turnOff();")]
        {
            assert!(is_schedule(&more) && Written::read(&more).is_none(), "{more}");
        }
    }
}
