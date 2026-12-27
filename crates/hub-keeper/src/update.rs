use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Child,
    thread,
    time::{Duration, Instant},
};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{
    Aside,
    files::{names, remove, rename, write},
};

/// What the programs of one part, such as the hub, are going through. The files are next to the programs, in a folder
/// of their own.
#[derive(Debug, Clone)]
pub struct Update {
    programs: PathBuf,
    folder: PathBuf,
}

/// Programs of two versions read this. So nothing may ever go away here, and what is new needs a default.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub step: Step,
    pub from: String,
    pub to: String,
    pub at: Timestamp,
    /// Whose data the new version opens.
    #[serde(default)]
    pub data: PathBuf,
    /// Nothing if the new version leaves the data as it is. Otherwise it is copied first, except for this, see
    /// [`Aside`].
    #[serde(default)]
    pub left_out: Option<Vec<String>>,
    /// Why it did not work.
    #[serde(default)]
    pub reason: Option<String>,
    /// Something came in between, such as a power cut. That says nothing about the new version.
    #[serde(default)]
    pub interrupted: bool,
    /// The new version has left the data as it was, so the old one can go on with it.
    #[serde(default)]
    pub same_data: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// The new programs are there, and the old version has stopped for them.
    Ready,
    /// The new version is looking whether everything works. Nobody else uses it yet.
    Trying,
    /// It works. From now on people use it.
    Proven,
    /// It did not work. The old programs are back, and the old version has to bring back its data.
    GoneBack,
    /// The same, when the data was not touched or people have changed it since. It stays as it is.
    ProgramsBack,
    /// Everything is as it was before.
    Over,
}

impl Update {
    /// `part` is a name for the programs that are replaced together.
    pub fn of(programs: &Path, part: &str) -> Self {
        Self { programs: programs.to_owned(), folder: programs.join(format!("update-{part}")) }
    }

    pub fn programs(&self) -> &Path {
        &self.programs
    }

    /// Everything that belongs to updates of this part.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Where the programs of the new version go.
    pub fn new_programs(&self) -> PathBuf {
        self.folder.join("new")
    }

    fn old_programs(&self) -> PathBuf {
        self.folder.join("old")
    }

    fn file(&self) -> PathBuf {
        self.folder.join("state.json")
    }

    pub fn state(&self) -> Option<State> {
        let text = fs::read(self.file()).ok()?;
        serde_json::from_slice(&text).inspect_err(|error| tracing::error!(%error, "an update left something odd")).ok()
    }

    pub fn set(&self, state: &State) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        write(&self.file(), &serde_json::to_vec_pretty(state)?)
    }

    /// A new version waits, but somebody started the old one again. Nobody may touch its data from now on.
    pub fn call_off(&self) -> io::Result<()> {
        if self.is_at(Step::Ready).is_some() { remove(&self.file()) } else { Ok(()) }
    }

    /// Everything is as it was before the update that did not work.
    pub fn is_over(&self) -> io::Result<()> {
        match self.state() {
            Some(state) => self.set(&State { step: Step::Over, ..state }),
            None => Ok(()),
        }
    }

    /// Somebody replaces the programs by hand, so those from before the last update never come back. If that update was
    /// interrupted, the hub still brings back its data.
    pub fn forget(&self) -> io::Result<()> {
        self.sort_out()?;
        if self.is_at(Step::GoneBack).is_none() {
            remove(&self.file())?;
        }
        remove(&self.old_programs())
    }

    fn is_at(&self, step: Step) -> Option<State> {
        self.state().filter(|state| state.step == step)
    }

    /// Whether this folder can be changed at all. It cannot if the programs came with the system.
    pub fn is_possible(&self) -> bool {
        let probe = self.folder.join("probe");
        fs::create_dir_all(&self.folder).and_then(|()| fs::write(&probe, "")).and_then(|()| remove(&probe)).is_ok()
    }

    /// The new programs are in [`Self::new_programs`], and the old version is about to end. If the new one changes the
    /// data, [`Self::begin`] copies all of it except for what is `left_out`.
    pub fn is_ready(&self, from: &str, to: &str, data: &Path, left_out: Option<&[&str]>) -> io::Result<()> {
        self.set(&State {
            step: Step::Ready,
            from: from.into(),
            to: to.into(),
            at: Timestamp::now(),
            data: data.into(),
            left_out: left_out.map(|paths| paths.iter().map(|&path| path.into()).collect()),
            reason: None,
            interrupted: false,
            same_data: false,
        })
    }

    /// Copies the data and puts the new programs in place, if there are any that wait for it. The old version has to be
    /// gone, because a system may refuse to copy what a program still holds open. `keeper` watches over this and has to
    /// stay for now.
    ///
    /// Without a copy there is no way back. So then nothing changes, and the old version goes on.
    pub fn begin(&self, keeper: Option<&str>) -> io::Result<bool> {
        let Some(state) = self.is_at(Step::Ready) else { return Ok(false) };
        if let Some(left_out) = &state.left_out
            && let Err(error) = Aside::new(&state.data, left_out).make()
        {
            tracing::error!(%error, "there is no copy of the data, so everything stays as it is");
            let reason = Some(format!("Couldn't back up the data: {error}"));
            self.set(&State { step: Step::Over, at: Timestamp::now(), reason, interrupted: true, ..state })?;
            return Ok(false);
        }
        self.clear_old()?;
        self.set(&State { step: Step::Trying, at: Timestamp::now(), ..state })?;
        for name in names(&self.new_programs())? {
            if keeper.is_none_or(|keeper| name != keeper) {
                self.put_in(Path::new(&name))?;
            }
        }
        Ok(true)
    }

    /// After a computer went off in the middle of an update, whatever was tried is taken back.
    pub fn sort_out(&self) -> io::Result<()> {
        if self.is_at(Step::Trying).is_some() {
            self.go_back("The computer shut down during the update", true)?;
        }
        Ok(())
    }

    /// Whether this version, with this data, has to show first that it works.
    pub fn is_on_trial(&self, version: &str, data: &Path) -> bool {
        self.is_at(Step::Trying).is_some_and(|state| state.to == version && state.data == data)
    }

    /// The new version says that it works. It lets nobody in before this, and nothing brings old data back after.
    pub fn is_proven(&self, same_data: bool) -> io::Result<()> {
        match self.is_at(Step::Trying) {
            Some(state) => self.set(&State { step: Step::Proven, at: Timestamp::now(), same_data, ..state }),
            None => Err(io::Error::other("the update was called off meanwhile")),
        }
    }

    /// The new version says why it does not work, before it ends. Whoever watches it knows no more than that it ended.
    pub fn does_not_work(&self, reason: &str) -> io::Result<()> {
        match self.is_at(Step::Trying) {
            Some(state) => self.set(&State { reason: Some(reason.into()), ..state }),
            None => Ok(()),
        }
    }

    /// Waits until the new version has proven itself. If it does not, this says why.
    pub fn watch(&self, new: &mut Child, patience: Duration) -> Result<(), String> {
        let since = Instant::now();
        loop {
            if self.is_at(Step::Proven).is_some() {
                return Ok(());
            }
            match new.try_wait() {
                // It may have proven itself right before it was stopped.
                Ok(Some(_)) if self.is_at(Step::Proven).is_some() => return Ok(()),
                Ok(Some(status)) => return Err(format!("The new version crashed: {status}")),
                Ok(None) if since.elapsed() > patience => {
                    let _ = new.kill();
                    let _ = new.wait();
                    return Err("The new version took too long to start".into());
                }
                Ok(None) => thread::sleep(Duration::from_millis(100)),
                Err(error) => return Err(error.to_string()),
            }
        }
    }

    /// Moves the old programs back. The new version has to be gone.
    pub fn give_up(&self, reason: &str) -> io::Result<()> {
        self.go_back(reason, false)
    }

    fn go_back(&self, reason: &str, interrupted: bool) -> io::Result<()> {
        let Some(state) = self.state() else { return Ok(()) };
        // Only what nobody has used yet may lose what is in it.
        let step = if state.step == Step::Trying { Step::GoneBack } else { Step::ProgramsBack };
        self.take_out()?;
        let reason = state.reason.clone().unwrap_or_else(|| reason.into());
        self.set(&State { step, at: Timestamp::now(), reason: Some(reason), interrupted, ..state })
    }

    /// Whether the old programs could go on with the data as it is now.
    pub fn can_go_back_alone(&self) -> bool {
        self.is_at(Step::Proven).is_some_and(|state| state.same_data)
            && names(&self.old_programs()).is_ok_and(|names| !names.is_empty())
    }

    /// Takes away the programs from before an update that has worked for this long.
    pub fn forget_old(&self, after: Duration) {
        let is_long_ago = |state: &State| {
            Timestamp::now().duration_since(state.at).unsigned_abs() > after && state.step != Step::Trying
        };
        if self.state().as_ref().is_some_and(is_long_ago) {
            for folder in [self.old_programs(), self.folder.join("failed")] {
                let _ = remove(&folder);
            }
        }
    }

    /// Replaces the keeper, once the version it came with has proven itself. The one that runs goes on until it ends.
    pub fn replace_keeper(&self, keeper: &str) -> io::Result<bool> {
        let is_there = self.new_programs().join(keeper).exists();
        if is_there {
            self.put_in(Path::new(keeper))?;
        }
        Ok(is_there)
    }

    /// Moves one new program in and the old one aside. Can be interrupted at any point and called again.
    fn put_in(&self, name: &Path) -> io::Result<()> {
        let (new, old, here) =
            (self.new_programs().join(name), self.old_programs().join(name), self.programs.join(name));
        if !new.exists() {
            return Ok(());
        }
        if here.exists() && !old.exists() {
            fs::create_dir_all(self.old_programs())?;
            rename(&here, &old)?;
        }
        rename(&new, &here)
    }

    /// Moves the old programs back. The same goes for this.
    fn take_out(&self) -> io::Result<()> {
        let failed = self.folder.join("failed");
        remove(&failed)?;
        fs::create_dir_all(&failed)?;
        for name in names(&self.old_programs())? {
            let here = self.programs.join(&name);
            if here.exists() {
                rename(&here, &failed.join(&name))?;
            }
            rename(&self.old_programs().join(&name), &here)?;
        }
        Ok(())
    }

    /// Takes away the programs from before the last update. On Windows, one of them may still run.
    fn clear_old(&self) -> io::Result<()> {
        for name in names(&self.folder)? {
            if name.to_string_lossy().starts_with("leftover-") {
                let _ = fs::remove_dir_all(self.folder.join(name));
            }
        }
        let old = self.old_programs();
        if old.exists() && fs::remove_dir_all(&old).is_err() {
            rename(&old, &self.folder.join(format!("leftover-{}", Timestamp::now().as_millisecond())))?;
        }
        Ok(())
    }
}

/// Why the new version could not be started, for the owner.
pub fn why_not_started(error: &io::Error) -> String {
    // What systems say about a file that is no program for them: Windows leaves a gap where its name should be.
    let foreign: &[i32] = if cfg!(windows) { &[193, 216] } else { &[8] };
    if error.raw_os_error().is_some_and(|code| foreign.contains(&code)) {
        "The new version isn't compatible with this computer".into()
    } else {
        format!("Couldn't start the new version: {error}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Computer(tempfile::TempDir);

    impl Computer {
        fn new() -> (Self, Update) {
            let this = Self(tempfile::tempdir().unwrap());
            let update = Update::of(this.0.path(), "hub");
            this.write("server", "old");
            this.write("keeper", "old");
            fs::create_dir_all(update.new_programs()).unwrap();
            this.write("update-hub/new/server", "new");
            this.write("update-hub/new/keeper", "new");
            this.write("update-hub/new/helper", "new");
            update.is_ready("1.0.0", "2.0.0", Path::new("/data"), None).unwrap();
            (this, update)
        }

        fn write(&self, file: &str, text: &str) {
            fs::write(self.0.path().join(file), text).unwrap();
        }

        fn read(&self, file: &str) -> String {
            fs::read_to_string(self.0.path().join(file)).unwrap()
        }
    }

    #[test]
    fn a_new_version_that_works_stays() {
        let (computer, update) = Computer::new();
        assert!(!update.is_on_trial("2.0.0", Path::new("/data")));
        assert!(update.begin(Some("keeper")).unwrap());
        assert_eq!((computer.read("server"), computer.read("keeper")), ("new".into(), "old".into()));
        assert!(update.is_on_trial("2.0.0", Path::new("/data")));
        assert!(!update.is_on_trial("2.0.0", Path::new("/other")));
        assert!(!update.is_on_trial("1.0.0", Path::new("/data")));
        update.is_proven(false).unwrap();
        assert!(update.replace_keeper("keeper").unwrap());
        assert_eq!(computer.read("keeper"), "new");
        assert!(!update.can_go_back_alone(), "the data is another one now");
        // Nothing is left to do for a computer that starts again.
        update.sort_out().unwrap();
        assert_eq!(update.state().unwrap().step, Step::Proven);
        assert!(!update.begin(None).unwrap());
    }

    #[test]
    fn one_that_does_not_goes() {
        let (computer, update) = Computer::new();
        update.begin(Some("keeper")).unwrap();
        update.does_not_work("There is no table for letters").unwrap();
        update.give_up("It fell over").unwrap();
        assert_eq!((computer.read("server"), computer.read("keeper")), ("old".into(), "old".into()));
        let state = update.state().unwrap();
        assert_eq!((state.step, state.reason.as_deref()), (Step::GoneBack, Some("There is no table for letters")));
        assert!(!state.interrupted);
    }

    #[test]
    fn programs_that_somebody_puts_there_stay() {
        let (_computer, update) = Computer::new();
        update.begin(Some("keeper")).unwrap();
        update.is_proven(true).unwrap();
        update.forget().unwrap();
        assert!(!update.can_go_back_alone());
        assert!(update.state().is_none());

        // In the middle of an update, the data has to come back first.
        let (computer, update) = Computer::new();
        update.begin(Some("keeper")).unwrap();
        update.forget().unwrap();
        computer.write("server", "by hand");
        assert_eq!(update.state().unwrap().step, Step::GoneBack);
        update.sort_out().unwrap();
        assert_eq!(computer.read("server"), "by hand");
    }

    #[test]
    fn old_programs_come_back_alone_when_the_data_is_the_same() {
        let (computer, update) = Computer::new();
        update.begin(Some("keeper")).unwrap();
        update.is_proven(true).unwrap();
        assert!(update.can_go_back_alone());
        update.give_up("It fell over again and again").unwrap();
        assert_eq!(computer.read("server"), "old");
        assert_eq!(update.state().unwrap().step, Step::ProgramsBack);
    }

    #[test]
    fn a_power_cut_in_the_middle_leads_back() {
        for moved in 0..3 {
            let (computer, update) = Computer::new();
            // What `begin` does, up to a certain step.
            update.set(&State { step: Step::Trying, ..update.state().unwrap() }).unwrap();
            fs::create_dir_all(update.old_programs()).unwrap();
            if moved > 0 {
                fs::rename(computer.0.path().join("server"), update.old_programs().join("server")).unwrap();
            }
            if moved > 1 {
                fs::rename(update.new_programs().join("server"), computer.0.path().join("server")).unwrap();
            }
            update.sort_out().unwrap();
            assert_eq!(computer.read("server"), "old");
            let state = update.state().unwrap();
            assert!(state.step == Step::GoneBack && state.interrupted);
        }
    }

    #[test]
    fn programs_from_two_updates_ago_do_not_come_back() {
        let (computer, update) = Computer::new();
        update.begin(None).unwrap();
        update.is_proven(true).unwrap();
        computer.write("update-hub/new/server", "newest");
        update.is_ready("2.0.0", "3.0.0", Path::new("/data"), None).unwrap();
        update.begin(None).unwrap();
        assert_eq!(computer.read("server"), "newest");
        update.give_up("no").unwrap();
        assert_eq!(computer.read("server"), "new");
    }
}
