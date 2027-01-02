//! Scenes that people make in the app. Like the heating of a room, each one becomes an automation with the code that the
//! assistant would write as well. Once that does more, the app only shows it.

use std::fmt::Write as _;

use hub_protocol::{
    Audience,
    house::{Command, Device, DeviceKind, HomeScene, InScene, SaveAutomation, SetScene},
};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    Automations, Kept, Result, RulesError, Saved, Who,
    names::{Import, Imports, Names, ROOMS, in_code},
};

const MADE: &str = " = new VirtualScene(";
/// What amounts are made with. They are in the code only if something needs them.
pub(crate) const UNITS: [&str; 4] = ["celsius", "color", "kelvin", "percent"];
/// A name is for a button.
const LONGEST_NAME: usize = 60;
const MOST_DEVICES: usize = 100;

/// What commands are in code, where they take nothing.
const PLAIN: [(&str, &str); 9] = [
    ("on", ".turnOn()"),
    ("off", ".turnOff()"),
    ("open", ".open()"),
    ("close", ".close()"),
    ("lock", ".lock()"),
    ("play", ".play()"),
    ("pause", ".pause()"),
    ("start", ".start()"),
    ("dock", ".dock()"),
];

/// The same for those that take a number, or a word in quotation marks.
const WITH_MORE: [(&str, &str, &str); 10] = [
    ("level", ".dimTo(percent(", "))"),
    ("level", ".position.set(percent(", "))"),
    ("level", ".speed.set(percent(", "))"),
    ("level", ".volume.set(percent(", "))"),
    ("color", ".color.set(color(", "))"),
    ("warmth", ".whiteness.set(kelvin(", "))"),
    ("target", ".targetTemperature.set(celsius(", "))"),
    ("app", ".app.set(", ")"),
    ("mode", ".mode.set(", ")"),
    ("mode", ".set(", ")"),
];

/// What stands in the code for these commands. None if a scene can't do one of them with this device.
fn calls(device: &Device, commands: &[Command]) -> Option<Vec<String>> {
    // A value of an automation, such as the mode of the house, is set itself.
    let is_value = device.kind == DeviceKind::Setting && device.details.made_by.is_some();
    let call = |command: &Command| {
        let name = &*command.name;
        if is_value && matches!(name, "on" | "off") {
            return Some(format!(".set({})", name == "on"));
        }
        if let Some((_, code)) = PLAIN.iter().find(|(known, _)| *known == name) {
            return Some((*code).to_owned());
        }
        let before = match (name, device.kind) {
            ("level", DeviceKind::Light) => ".dimTo(percent(",
            ("level", DeviceKind::Cover) => ".position.set(percent(",
            ("level", DeviceKind::Fan) => ".speed.set(percent(",
            ("level", DeviceKind::Media) => ".volume.set(percent(",
            ("app", _) => ".app.set(",
            ("mode", _) if is_value => ".set(",
            ("mode", _) => ".mode.set(",
            ("color", _) => ".color.set(color(",
            ("warmth", _) => ".whiteness.set(kelvin(",
            ("target", _) => ".targetTemperature.set(celsius(",
            _ => return None,
        };
        let (_, _, after) = WITH_MORE.iter().find(|(_, known, _)| *known == before)?;
        // `percent(50)` and not `percent(50.0)`.
        let to = command.to.as_f64().map_or_else(|| command.to.to_string(), |number| number.to_string());
        Some(format!("{before}{to}{after}"))
    };
    let mut all: Vec<String> = commands.iter().map(call).collect::<Option<_>>()?;
    // The speed alone doesn't turn a fan on.
    if device.kind == DeviceKind::Fan && commands.iter().any(|command| command.name == "level") {
        all.push(".turnOn()".into());
    }
    Some(all)
}

/// The device in a line, and what it does there.
fn read_line(line: &str) -> Option<(&str, Command)> {
    let line = line.strip_prefix("  ")?.strip_suffix(';')?;
    for (is_on, code) in [("on", ".set(true)"), ("off", ".set(false)")].into_iter().chain(PLAIN) {
        if let Some(device) = line.strip_suffix(code) {
            return Some((device, Command::new(is_on)));
        }
    }
    WITH_MORE.iter().find_map(|(name, before, after)| {
        let (device, rest) = line.split_once(before)?;
        let to: Value = serde_json::from_str(rest.strip_suffix(after)?).ok()?;
        Some((device, Command::to(name, to.as_f64().map_or(to, Value::from))))
    })
}

/// What a line sets in the file with these imports, and how.
pub(crate) fn in_import(line: &str, imports: &Imports) -> Option<(Import, String)> {
    let (device, _) = read_line(line)?;
    let call = line.trim_start().strip_prefix(device)?.strip_suffix(';')?;
    Some((imports.global(device)?, call.to_owned()))
}

/// The lines that set these devices, or what is wrong. `who` is what they are for, such as `A scene`.
pub(crate) fn lines_for(names: &Names, devices: &[InScene], who: &str) -> Result<Vec<(Import, String)>> {
    let mut lines = Vec::new();
    for InScene { device, to } in devices {
        let device = names.all.iter().find(|one| one.id == *device).ok_or(RulesError::NotFound)?;
        let cannot = || RulesError::Refused(format!("{who} can't set “{}” like this", device.name));
        let mut commands = Vec::new();
        for command in to {
            let command = command.clone().check(device).map_err(RulesError::Refused)?;
            // Nobody stands there and looks.
            if device.needs_care(&command) {
                return Err(cannot());
            }
            commands.push(command);
        }
        let calls = calls(device, &commands).filter(|calls| !calls.is_empty()).ok_or_else(cannot)?;
        let Some(import) = names.import(device.id) else {
            let words = format!("“{}” is still being set up. Try again in a moment", device.name);
            return Err(RulesError::Refused(words));
        };
        lines.extend(calls.into_iter().map(|call| (import.clone(), call)));
    }
    Ok(lines)
}

/// What such lines set, without the devices that aren't there any more.
pub(crate) fn devices_in(lines: &[(Import, String)], names: &Names) -> Vec<InScene> {
    let mut devices: Vec<InScene> = Vec::new();
    for (import, call) in lines {
        let Some((_, command)) = read_line(&format!("  {call};")) else { continue };
        let Some(device) = names.device(import, |device| device.can(&command.name)) else { continue };
        match devices.iter_mut().find(|one| one.device == device) {
            // A fan with a speed is on.
            Some(known) if command.name == "on" && known.to.iter().any(|one| one.name == "level") => {}
            Some(known) => known.to.push(command),
            None => devices.push(InScene { device, to: vec![command] }),
        }
    }
    devices
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Written {
    /// What the scene is called in code. Its history and everything that people have chosen for it hang on that, so it stays
    /// the same when the scene gets another name.
    constant: String,
    name: String,
    room: Option<String>,
    lines: Vec<(Import, String)>,
}

impl Written {
    fn write(&self) -> String {
        let room = self.room.as_ref().map(|room| Import::new(ROOMS, room));
        let mut taken = vec!["VirtualScene", &self.constant];
        taken.extend(UNITS);
        let imports = Imports::new(self.lines.iter().map(|(import, _)| import).chain(&room), &taken);
        let mut code = String::from("import { ");
        for unit in UNITS.iter().filter(|unit| self.lines.iter().any(|(_, call)| call.contains(&format!("({unit}(")))) {
            let _ = write!(code, "{unit}, ");
        }
        let _ = writeln!(code, "VirtualScene }} from \"home\";\n{}", imports.write());
        let _ = writeln!(code, "export const {}{MADE}{}, () => {{", self.constant, quoted(&self.name));
        for (device, call) in &self.lines {
            let _ = writeln!(code, "  {}{call};", imports.local(device));
        }
        let room = room.map(|room| format!(", {}", imports.local(&room))).unwrap_or_default();
        code + "}" + &room + ");\n"
    }

    /// Only what was written like above.
    fn read(code: &str) -> Option<Self> {
        let imports = Imports::read(code);
        let (head, rest) = code.split_once(MADE)?;
        let (name, rest) = rest.split_once(", () => {\n")?;
        let (lines, end) = rest.split_once("\n}")?;
        let room = match end.strip_suffix(");\n")?.strip_prefix(", ") {
            Some(room) => Some(imports.global(room)?.name),
            None => None,
        };
        let read = Self {
            constant: head.rsplit_once("export const ")?.1.to_owned(),
            name: serde_json::from_str(name).ok()?,
            room,
            lines: lines.lines().map(|line| in_import(line, &imports)).collect::<Option<_>>()?,
        };
        (read.write() == code).then_some(read)
    }

    /// As people have chosen it, without the devices that aren't there any more.
    fn setup(&self, names: &Names) -> SetScene {
        let devices = devices_in(&self.lines, names);
        let room = self.room.as_ref().and_then(|room| names.room(room));
        SetScene { name: self.name.clone(), room, devices }
    }
}

fn quoted(words: &str) -> String {
    Value::from(words).to_string()
}

fn is_scene(code: &str) -> bool {
    code.contains(MADE)
}

impl Automations {
    /// The scenes that this home has made.
    pub async fn scenes(&self, who: &Who) -> Result<Vec<HomeScene>> {
        let all = self.all(who).await?;
        let is_one = |kept: &&Kept| kept.audience == Audience::Home && is_scene(&kept.row.code);
        if !all.iter().any(|kept| is_one(&kept)) {
            return Ok(Vec::new());
        }
        let names = self.names_in_code(&all).await?;
        let scene = |kept: &Kept| HomeScene {
            automation: kept.row.automation,
            setup: Written::read(&kept.row.code).map(|written| written.setup(&names)),
        };
        Ok(all.iter().filter(is_one).map(scene).collect())
    }

    /// Saves a new one, or changes the one of this automation.
    pub async fn set_scene(&self, who: &Who, automation: Option<Uuid>, new: SetScene) -> Result<HomeScene> {
        let refused = |words: String| Err(RulesError::Refused(words));
        let name = new.name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            return refused("Enter a name for the scene".into());
        }
        if name.chars().count() > LONGEST_NAME {
            return refused(format!("Choose a name with at most {LONGEST_NAME} letters"));
        }
        if new.devices.is_empty() {
            return refused("Select the devices that the scene sets".into());
        }
        if new.devices.len() > MOST_DEVICES {
            return refused(format!("Select at most {MOST_DEVICES} devices"));
        }
        let all = self.all(who).await?;
        let known = match automation {
            None => None,
            Some(id) => {
                let kept = all.iter().find(|kept| kept.row.automation == id).ok_or(RulesError::NotFound)?;
                let Some(written) = Written::read(&kept.row.code) else {
                    return refused("The automation of this scene does more. Tell the assistant what to change".into());
                };
                Some(written)
            }
        };
        // A room or a device may have been added just now.
        self.say_rooms(false).await?;
        let names = self.names_in_code(&all).await?;
        let lines = lines_for(&names, &new.devices, "A scene")?;
        let room = new.room.map(|room| names.rooms.get(&room).cloned().ok_or(RulesError::NotFound)).transpose()?;
        let constant = known.map_or_else(|| in_code(&name), |known| known.constant);
        let written = Written { constant, name: name.clone(), room, lines };
        let save = SaveAutomation {
            id: automation,
            name: Some(name),
            about: automation.is_none().then(|| "Sets several devices at once when someone starts it.".into()),
            code: Some(written.write()),
            audience: Some(Audience::Home),
            ..SaveAutomation::default()
        };
        // The devices were looked at here, so the types are right.
        let Saved { automation, checked, .. } = self.save_as(who, save, false).await?;
        match automation {
            Some(automation) => Ok(HomeScene { automation: automation.id, setup: Some(written.setup(&names)) }),
            None => refused(checked.mistakes.into_iter().next().map(|mistake| mistake.words).unwrap_or_default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use hub_typescript::compile;
    use serde_json::json;

    use super::*;

    fn device(kind: &str, made_by: Option<&str>) -> Device {
        serde_json::from_value(json!({
            "id": Uuid::now_v7(), "plugin": Uuid::nil(), "name": "It", "kind": kind, "reachable": true,
            "changed_at": "2027-01-02T08:00:00Z", "details": { "made_by": made_by },
        }))
        .unwrap()
    }

    #[test]
    fn what_was_written_is_read_again() {
        let light = [Command::to("color", "#ffb46b"), Command::to("level", 20.5)];
        let all = [
            ("devices", "ceiling", device("light", None), vec![Command::new("off")]),
            ("devices", "percent", device("light", None), light.to_vec()),
            ("devices", "strip.plug1", device("switch", None), vec![Command::new("on")]),
            ("devices", "blind", device("cover", None), vec![Command::to("level", 30.0)]),
            ("devices", "fan", device("fan", None), vec![Command::to("level", 50.0)]),
            ("devices", "frontDoor", device("lock", None), vec![Command::new("lock")]),
            ("devices", "speaker", device("media", None), vec![Command::to("level", 30.0), Command::new("play")]),
            ("devices", "tv", device("media", None), vec![Command::to("app", "Netflix"), Command::to("level", 12.0)]),
            (
                "devices",
                "pump",
                device("climate", None),
                vec![Command::to("mode", "heat"), Command::to("target", 19.0)],
            ),
            ("./house", "house", device("setting", Some("house")), vec![Command::to("mode", "Good “night”")]),
            ("./guests", "guests", device("setting", Some("guests")), vec![Command::new("off")]),
        ];
        let lines = all.iter().flat_map(|(from, name, device, commands)| {
            calls(device, commands).unwrap().into_iter().map(|call| (Import::new(from, name), call))
        });
        let written = Written {
            constant: "movieNight".into(),
            name: "Movie night, “with” \"friends\"".into(),
            room: Some("livingRoom".into()),
            lines: lines.collect(),
        };
        let code = written.write();
        for line in [
            "import { celsius, color, percent, VirtualScene } from \"home\";",
            "  percentDevice.color.set(color(\"#ffb46b\"));\n  percentDevice.dimTo(percent(20.5));",
            "  fan.speed.set(percent(50));\n  fan.turnOn();",
            "  house.set(\"Good “night”\");\n  guests.set(false);\n}, livingRoom);",
        ] {
            assert!(code.contains(line), "{line} in\n{code}");
        }
        compile(&code, |_| true).unwrap_or_else(|mistakes| panic!("{mistakes:?} in\n{code}"));
        assert_eq!(Written::read(&code).as_ref(), Some(&written));

        let names = Names {
            rooms: [(Uuid::nil(), "livingRoom".to_owned())].into(),
            devices: all.iter().filter(|one| one.0 == "devices").map(|one| (one.2.id, one.1.to_owned())).collect(),
            made: all
                .iter()
                .filter(|one| one.0 != "devices")
                .map(|one| (one.2.id, Import::new(one.0, one.1)))
                .collect(),
            all: all.iter().map(|one| one.2.clone()).collect(),
        };
        let setup = written.setup(&names);
        assert_eq!((setup.room, setup.devices.len()), (Some(Uuid::nil()), all.len()));
        for (is, (_, _, device, commands)) in setup.devices.iter().zip(&all) {
            assert_eq!((is.device, &is.to), (device.id, commands));
        }
    }

    #[test]
    fn code_that_does_more_is_left_alone() {
        let lines = vec![(Import::new("devices", "lamp"), ".turnOff()".to_owned())];
        let written = Written { constant: "night".into(), name: "Night".into(), room: None, lines };
        let code = written.write();
        assert_eq!(Written::read(&code), Some(written));
        for more in [code.replace("lamp.turnOff();", "if (sun.isDown()) lamp.turnOff();"), format!("{code}// Mine\n")] {
            assert!(is_scene(&more) && Written::read(&more).is_none(), "{more}");
        }
    }
}
