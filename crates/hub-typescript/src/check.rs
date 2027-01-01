//! Has the compiler of TypeScript look at the types.

use std::{io, path::PathBuf, process::Stdio, time::Duration};

use tokio::process::Command;

use crate::{HOME, Problem};

/// It takes less than a second on most computers, and some seconds on a small one.
const PATIENCE: Duration = Duration::from_secs(60);

/// What is there in every file, besides the language itself.
const EVERYWHERE: &str = "/** Writes something into the log of the rule. */
declare const console: { log(...words: unknown[]): void; info(...words: unknown[]): void; warn(...words: unknown[]): void; error(...words: unknown[]): void };
";

const SETTINGS: &str = r#"{
  "compilerOptions": {
    "target": "es2023",
    "lib": ["es2023", "esnext.disposable"],
    "types": [],
    "module": "preserve",
    "moduleResolution": "bundler",
    "paths": { "home": ["./home.d.ts"], "devices": ["./devices.d.ts"], "rooms": ["./rooms.d.ts"], "floors": ["./floors.d.ts"] },
    "strict": true,
    "noImplicitOverride": true,
    "noFallthroughCasesInSwitch": true,
    "isolatedModules": true,
    "skipLibCheck": true,
    "noEmit": true
  },
  "include": ["everywhere.d.ts", "rules/*.ts"]
}"#;

#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    #[error("The compiler of TypeScript doesn't run: {0}")]
    Program(#[from] io::Error),
    #[error("The compiler of TypeScript took too long")]
    Slow,
    #[error("The compiler of TypeScript said something that isn't clear: {0}")]
    Unclear(String),
}

/// The modules with what there is in this home. Each is the text of a `.d.ts`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OfHome {
    pub devices: String,
    pub rooms: String,
    pub floors: String,
}

/// Rules to check, each with its name.
#[derive(Debug, Clone, Default)]
pub struct Rules<'a> {
    pub files: Vec<(&'a str, &'a str)>,
    /// Those for everyone that the others use while only some people can see them, with the names of what they export. In the
    /// engine, only devices and values get across, and so it's the same here: each has a module that stands for it.
    pub lenders: Vec<(&'a str, &'a str, Vec<String>)>,
}

impl<'a, F: IntoIterator<Item = (&'a str, &'a str)>> From<F> for Rules<'a> {
    fn from(files: F) -> Self {
        Self { files: files.into_iter().collect(), lenders: Vec::new() }
    }
}

/// The module that stands for a file for everyone. Types stay what they are.
fn stands_for(name: &str, exports: &[String]) -> String {
    let lines = exports.iter().map(|one| format!("export declare const {one}: Borrowed<typeof its.{one}>;\n"));
    format!(
        "import type {{ Borrowed }} from \"home\";\nimport type * as its from \"../everyone/{name}\";\n\
         export type * from \"../everyone/{name}\";\n{}",
        lines.collect::<String>()
    )
}

/// The compiler of TypeScript, see `typescript` in `hub-libraries`.
#[derive(Debug, Clone)]
pub struct Checker {
    program: PathBuf,
}

impl Checker {
    pub fn new(program: PathBuf) -> Self {
        Self { program }
    }

    /// Checks rules together with what they know about this home. Says what is wrong in which one.
    pub async fn check<'a>(
        &self,
        rules: impl Into<Rules<'a>>,
        home: &OfHome,
    ) -> Result<Vec<(String, Problem)>, CheckError> {
        let Rules { files, lenders } = rules.into();
        let folder = tempfile::tempdir()?;
        let at = |name: &str| folder.path().join(name);
        std::fs::create_dir(at("rules"))?;
        for (name, text) in [
            ("tsconfig.json", SETTINGS),
            ("everywhere.d.ts", EVERYWHERE),
            ("home.d.ts", HOME),
            ("devices.d.ts", &home.devices),
            ("rooms.d.ts", &home.rooms),
            ("floors.d.ts", &home.floors),
        ] {
            std::fs::write(at(name), text)?;
        }
        std::fs::create_dir(at("everyone"))?;
        for (name, code) in files {
            std::fs::write(at("rules").join(format!("{name}.ts")), code)?;
        }
        for (name, code, exports) in lenders {
            std::fs::write(at("everyone").join(format!("{name}.ts")), code)?;
            std::fs::write(at("rules").join(format!("{name}.ts")), stands_for(name, &exports))?;
        }
        let mut command = Command::new(&self.program);
        command.args(["--project", "tsconfig.json", "--pretty", "false"]).current_dir(folder.path());
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // No window flashes up.
        let done = tokio::time::timeout(PATIENCE, command.output()).await.map_err(|_| CheckError::Slow)??;
        let said = String::from_utf8_lossy(&done.stdout);
        let found = problems(&said);
        // What is wrong in one for everyone is said where somebody changes that.
        if found.is_empty() && !done.status.success() && !said.contains("everyone/") {
            return Err(CheckError::Unclear(format!("{said}{}", String::from_utf8_lossy(&done.stderr))));
        }
        Ok(found)
    }
}

/// `rules/evening.ts(3,7): error TS2322: Type 'number' is not assignable to type 'Temperature'.`, with more about it in
/// lines that begin with a space.
fn problems(said: &str) -> Vec<(String, Problem)> {
    let mut found: Vec<(String, Problem)> = Vec::new();
    for line in said.lines() {
        if line.starts_with(' ') {
            if let Some((_, problem)) = found.last_mut() {
                problem.words.push('\n');
                problem.words.push_str(line);
            }
            continue;
        }
        let read = || {
            let (place, words) = line.split_once("): error ")?;
            let (file, place) = place.rsplit_once('(')?;
            let (line, column) = place.split_once(',')?;
            let name = file.strip_prefix("rules/")?.strip_suffix(".ts")?;
            let (_, words) = words.split_once(": ")?;
            Some((
                name.to_owned(),
                Problem { line: line.parse().ok()?, column: column.parse().ok()?, words: words.to_owned() },
            ))
        };
        found.extend(read());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_compiler_says_is_understood() {
        let said = "rules/a.ts(3,7): error TS2322: Type 'number' is not assignable.\n  Because: it is one.\nrules/b.ts(1,1): error TS1005: ';' expected.\n";
        let found = problems(said);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].0.as_str(), found[0].1.line, found[0].1.column), ("a", 3, 7));
        assert_eq!(found[0].1.words, "Type 'number' is not assignable.\n  Because: it is one.");
    }

    /// As the engine does it, see `packages/home/src/others.ts`.
    #[tokio::test]
    async fn only_devices_and_values_of_a_file_for_everyone_get_across() {
        let Some(checker) = checker() else { return };
        let house = "import { celsius, computed, event, Mode, observable, percent, RoomThermostat, Switch, type DimmableLight } from \"home\";\n\
                     import { sofaLamp, heater, bathroom } from \"devices\"; import { bedroom } from \"rooms\";\nimport { more } from \"./more\";\n\
                     export interface Guest { name: string }\n\
                     export const mode = new Mode(\"House\", [\"Normal\", \"Vacation\"]);\n\
                     export const isAway = computed(() => mode() === \"Vacation\");\n\
                     export const warm = observable(celsius(21));\nexport const guests = observable<Guest[]>([]);\n\
                     export const heating = new RoomThermostat(bedroom, { sensors: [bathroom], heatWith: [heater], target: celsius(20) });\n\
                     export const sofa: DimmableLight = sofaLamp;\n\
                     class Siren extends Switch { isOn = observable(false); times = 3; }\nexport const siren = new Siren(\"Siren\");\n\
                     export function help() { return more; }\nexport const level = percent(40);\nexport const arrived = event();";
        let good = "import { celsius, keep, percent, whenever, Thermostat, type Temperature } from \"home\";\n\
                    import { guests, heating, isAway, mode, siren, sofa, warm, type Guest } from \"./house\";\n\
                    whenever(isAway.becameTrue, () => heating.targetTemperature.set(celsius(16)));\n\
                    keep(siren.isOn, () => mode() === \"Vacation\" && sofa.isOn() && sofa.level() > percent(10));\n\
                    whenever(mode.changed, (now: \"Normal\" | \"Vacation\") => mode.set(now));\n\
                    const first: Guest | undefined = guests()[0]; const names: readonly string[] = mode.modes;\n\
                    const there: Thermostat = heating; const at: Temperature = warm(); warm.set(celsius(19));\n\
                    console.log(first?.name, names, there.name, at);";
        let bad = "import { arrived, help, isAway, level, mode, siren } from \"./house\";\n\
                   help();\nmode.set(\"Party\");\nsiren.times;\nisAway.set(true);\nlevel.valueOf().toFixed();\narrived.fire();";
        let names = ["mode", "isAway", "warm", "guests", "heating", "sofa", "siren", "help", "level", "arrived"];
        let more = "export const more = 1;\nconst wrong: string = 1;";
        let rules = Rules {
            files: vec![("good", good), ("bad", bad)],
            lenders: vec![("house", house, names.map(Into::into).into()), ("more", more, vec!["more".into()])],
        };
        let rooms = "export declare const bedroom: import(\"home\").Room;".into();
        let here = OfHome { devices: DEVICES.into(), rooms, floors: "export {};".into() };
        let found = checker.check(rules, &here).await.unwrap();
        assert!(found.iter().all(|(file, _)| file == "bad"), "{found:#?}");
        let lines: Vec<u32> = found.iter().map(|(_, problem)| problem.line).collect();
        assert_eq!(lines, [2, 3, 4, 5, 6, 7], "{found:#?}");
        assert!(found[0].1.words.contains("OnlyItsDevicesAndValuesCanBeUsedHere"), "{found:#?}");
    }

    /// The one that `npm install` in `packages/home` gets, if somebody did that here.
    fn checker() -> Option<Checker> {
        let all = concat!(env!("CARGO_MANIFEST_DIR"), "/../../packages/home/node_modules/@typescript");
        let name = format!("tsc{}", std::env::consts::EXE_SUFFIX);
        let mut found = std::fs::read_dir(all).ok()?.flatten().map(|one| one.path().join("lib").join(&name));
        found.find(|program| program.is_file()).map(Checker::new)
    }

    const DEVICES: &str = "import { DimmableLight, MotionSensor, Plug, TemperatureSensor } from \"home\";\n\
                           export declare const sofaLamp: DimmableLight;\nexport declare const hallMotion: MotionSensor;\n\
                           export declare const heater: Plug;\nexport declare const bathroom: TemperatureSensor;\n";

    #[tokio::test]
    async fn mistakes_that_people_and_ais_make_are_found() {
        let Some(checker) = checker() else { return };
        let good = "import { keep, sun, celsius, Thermostat, observable, percent, whenever, delayAsync } from \"home\";\n\
                    import { sofaLamp, hallMotion, heater, bathroom } from \"devices\"; import { bedroom } from \"rooms\";\n\
                    export const warm = observable(celsius(21), { label: \"Warm enough\" });\n\
                    keep(sofaLamp.isOn, () => hallMotion.hasMotion() && sun.isDown());\n\
                    keep(heater.isOn, () => bathroom.temperature() < warm());\n\
                    whenever(hallMotion.hasMotion, async () => {\n  sofaLamp.level.set(percent(40));\n  await delayAsync(\"5 min\");\n  await sofaLamp.turnOffAsync();\n}, { label: \"Someone is in the hall\" });\n\
                    console.log(\"ready\", Thermostat.name, bedroom.devices.of(Thermostat).length, heater.room === bedroom);";
        let bad = "import { keep } from \"home\";\nimport { sofaLap, heater, bathroom } from \"devices\";\nimport { warm } from \"./good\";\n\
                   keep(heater.isOn, () => bathroom.temperature() < 21);\nkeep(heater.isOn, 1);\nheater.turnOnn();\nwarm.set(21);\nwindow.alert(1);\nimport { upstairs } from \"floors\";";
        let here = OfHome {
            devices: DEVICES.into(),
            rooms: "export declare const bedroom: import(\"home\").Room;".into(),
            floors: "export {};".into(),
        };
        let found = checker.check([("good", good), ("bad", bad)], &here).await.unwrap();
        assert!(found.iter().all(|(file, _)| file == "bad"), "{found:#?}");
        for (line, words) in
            [(2, "sofaLap"), (4, "<"), (5, "number"), (6, "turnOnn"), (7, "21"), (8, "window"), (9, "upstairs")]
        {
            assert!(
                found.iter().any(|(_, problem)| problem.line == line && problem.words.contains(words)),
                "{line} {words}"
            );
        }
    }
}
