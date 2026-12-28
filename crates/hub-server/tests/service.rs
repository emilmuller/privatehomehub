//! The installed hub from its first day to its last: it gets an account of its own, updates itself, goes back from a
//! version that does not work, and leaves without its data.
//!
//! This installs a hub on the computer and removes it again, so it only runs where `HOMEHUB_TRY_SERVICE` names a folder
//! with three versions, see `.github/workflows/service.yml`. **Never run it on a computer with a hub that somebody uses.**

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, Instant},
};

use hub_client::{
    Hub, Session, SignUp,
    protocol::{Audience, Folder, HubLink, NewBackup, PlaceConfig, updates::Updates},
};
use hub_keeper::{KEEPER, SERVER, file_name, files_of_hub};
use hub_service::State;
use hub_setup::{Computer, Done, Place, Stage};
use jiff::Timestamp;

/// The first two were built for this. They have to be higher than what is built from source.
const OLD: &str = "0.1.1";
const NEW: &str = "0.1.2";
/// No hub at all.
const BROKEN: &str = "0.1.3";
/// What a family could make of it, with a key and a table of its own. Its numbers have nothing to do with ours.
const FORK: &str = "0.0.9";

/// The first start of a hub downloads its database, and an update copies and checks everything.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

struct Trial {
    folder: PathBuf,
    /// Where the hub looks for new versions.
    releases: PathBuf,
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "installs a hub on this computer"]
async fn the_installed_hub_belongs_to_nobody_and_takes_care_of_itself() {
    let folder = PathBuf::from(env::var_os("HOMEHUB_TRY_SERVICE").expect("HOMEHUB_TRY_SERVICE names a folder"));
    let releases = folder.join("releases");
    let trial = Trial { folder, releases };
    assert_eq!(hub_service::state(), None, "there is a hub on this computer already");

    let from = trial.releases.to_str().unwrap().to_owned();
    let how = ["--no-automatic-start", "--homes-only-here", "--unlisted", "--no-photo-search", "--no-search-model"];
    let words = [&["install", "--updates-from", &from], &how[..]].concat();
    let said = trial.hub(OLD, &words);
    let link: HubLink = said.split_whitespace().find_map(|word| word.parse().ok()).expect("a new hub has a link");
    step("installed");
    assert_eq!((hub_service::state(), hub_service::starts_automatically()), (Some(State::Runs), Some(false)));

    let form = SignUp {
        username: "emil".into(),
        name: "Emil".into(),
        password: "correct horse".into(),
        hub_name: Some("A pretend home".into()),
    };
    let session = Hub::from_link(&link).await.unwrap().sign_up(&link, form).await.unwrap();
    let diary = trial.folder.join("diary.txt");
    fs::write(&diary, "Today I moved in.").unwrap();
    let diary = session.upload(&diary, Audience::Private, None, |_| {}).await.unwrap().id;

    // Whatever somebody starts here gets to nothing of it, but the app knows which hub this is and can start it.
    let (data, programs) = (hub_service::data_folder().unwrap(), hub_service::programs_folder().unwrap());
    as_somebody(|| {
        let secrets = data.join("secrets");
        let folders = [&data, &data.join("logs"), &secrets].map(|folder| (folder.clone(), fs::read_dir(folder).err()));
        // Windows lets everyone pass through a closed folder, so what is in it has to be closed too.
        let files = [data.join("hub-key.txt"), secrets.join("database-admin")];
        let files = files.map(|file| (file.clone(), fs::File::open(file).err()));
        for (inside, error) in folders.into_iter().chain(files) {
            let error = error.map(|error| error.kind());
            assert_eq!(error, Some(std::io::ErrorKind::PermissionDenied), "{}", inside.display());
        }
        for folder in [&*programs, &programs.join("update-hub"), programs.parent().unwrap()] {
            fs::write(folder.join("bad.dll"), "").expect_err("only the hub changes its programs");
        }
        let key = fs::read_to_string(programs.join("public").join("hub-key.txt")).unwrap();
        assert!(!key.trim().is_empty());
    });
    step("closed for others");

    // A hub that was installed before it could be reached directly has no rule for visitors.
    #[cfg(windows)]
    {
        let rule = |what: &str| {
            let words = ["advfirewall", "firewall", what, "rule", "name=Private Home Hub (web address)"];
            Command::new("netsh").args(words).output().unwrap().status.success()
        };
        assert!(rule("show") && !hub_service::keeps_visitors_out());
        assert!(rule("delete"));
        let ask = "\"$((Get-NetConnectionProfile).NetworkCategory) $((Get-NetFirewallProfile -Name Public).Enabled)\"";
        let told = Command::new("powershell").args(["-NoProfile", "-Command", ask]).output().unwrap();
        let told = String::from_utf8_lossy(&told.stdout).into_owned();
        let needs_rule = told.contains("Public") && told.contains("True");
        assert_eq!(hub_service::keeps_visitors_out(), needs_rule, "{told}");
        trial.installed(&["firewall"]);
        assert!(rule("show") && !hub_service::keeps_visitors_out());
        step(&format!("let visitors in, on a network that is {}", told.trim()));
    }

    // The owner sees how it starts. Only an administrator changes that.
    let starts = session.starts_by_itself().await.unwrap().unwrap();
    assert_eq!((starts.on, starts.needs_administrator), (false, true));
    session.start_by_itself(true).await.unwrap_err();
    trial.installed(&["autostart", "on"]);
    assert!(session.starts_by_itself().await.unwrap().unwrap().on);
    assert_eq!(hub_service::starts_automatically(), Some(true));
    step("starts automatically");

    let before = session.hub_updates().await.unwrap();
    assert_eq!((before.version.as_str(), before.obstacle), (OLD, None));
    trial.publish(NEW, &trial.folder.join(NEW));
    let after = trial.update(&session).await;
    assert_eq!((after.version.as_str(), after.trouble), (NEW, None));
    assert_eq!(after.last.map(|last| (last.to, last.went_back)), Some((NEW.into(), None)));
    assert_eq!(read(&session, diary, &trial).await, "Today I moved in.");
    step("updated");

    // No hub, but it can be started.
    let broken = trial.folder.join(BROKEN);
    fs::create_dir_all(&broken).unwrap();
    for file in files_of_hub(&trial.folder.join(NEW)).unwrap() {
        let from = if file == file_name(SERVER) { trial.release_maker() } else { trial.folder.join(NEW).join(&file) };
        fs::copy(from, broken.join(file)).unwrap();
    }
    trial.publish(BROKEN, &broken);
    let after = trial.update(&session).await;
    assert_eq!(after.version, NEW);
    assert!(after.last.is_some_and(|last| last.to == BROKEN && last.went_back.is_some()));
    assert!(after.next.is_some_and(|next| next.failed));
    step("went back");

    // Whatever ends the hub, it comes back.
    for program in [SERVER, KEEPER] {
        kill(program);
        tokio::time::sleep(Duration::from_secs(1)).await;
        answer(&session).await;
        step(&format!("back without {program}"));
    }
    let keeper = Command::new(programs.join(file_name(KEEPER))).arg("--version").output().unwrap();
    assert!(String::from_utf8_lossy(&keeper.stdout).contains(NEW), "the old program still keeps the hub running");

    trial.installed(&["restore-points", "create", "Before the trip"]);
    assert!(session.restore_points().await.unwrap().iter().any(|point| point.label == "Before the trip"));
    step("made a restore point");

    if cfg!(target_os = "linux") {
        back_up_to_a_disk(&session).await;
        step("backed up to a disk, also after somebody unplugged it");
    }

    trial.installed(&["stop"]);
    assert_eq!(hub_service::state(), Some(State::Stopped));
    // On Windows, the app starts it for whoever sits there. Linux leaves that to administrators.
    if cfg!(windows) {
        as_somebody(|| hub_service::start().unwrap());
    } else {
        administrator(Path::new("systemctl"), &["start", "private-home-hub"]);
    }
    answer(&session).await;
    step("stopped and started");

    // Installing it again repairs it and changes nothing else.
    let said = trial.hub(NEW, &["install"]);
    assert!(!said.contains("homehub:"), "a hub that has an owner gives no link");
    answer(&session).await;
    assert!(session.starts_by_itself().await.unwrap().unwrap().on);
    assert_eq!(session.hub_updates().await.unwrap().next.map(|next| next.version), Some(BROKEN.into()));
    step("installed again");

    trial.hub(FORK, &["install"]);
    let there = session.hub_updates().await.unwrap();
    let last = there.last.unwrap();
    assert_eq!((there.version.as_str(), last.from.as_str(), last.went_back), (FORK, NEW, None));
    assert_eq!(read(&session, diary, &trial).await, "Today I moved in.");
    // What we publish has a higher number, but another signature.
    let found = session.look_for_hub_update().await;
    assert!(found.is_err(), "{found:?}");
    assert_eq!(session.hub_updates().await.unwrap().next, None);
    trial.hub(NEW, &["install"]);
    let back = session.hub_updates().await.unwrap();
    let last = back.last.unwrap();
    assert_eq!((back.version.as_str(), last.from.as_str(), last.went_back), (NEW, FORK, None));
    assert_eq!(read(&session, diary, &trial).await, "Today I moved in.");
    step("to a fork and back");

    trial.installed(&["uninstall"]);
    assert_eq!(hub_service::state(), None);
    let left: Vec<PathBuf> = fs::read_dir(&programs).into_iter().flatten().flatten().map(|file| file.path()).collect();
    assert_eq!(left, Vec::<PathBuf>::new());
    step("uninstalled");

    trial.hub(NEW, &["install", "--no-automatic-start", "--homes-only-here", "--unlisted"]);
    answer(&session).await;
    assert_eq!(read(&session, diary, &trial).await, "Today I moved in.");
    trial.installed(&["uninstall"]);
    step("all of it was still there");

    trial.forget();
    trial.publish(NEW, &trial.folder.join(NEW));
    let link = trial.install_with_the_app().await;
    let hub = Hub::from_link(&link).await.unwrap();
    assert_eq!((Some(hub.key()), hub_service::starts_automatically()), (hub_client::local_hub(), Some(true)));
    trial.installed(&["uninstall"]);
    step("installed by the app");
}

impl Trial {
    /// Does something with the programs of a version that nobody installed yet.
    fn hub(&self, version: &str, words: &[&str]) -> String {
        administrator(&self.folder.join(version).join(file_name(SERVER)), words)
    }

    /// Does something with those that are installed.
    fn installed(&self, words: &[&str]) -> String {
        administrator(&hub_service::programs_folder().unwrap().join(file_name(SERVER)), words)
    }

    fn release_maker(&self) -> PathBuf {
        self.folder.join(file_name("homehub-release"))
    }

    /// Makes a version of what is in a folder, and puts it where the hub looks.
    fn publish(&self, version: &str, programs: &Path) {
        let _ = fs::remove_dir_all(&self.releases);
        fs::create_dir_all(&self.releases).unwrap();
        let news = self.folder.join("NEWS.md");
        fs::write(&news, format!("## {version}\n\n- Something new\n")).unwrap();
        let [programs, releases, news, key] =
            [programs, &self.releases, &news, &self.folder.join("key")].map(|path| path.to_str().unwrap().to_owned());
        for words in [
            &["pack", "--part", "hub", "--from", &programs, "--to", &releases][..],
            &["describe", &releases, "--version", version, "--news", &news],
            &["sign", &releases, "--key", &key],
        ] {
            done(Command::new(self.release_maker()).args(words).output().unwrap());
        }
    }

    /// The way people do it: on Windows on this very computer, and on a small one with Linux from another computer. The
    /// workflow has made somebody there who has to type their password to become an administrator.
    async fn install_with_the_app(&self) -> HubLink {
        let place = match cfg!(windows) {
            true => Place::Here,
            false => {
                Place::There(Computer { address: "127.0.0.1".into(), user: "pi".into(), password: "raspberry".into() })
            }
        };
        let heard = |stage| {
            if let Stage::Doing(words) = stage {
                println!("  {words}");
            }
        };
        match hub_setup::set_up_hub(place, Some(self.releases.clone()), true, heard).await {
            Ok(Done::New(link)) => link,
            Ok(Done::Known) => panic!("the hub knows somebody"),
            Err(error) => panic!("{error}\n{}", logs()),
        }
    }

    /// Deletes the data of the hub that was here.
    fn forget(&self) {
        let data = hub_service::data_folder().unwrap();
        if cfg!(windows) {
            fs::remove_dir_all(data).unwrap();
        } else {
            administrator(Path::new("rm"), &["-r", data.to_str().unwrap()]);
        }
    }

    /// Lets the hub install what was published, and waits until it is back.
    async fn update(&self, session: &Session) -> Updates {
        let since = Instant::now();
        let last = session.hub_updates().await.unwrap().last;
        let found = session.look_for_hub_update().await.unwrap();
        assert!(found.next.is_some(), "{found:?}");
        session.update_hub().await.unwrap();
        while since.elapsed() < PATIENCE {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Ok(updates) = session.hub_updates().await {
                assert_eq!(updates.trouble, None, "{updates:?}");
                if updates.last != last {
                    return updates;
                }
            }
        }
        panic!("the hub did not come back:\n{}", logs());
    }
}

/// Somebody plugs a disk called `Backup` into the computer. Nothing there makes it available to anybody.
async fn back_up_to_a_disk(session: &Session) {
    let disks = session.backup_disks().await.unwrap();
    let disk = disks.into_iter().find(|disk| disk.name == "Backup").expect("the hub finds the disk");
    let place = PlaceConfig::Folder(Folder { path: disk.folder.clone() });
    session.add_backup(&NewBackup { name: disk.name, place }).await.unwrap();
    let first = succeeded_after(session, None).await;

    let place = disk.folder.parent().unwrap().to_str().unwrap();
    administrator(Path::new("umount"), &[place]);
    session.run_backups().await.unwrap();
    succeeded_after(session, first).await;
}

/// Waits until the only backup went well again, and says when that was.
async fn succeeded_after(session: &Session, before: Option<Timestamp>) -> Option<Timestamp> {
    let since = Instant::now();
    loop {
        let overview = session.backups().await.unwrap();
        let state = &overview.backups[0].state;
        if !overview.running && state.problem.is_none() && state.succeeded_at > before {
            return state.succeeded_at;
        }
        assert!(since.elapsed() < PATIENCE, "{overview:?}\n{}", logs());
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn read(session: &Session, file: uuid::Uuid, trial: &Trial) -> String {
    let to = trial.folder.join("read.txt");
    let _ = fs::remove_file(&to);
    session.download(file, &to).await.unwrap();
    fs::read_to_string(to).unwrap()
}

/// Waits until the hub answers.
async fn answer(session: &Session) {
    let since = Instant::now();
    while let Err(error) = session.me().await {
        assert!(since.elapsed() < PATIENCE, "{error}\n{}", logs());
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn step(what: &str) {
    println!("✓ {what}");
}

/// What the hub wrote down, for whoever looks for the reason. This is a computer that nobody uses.
fn logs() -> String {
    let logs = hub_service::data_folder().unwrap().join("logs");
    if cfg!(windows) {
        let files = fs::read_dir(logs).into_iter().flatten().flatten();
        return files.filter_map(|file| fs::read_to_string(file.path()).ok()).collect();
    }
    administrator(Path::new("sh"), &["-c", &format!("tail -n 200 {}/* || true", logs.display())])
}

fn done(output: Output) -> String {
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{said}\n{}", String::from_utf8_lossy(&output.stderr));
    said
}

/// Runs something with all rights, and fails if it does.
fn administrator(program: &Path, words: &[&str]) -> String {
    let mut command = if cfg!(windows) { Command::new(program) } else { Command::new("sudo") };
    if cfg!(unix) {
        command.arg(program);
    }
    done(command.args(words).output().unwrap())
}

fn kill(program: &str) {
    let program = file_name(program);
    if cfg!(windows) {
        administrator(Path::new("taskkill"), &["/F", "/IM", &program]);
    } else {
        // Linux only keeps the first letters of a name.
        administrator(Path::new("pkill"), &["-KILL", "-f", &format!("^/opt/private-home-hub/bin/{program}")]);
    }
}

/// Does something with the rights that programs have which somebody starts, as long as Windows did not ask anybody.
#[cfg(windows)]
#[allow(unsafe_code)]
fn as_somebody<T>(work: impl FnOnce() -> T) -> T {
    use windows::Win32::{
        Foundation::HANDLE,
        Security::{
            CreateRestrictedToken, DuplicateToken, ImpersonateLoggedOnUser, LUA_TOKEN, RevertToSelf,
            SecurityImpersonation, TOKEN_ALL_ACCESS,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    // SAFETY: Windows fills in the handles. Closing them is left to the end of the test.
    unsafe {
        let (mut own, mut less, mut of_thread) = (HANDLE::default(), HANDLE::default(), HANDLE::default());
        OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut own).unwrap();
        CreateRestrictedToken(own, LUA_TOKEN, None, None, None, &mut less).unwrap();
        DuplicateToken(less, SecurityImpersonation, &mut of_thread).unwrap();
        ImpersonateLoggedOnUser(of_thread).unwrap();
        let did = work();
        RevertToSelf().unwrap();
        did
    }
}

/// The test itself runs without special rights.
#[cfg(not(windows))]
fn as_somebody<T>(work: impl FnOnce() -> T) -> T {
    assert!(!hub_service::is_administrator(), "run this as somebody who can use sudo without a password");
    work()
}
