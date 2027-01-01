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

/// The compiler of TypeScript, see `typescript` in `hub-libraries`.
#[derive(Debug, Clone)]
pub struct Checker {
    program: PathBuf,
}

impl Checker {
    pub fn new(program: PathBuf) -> Self {
        Self { program }
    }

    /// Checks rules, each with its name, together with what they know about this home. Says what is wrong in which one.
    pub async fn check<'a>(
        &self,
        files: impl IntoIterator<Item = (&'a str, &'a str)>,
        home: &OfHome,
    ) -> Result<Vec<(String, Problem)>, CheckError> {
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
        for (name, code) in files {
            std::fs::write(at("rules").join(format!("{name}.ts")), code)?;
        }
        let mut command = Command::new(&self.program);
        command.args(["--project", "tsconfig.json", "--pretty", "false"]).current_dir(folder.path());
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // No window flashes up.
        let done = tokio::time::timeout(PATIENCE, command.output()).await.map_err(|_| CheckError::Slow)??;
        let said = String::from_utf8_lossy(&done.stdout);
        let found = problems(&said);
        if found.is_empty() && !done.status.success() {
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
