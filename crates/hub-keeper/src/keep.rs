use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use crate::{KEEPER, SERVER, Update, file_name, files::remove, no_messages_from_windows, why_not_started};

/// Tells the hub that somebody keeps it running. It then writes its log into files, stops when the keeper is gone, and
/// can ask for an update.
pub const KEPT: &str = "--kept";

/// What the hub ends with when a new version is ready.
pub const UPDATE: i32 = 86;

/// A hub with many photos on a slow device takes a while to change its databases.
const PATIENCE: Duration = Duration::from_secs(45 * 60);

/// How long to wait before starting a hub again that has ended by itself. Longer every time, until it has run for a
/// while.
const FIRST_BREAK: Duration = Duration::from_secs(2);
const LONGEST_BREAK: Duration = Duration::from_secs(5 * 60);
const RAN_WELL: Duration = Duration::from_secs(15 * 60);

/// So many times in a row a new version may end before the old programs come back.
const TOO_OFTEN: u32 = 5;

/// How it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// Somebody wants the hub to stop.
    Stop,
    /// There is a newer keeper on the disk, and it goes on from here.
    Follow,
    /// Another keeper is here already.
    Nothing,
}

/// Lets the system stop the hub through the program that keeps it running.
#[derive(Debug, Clone, Default)]
pub struct Quit(Arc<Mutex<Quitting>>);

#[derive(Debug, Default)]
struct Quitting {
    is_asked: bool,
    /// The input of the hub that runs. The hub hears that this program is gone when it closes, so somebody has to hold on
    /// to it until then.
    hub: Option<ChildStdin>,
}

impl Quit {
    /// The hub stops, and [`keep`] returns after that.
    pub fn ask(&self) {
        let mut quitting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        quitting.is_asked = true;
        quitting.hub = None;
    }

    fn is_asked(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).is_asked
    }

    fn hold(&self, hub: Option<ChildStdin>) {
        let mut quitting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        quitting.hub = hub.filter(|_| !quitting.is_asked);
    }
}

/// Runs the hub from this folder until somebody stops it. Starts it again when it ends by itself, and takes care of
/// updates.
pub fn keep(programs: &Path, arguments: &[String], quit: &Quit) -> io::Result<Asked> {
    keep_with(programs, arguments, quit, FIRST_BREAK)
}

fn keep_with(programs: &Path, arguments: &[String], quit: &Quit, first_break: Duration) -> io::Result<Asked> {
    let update = Update::of(programs, "hub");
    fs::create_dir_all(update.folder())?;
    // For as long as this runs. The system lets go of it whatever happens.
    let lock = fs::File::create(lock_file(&update))?;
    if lock.try_lock().is_err() {
        return Ok(Asked::Nothing);
    }
    let stop = stop_file(&update);
    remove(&stop)?;
    update.sort_out()?;
    no_messages_from_windows();

    let keeper = file_name(KEEPER);
    let (mut crashes, mut is_followed) = (0, false);
    loop {
        if is_asked(&stop, quit) {
            return Ok(Asked::Stop);
        }
        let is_new = update.begin(Some(&keeper)).unwrap_or_else(|error| {
            tracing::error!(%error, "the new version could not be put in place");
            put_back(&update, "Couldn't install the program files");
            false
        });
        // A copy of much data takes a while. What was begun is taken back at the next start.
        if is_asked(&stop, quit) {
            return Ok(Asked::Stop);
        }
        let since = Instant::now();
        let ended = match start(programs, arguments) {
            Ok((mut hub, input)) => {
                quit.hold(input);
                let proven = if is_new { update.watch(&mut hub, PATIENCE) } else { Ok(()) };
                match proven {
                    Err(reason) => {
                        tracing::error!("{reason}. The old version comes back.");
                        put_back(&update, &reason);
                        continue;
                    }
                    Ok(()) if is_new => {
                        tracing::info!("The new version works");
                        crashes = 0;
                        // Not now, because the hub runs already and belongs to this one.
                        is_followed = follows(&update, &keeper);
                    }
                    Ok(()) => {}
                }
                let status = hub.wait()?;
                match status.code() {
                    Some(0) => return Ok(Asked::Stop),
                    Some(UPDATE) if is_followed => return Ok(Asked::Follow),
                    Some(UPDATE) => {
                        crashes = 0;
                        continue;
                    }
                    _ => format!("The hub ended: {status}"),
                }
            }
            Err(error) if is_new => {
                put_back(&update, &why_not_started(&error));
                continue;
            }
            Err(error) => format!("Couldn't start the hub: {error}"),
        };
        crashes = if since.elapsed() > RAN_WELL { 1 } else { crashes + 1 };
        tracing::error!("{ended}");
        if crashes >= TOO_OFTEN && update.can_go_back_alone() {
            tracing::error!("The old version comes back, because the new one keeps ending");
            put_back(&update, "The new version kept crashing");
            (crashes, is_followed) = (0, false);
            continue;
        }
        let pause = (first_break * 2u32.saturating_pow(crashes - 1)).min(LONGEST_BREAK);
        if wait_or_stop(&stop, quit, pause) {
            return Ok(Asked::Stop);
        }
    }
}

/// Puts the keeper of the new version in the place of this one, if it runs at all.
fn follows(update: &Update, keeper: &str) -> bool {
    let new = update.new_programs().join(keeper);
    if !new.exists() {
        return false;
    }
    let runs = Command::new(&new).arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).status();
    let replaced = match runs {
        Ok(status) if status.success() => update.replace_keeper(keeper),
        Ok(status) => Err(io::Error::other(status.to_string())),
        Err(error) => Err(error),
    };
    replaced.unwrap_or_else(|error| {
        tracing::warn!(%error, "the program that keeps the hub running stays as it was");
        false
    })
}

fn put_back(update: &Update, reason: &str) {
    if let Err(error) = update.give_up(reason) {
        tracing::error!(%error, "the old version could not be put back");
    }
}

/// True if somebody wants to stop meanwhile.
fn wait_or_stop(stop: &Path, quit: &Quit, pause: Duration) -> bool {
    let since = Instant::now();
    while since.elapsed() < pause {
        if is_asked(stop, quit) {
            return true;
        }
        thread::sleep(Duration::from_millis(200).min(pause));
    }
    false
}

fn is_asked(stop: &Path, quit: &Quit) -> bool {
    quit.is_asked() || stop.exists() && remove(stop).is_ok()
}

/// Whoever starts the hub has to hold on to its input, because waiting for a program closes it as well.
fn start(programs: &Path, arguments: &[String]) -> io::Result<(Child, Option<ChildStdin>)> {
    let mut command = Command::new(programs.join(file_name(SERVER)));
    command.arg(KEPT).args(arguments).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut hub = command.spawn()?;
    let input = hub.stdin.take();
    Ok((hub, input))
}

fn lock_file(update: &Update) -> PathBuf {
    update.folder().join("keeping")
}

fn stop_file(update: &Update) -> PathBuf {
    update.folder().join("stop")
}

/// Asks the keeper in this folder not to start the hub again. Whoever wants the hub to stop asks this first, then the
/// hub, and then waits with [`wait_until_gone`]. False if there is no keeper.
pub fn ask_to_stop(programs: &Path) -> io::Result<bool> {
    let update = Update::of(programs, "hub");
    if !holds(&update) {
        return Ok(false);
    }
    fs::write(stop_file(&update), "")?;
    Ok(true)
}

/// Waits until the keeper has done what [`ask_to_stop`] asked for.
pub fn wait_until_gone(programs: &Path) -> io::Result<()> {
    let update = Update::of(programs, "hub");
    for _ in 0..300 {
        if !holds(&update) {
            return remove(&stop_file(&update));
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "the program that keeps the hub running does not stop"))
}

/// Whether somebody keeps the hub in this folder running.
pub fn is_kept(programs: &Path) -> bool {
    holds(&Update::of(programs, "hub"))
}

fn holds(update: &Update) -> bool {
    fs::File::options().write(true).open(lock_file(update)).is_ok_and(|lock| lock.try_lock().is_err())
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::Step;

    /// Programs made of a few lines, which say in `log` what they do.
    struct Programs(tempfile::TempDir);

    impl Programs {
        fn new(server: &str) -> Self {
            let this = Self(tempfile::tempdir().unwrap());
            this.write(SERVER, server);
            this.write(KEEPER, "echo old keeper");
            this
        }

        fn write(&self, name: &str, script: &str) {
            let path = self.0.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let here = self.0.path().display();
            fs::write(&path, format!("#!/bin/sh\ncd {here}\n{script}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn new_version(&self, server: &str) -> Update {
            self.write(&format!("update-hub/new/{SERVER}"), server);
            self.write(&format!("update-hub/new/{KEEPER}"), "echo new keeper");
            let update = Update::of(self.0.path(), "hub");
            update.is_ready("1.0.0", "2.0.0", &self.data(), Some(&["files"])).unwrap();
            update
        }

        fn data(&self) -> PathBuf {
            self.0.path().join("data")
        }

        fn keep(&self) -> Asked {
            keep_with(self.0.path(), &["--data=x".into()], &Quit::default(), Duration::from_millis(1)).unwrap()
        }

        fn log(&self) -> String {
            fs::read_to_string(self.0.path().join("log")).unwrap_or_default()
        }

        fn keeper(&self) -> String {
            fs::read_to_string(self.0.path().join(KEEPER)).unwrap()
        }
    }

    const PROVE: &str =
        r#"sed -i 's/"trying"/"proven"/; s/"same_data": false/"same_data": true/' update-hub/state.json"#;

    #[test]
    fn a_hub_that_falls_over_is_started_again() {
        let programs = Programs::new("echo $* >> log; [ $(wc -l < log) -ge 3 ] && exit 0; exit 1");
        assert_eq!(programs.keep(), Asked::Stop);
        assert_eq!(programs.log(), "--kept --data=x\n".repeat(3));
    }

    #[test]
    fn the_hub_hears_that_somebody_keeps_it_running() {
        // `cat` ends when its input does.
        let programs = Programs::new("timeout 0.3 cat && echo nobody >> log; exit 0");
        assert_eq!(programs.keep(), Asked::Stop);
        assert_eq!(programs.log(), "");
    }

    #[test]
    fn a_new_version_takes_over() {
        let programs = Programs::new("echo old >> log; exit 0");
        // The next update is what makes the keeper look at its own new version.
        let update = programs.new_version(&format!("echo new >> log; {PROVE}; sleep 0.3; exit {UPDATE}"));
        assert_eq!(programs.keep(), Asked::Follow);
        assert_eq!(programs.log(), "new\n");
        assert!(programs.keeper().contains("new keeper"));
        assert_eq!(update.state().unwrap().step, Step::Proven);
    }

    #[test]
    fn the_data_is_copied_before_the_new_version_comes() {
        let programs = Programs::new("echo old >> log; exit 0");
        let copied = "ls data/before-update/copy >> log; cat data/before-update/copy/letters >> log";
        let update =
            programs.new_version(&format!("{copied}; echo changed > data/letters; {PROVE}; sleep 0.3; exit 0"));
        fs::create_dir_all(programs.data().join("files")).unwrap();
        fs::write(programs.data().join("letters"), "from before\n").unwrap();
        assert_eq!(programs.keep(), Asked::Stop);
        assert_eq!(programs.log(), "letters\nfrom before\n");
        assert_eq!(update.state().unwrap().step, Step::Proven);
    }

    #[test]
    fn without_a_copy_nothing_changes() {
        let programs = Programs::new("echo old >> log; exit 0");
        let update = programs.new_version("echo new >> log; exit 0");
        // Not a folder, so nobody can say what is in it.
        fs::write(programs.data(), "").unwrap();
        assert_eq!(programs.keep(), Asked::Stop);
        assert_eq!(programs.log(), "old\n");
        let state = update.state().unwrap();
        assert!(state.step == Step::Over && state.interrupted, "this version may still come another time");
        assert!(state.reason.unwrap().contains("back up"));
        assert!(update.new_programs().join(SERVER).exists());
    }

    #[test]
    fn a_new_version_that_falls_over_goes_away() {
        let programs = Programs::new("echo old >> log; exit 0");
        let update = programs.new_version("echo new >> log; exit 3");
        assert_eq!(programs.keep(), Asked::Stop);
        assert_eq!(programs.log(), "new\nold\n");
        assert!(programs.keeper().contains("old keeper"));
        let state = update.state().unwrap();
        assert_eq!(state.step, Step::GoneBack);
        assert!(state.reason.unwrap().contains('3'));
    }

    #[test]
    fn a_new_version_that_is_no_program_goes_away() {
        let programs = Programs::new("echo old >> log; exit 0");
        let update = programs.new_version("");
        fs::write(update.new_programs().join(SERVER), [0, 1, 2]).unwrap();
        assert_eq!(programs.keep(), Asked::Stop);
        assert_eq!(programs.log(), "old\n");
        let reason = update.state().unwrap().reason.unwrap();
        assert_eq!(reason, "The new version isn't compatible with this computer");
    }

    #[test]
    fn a_new_version_that_keeps_falling_over_later_goes_away_alone() {
        let programs = Programs::new("echo old >> log; exit 0");
        let update = programs.new_version(&format!("echo new >> log; {PROVE}; sleep 0.3; exit 1"));
        assert_eq!(programs.keep(), Asked::Stop);
        assert_eq!(programs.log(), format!("{}old\n", "new\n".repeat(TOO_OFTEN as usize)));
        assert_eq!(update.state().unwrap().step, Step::ProgramsBack);
    }

    #[test]
    fn the_system_stops_the_hub_through_it() {
        // `cat` ends when its input does.
        let programs = Programs::new("echo begun >> log; cat; sleep 0.1; echo ended >> log; exit 0");
        let quit = Quit::default();
        thread::scope(|scope| {
            let kept = scope.spawn(|| keep_with(programs.0.path(), &[], &quit, Duration::from_secs(60)).unwrap());
            while programs.log().is_empty() {
                thread::sleep(Duration::from_millis(20));
            }
            quit.ask();
            assert_eq!(kept.join().unwrap(), Asked::Stop);
        });
        assert_eq!(programs.log(), "begun\nended\n");
    }

    #[test]
    fn there_is_only_one_and_it_can_be_stopped_while_it_waits() {
        let programs = Programs::new("echo old >> log; exit 1");
        thread::scope(|scope| {
            let first =
                scope.spawn(|| keep_with(programs.0.path(), &[], &Quit::default(), Duration::from_secs(60)).unwrap());
            while programs.log().is_empty() {
                thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(programs.keep(), Asked::Nothing);
            assert!(ask_to_stop(programs.0.path()).unwrap());
            wait_until_gone(programs.0.path()).unwrap();
            assert_eq!(first.join().unwrap(), Asked::Stop);
            assert!(!ask_to_stop(programs.0.path()).unwrap());
        });
    }
}
