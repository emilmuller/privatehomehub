//! Opens the app on a computer where somebody uses each new version before it is published.
//!
//! Each of these versions has a folder of its own, so a shortcut to one soon leads to an old one. This program stays in
//! its place, and `current.json` next to it says what to open. Shortcuts, pins and Windows itself all start this one, see
//! `hub_ui::program`. If the home runs on the same computer and does not answer, it starts that as well. It keeps the
//! smart home running next to it, just as the keeper of an installed hub does.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs::{self, File},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use hub_keeper::Beside;
use serde::Deserialize;

const NAME: &str = "Private Home Hub";
/// Puts it in the Start menu, in the place of whatever is there under this name.
const ENTER: &str = "--enter-start-menu";
/// Only starts the home, if it does not run.
const HOME: &str = "--home";
/// Stays there and keeps the smart home running. This program starts itself with it.
const SMART_HOME: &str = "--smart-home";
/// Whoever keeps the smart home running has locked this file.
const KEEPING: &str = "smart-home.lock";
const CURRENT: &str = "current.json";
/// This file is next to `current.json` while a new version is put in place and the home is copied, so that nobody starts
/// the old one in the middle of it. The smart home ends by itself for as long.
const CHANGES: &str = "changes";
/// Nothing takes that long, so then somebody has forgotten the file.
const CHANGES_WITHIN: Duration = Duration::from_secs(15 * 60);
/// How often to look whether something changes.
const LOOK: Duration = Duration::from_millis(500);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Current {
    app: Program,
    home: Option<Home>,
    /// It has a log of its own, in the folder with its data. What is in `log` here is why it was started again.
    smart_home: Option<Program>,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    program: PathBuf,
    #[serde(default)]
    arguments: Vec<String>,
    /// What stands in its environment.
    #[serde(default)]
    environment: BTreeMap<String, String>,
    /// Where it writes what it says.
    log: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
struct Home {
    address: SocketAddr,
    #[serde(flatten)]
    program: Program,
}

fn main() {
    if let Err(error) = open(env::args_os().skip(1).collect()) {
        hub_setup::tell(NAME, &format!("Couldn't open {NAME}.\n\n{error:#}"));
        std::process::exit(1);
    }
}

fn open(asked: Vec<OsString>) -> Result<()> {
    let this = env::current_exe()?;
    if asked.first().is_some_and(|first| first == ENTER) {
        #[cfg(windows)]
        hub_setup::enter_start_menu(&this, "PrivateHomeHub.Test")?;
        return Ok(());
    }
    if asked.first().is_some_and(|first| first == SMART_HOME) {
        tracing_subscriber::fmt().with_writer(std::io::stderr).with_ansi(false).init();
        // Nobody waits for it, so a window would only surprise.
        if let Err(error) = keep_smart_home(this.parent().context("This program isn't in a folder")?, || true) {
            tracing::error!("Can't keep the smart home running: {error:#}");
        }
        return Ok(());
    }
    if changes(&this.with_file_name(CHANGES)) {
        bail!("A new version is being installed. Try again in a few minutes.");
    }
    let current = read(&this.with_file_name(CURRENT))?;
    if let Some(home) = &current.home
        && TcpStream::connect_timeout(&home.address, Duration::from_millis(500)).is_err()
    {
        start(&home.program, &[], &[])?;
    }
    if let Some(Program { log, .. }) = current.smart_home {
        // It ends at once if there is one already.
        let (arguments, environment) = (vec![SMART_HOME.to_owned()], BTreeMap::new());
        start(&Program { program: this.clone(), arguments, environment, log }, &[], &[])?;
    }
    if asked.first().is_some_and(|first| first == HOME) {
        return Ok(());
    }
    let app = start(&current.app, &asked, &[("HOMEHUB_OPENED_BY", this.as_os_str().to_owned())])?;
    let_come_to_front(&app);
    Ok(())
}

/// Runs the smart home that `current.json` in this folder names, and starts it again whenever it ends. It ends while
/// somebody puts a new version in place, and the new one starts after that.
fn keep_smart_home(folder: &Path, goes_on: impl Fn() -> bool) -> Result<()> {
    let keeping = File::options().write(true).create(true).truncate(false).open(folder.join(KEEPING))?;
    if keeping.try_lock().is_err() {
        return Ok(());
    }
    hub_keeper::no_messages_from_windows();
    let (file, changing) = (folder.join(CURRENT), folder.join(CHANGES));
    let mut runs: Option<(Program, Beside)> = None;
    while goes_on() {
        if changes(&changing) {
            runs = None;
        } else if let Ok(current) = read(&file) {
            // Otherwise somebody is writing it just now.
            if runs.as_ref().map(|(program, _)| program) != current.smart_home.as_ref() {
                // Only one at a time can have the antenna.
                drop(runs.take());
                runs = current.smart_home.map(|wanted| {
                    let (program, arguments, environment) =
                        (wanted.program.clone(), wanted.arguments.clone(), wanted.environment.clone());
                    let beside = Beside::keep(program, arguments, environment);
                    (wanted, beside)
                });
            }
        }
        thread::sleep(LOOK);
    }
    Ok(())
}

fn changes(file: &Path) -> bool {
    let since = fs::metadata(file).and_then(|file| file.modified()).ok().and_then(|since| since.elapsed().ok());
    since.is_some_and(|since| since < CHANGES_WITHIN)
}

fn read(file: &Path) -> Result<Current> {
    let words = fs::read(file).with_context(|| format!("Can't read {}", file.display()))?;
    serde_json::from_slice(&words).with_context(|| format!("{} isn't valid", file.display()))
}

fn start(what: &Program, more: &[OsString], environment: &[(&str, OsString)]) -> Result<Child> {
    let mut command = Command::new(&what.program);
    command.args(&what.arguments).args(more).envs(&what.environment).envs(environment.iter().cloned());
    command.stdin(Stdio::null());
    match &what.log {
        Some(log) => {
            let log = File::options().create(true).append(true).open(log)?;
            command.stdout(log.try_clone()?).stderr(log)
        }
        None => command.stdout(Stdio::null()).stderr(Stdio::null()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A home that is still being worked on is a program for the console.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn().with_context(|| format!("Can't start {}", what.program.display()))
}

/// Windows only lets the program that somebody has opened put a window in front of all others, and that is this one.
fn let_come_to_front(#[cfg_attr(not(windows), expect(unused_variables))] app: &Child) {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
        // SAFETY: takes a number only. If Windows refuses, the window opens behind the others.
        #[allow(unsafe_code)]
        let _ = unsafe { AllowSetForegroundWindow(app.id()) };
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        os::unix::fs::PermissionsExt,
        sync::atomic::{AtomicBool, Ordering::Relaxed},
        time::Instant,
    };

    use super::*;

    #[test]
    fn it_reads_what_to_open() {
        let file = env::temp_dir().join(format!("homehub-current-{}.json", std::process::id()));
        let words = r#"{ "app": { "program": "/app", "environment": { "A": "b" } },
            "home": { "address": "127.0.0.1:7444", "program": "/home", "arguments": ["--friends"], "log": "/log" } }"#;
        fs::write(&file, words).unwrap();
        let current = read(&file).unwrap();
        assert_eq!(current.app.environment["A"], "b");
        let home = current.home.unwrap();
        assert_eq!((home.address.port(), &home.program.arguments[..]), (7444, &["--friends".to_owned()][..]));
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn the_smart_home_makes_room_for_a_new_version() {
        let folder = env::temp_dir().join(format!("homehub-current-{}-smart-home", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (said, is_over) = (folder.join("said"), AtomicBool::new(false));
        let begin = Instant::now();
        // Like the real one, it ends when nobody holds its input any more.
        let write = |version: &str| {
            let program = folder.join(version);
            let words = format!("#!/bin/sh\necho \"{version} $* $A\" >> {0}\ncat\necho end >> {0}\n", said.display());
            fs::write(&program, words).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
            let current = serde_json::json!({ "app": { "program": "/app" },
                "smart_home": { "program": program, "arguments": ["--data=/data"], "environment": { "A": version } } });
            fs::write(folder.join(CURRENT), current.to_string()).unwrap();
        };
        let says = |words: &str| {
            let begin = Instant::now();
            while fs::read_to_string(&said).unwrap_or_default() != words {
                assert!(begin.elapsed() < Duration::from_secs(20), "{:?}", fs::read_to_string(&said));
                thread::sleep(Duration::from_millis(20));
            }
        };
        write("old");
        // Not for ever, or a failure would never be seen.
        let goes_on = || !is_over.load(Relaxed) && begin.elapsed() < Duration::from_secs(60);
        thread::scope(|scope| {
            scope.spawn(|| keep_smart_home(&folder, goes_on).unwrap());
            says("old --kept --data=/data old\n");
            // There is one already.
            keep_smart_home(&folder, || panic!("a second one")).unwrap();
            fs::write(folder.join(CHANGES), "").unwrap();
            says("old --kept --data=/data old\nend\n");
            write("new");
            fs::remove_file(folder.join(CHANGES)).unwrap();
            says("old --kept --data=/data old\nend\nnew --kept --data=/data new\n");
            is_over.store(true, Relaxed);
        });
        says("old --kept --data=/data old\nend\nnew --kept --data=/data new\nend\n");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_program_gets_its_words_and_its_surroundings() {
        let out = env::temp_dir().join(format!("homehub-current-{}.log", std::process::id()));
        let what = Program {
            program: "/bin/sh".into(),
            arguments: vec!["-c".into(), "echo $A $B $1".into(), "sh".into()],
            environment: BTreeMap::from([("A".into(), "a".into())]),
            log: Some(out.clone()),
        };
        assert!(start(&what, &["c".into()], &[("B", "b".into())]).unwrap().wait().unwrap().success());
        assert_eq!(fs::read_to_string(&out).unwrap(), "a b c\n");
        fs::remove_file(out).unwrap();
    }
}
