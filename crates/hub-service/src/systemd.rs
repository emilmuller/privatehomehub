use std::{
    fs, io,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, bail, ensure};
use hub_keeper::{KEEPER, SERVER};

use crate::{ABOUT, State, TITLE};

pub const IS_POSSIBLE: bool = true;

const UNIT: &str = "private-home-hub.service";
const FILE: &str = "/etc/systemd/system/private-home-hub.service";
/// So that nobody has to know where the programs are.
const COMMAND: &str = "/usr/local/bin/homehub-server";
/// Who the hub is for the system. Nobody can sign in as this user.
pub(crate) const USER: &str = "homehub";
/// Lets the hub use disks that somebody plugs in, see `disks.rs`. For those that belong to the computer, udisks asks for
/// other rights.
const RULE: &str = "/etc/polkit-1/rules.d/60-private-home-hub.rules";
const RULE_TEXT: &str = r#"// Lets Private Home Hub use disks that are plugged in.
polkit.addRule(function(action, subject) {
    var may = ["filesystem-mount", "filesystem-mount-other-seat", "filesystem-unmount-others", "filesystem-take-ownership"];
    var what = action.id.replace("org.freedesktop.udisks2.", "");
    if (subject.user == "homehub" && may.indexOf(what) >= 0) {
        return polkit.Result.YES;
    }
});
"#;
/// Groups that may use what is plugged into the computer, such as a stick for Zigbee or Thread, or a graphics card. Not
/// every system has all of them.
const GROUPS: [&str; 5] = ["dialout", "uucp", "plugdev", "video", "render"];

/// Systems with SELinux only start programs as a service from a folder of this name.
pub fn programs_folder() -> io::Result<PathBuf> {
    Ok("/opt/private-home-hub/bin".into())
}

/// What the hub has to itself, also for what is next to its data.
fn own_folder() -> PathBuf {
    "/var/lib/private-home-hub".into()
}

pub fn usual_data_folder() -> io::Result<PathBuf> {
    Ok(own_folder().join("data"))
}

pub fn is_administrator() -> bool {
    rustix::process::geteuid().is_root()
}

pub fn state() -> Option<State> {
    let runs = || systemctl(&["is-active", "--quiet", UNIT]).is_ok();
    Path::new(FILE).exists().then(|| if runs() { State::Runs } else { State::Stopped })
}

pub fn starts_automatically() -> Option<bool> {
    Path::new(FILE).exists().then(|| systemctl(&["is-enabled", "--quiet", UNIT]).is_ok())
}

/// Tells the system about the hub, or about what has changed. Without `arguments` it starts as before, and without
/// `automatic` it goes on starting with the computer or not. A new hub does.
pub fn enter(arguments: Option<&[String]>, automatic: Option<bool>) -> anyhow::Result<()> {
    ensure!(Path::new("/run/systemd/system").exists(), "this system doesn't use systemd, which the hub needs");
    let is_new = !Path::new(FILE).exists();
    if account().is_none() {
        let words = ["--system", "--user-group", "--no-create-home", "--shell", "/usr/sbin/nologin", "--home-dir"];
        let mut command = Command::new("useradd");
        run(command.args(words).arg(own_folder()).args(["--comment", TITLE, USER]))
            .context("Couldn't create a user for the hub")?;
    }
    for group in GROUPS {
        if fs::read_to_string("/etc/group")
            .is_ok_and(|all| all.lines().any(|line| line.split(':').next() == Some(group)))
        {
            run(Command::new("usermod").args(["--append", "--groups", group, USER]))?;
        }
    }
    if is_new || arguments.is_some() {
        let text = unit(&programs_folder()?, arguments.unwrap_or_default())?;
        fs::write(FILE, text).with_context(|| format!("Couldn't write {FILE}"))?;
        systemctl(&["daemon-reload"])?;
    }
    if is_new || automatic.is_some() {
        set_automatic(automatic.unwrap_or(true))?;
    }
    if fs::symlink_metadata(COMMAND).is_err() {
        // Only a convenience, and some systems don't have this folder.
        let _ = std::os::unix::fs::symlink(programs_folder()?.join(SERVER), COMMAND);
    }
    if Path::new(RULE).parent().is_some_and(Path::exists) {
        fs::write(RULE, RULE_TEXT)?;
    }
    Ok(())
}

fn unit(programs: &Path, arguments: &[String]) -> anyhow::Result<String> {
    let program = programs.join(KEEPER);
    let program = program.to_str().context("the programs are in a folder with an unusual name")?;
    let line: Vec<String> = [program].into_iter().chain(arguments.iter().map(String::as_str)).map(quoted).collect();
    Ok(format!(
        "[Unit]\n\
         Description={TITLE}\n\
         Documentation=https://github.com/emilmuller/privatehomehub\n\
         Wants=network-online.target\n\
         After=network-online.target\n\n\
         [Service]\n\
         # {ABOUT}\n\
         ExecStart={}\n\
         User={USER}\n\
         Group={USER}\n\
         UMask=0077\n\
         PrivateTmp=yes\n\
         Restart=on-failure\n\
         RestartSec=10\n\
         TimeoutStopSec=90\n\
         # When there isn't enough memory for everything, Linux ends one program, and the keeper starts that again. The\n\
         # keeper lets the hub go first, so the smart home goes on.\n\
         OOMPolicy=continue\n\
         OOMScoreAdjust=-500\n\n\
         [Install]\n\
         WantedBy=multi-user.target\n",
        line.join(" ")
    ))
}

/// Quotes a word so that systemd takes it as it is.
fn quoted(word: &str) -> String {
    let word = word.replace('\\', r"\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$");
    format!("\"{word}\"")
}

/// The hub may replace its programs, and everybody may read them.
pub fn give_programs(folder: &Path) -> anyhow::Result<()> {
    if let Some(around) = folder.parent() {
        set_mode(around, 0o755)?;
    }
    own(folder, 0o755)?;
    // Where SELinux is on, it wants to know that these are programs.
    let _ = Command::new("restorecon").args(["-R", "-F"]).arg(folder).output();
    Ok(())
}

/// Nobody but the hub gets to its data.
pub fn give_data(folder: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(folder).with_context(|| format!("Couldn't create {}", folder.display()))?;
    let home = own_folder();
    own(&home, 0o700)?;
    if folder.starts_with(&home) { Ok(()) } else { own(folder, 0o700) }
}

fn own(folder: &Path, mode: u32) -> anyhow::Result<()> {
    fs::create_dir_all(folder).with_context(|| format!("Couldn't create {}", folder.display()))?;
    // Never follows a link that leads out of there.
    run(Command::new("chown").args(["--recursive", "--no-dereference", &format!("{USER}:{USER}")]).arg(folder))?;
    set_mode(folder, mode)
}

/// Says who may do what with a folder. On some systems, the folder around it says something else for everything new.
fn set_mode(folder: &Path, mode: u32) -> anyhow::Result<()> {
    for list in ["system.posix_acl_default", "system.posix_acl_access"] {
        let _ = rustix::fs::removexattr(folder, list);
    }
    fs::set_permissions(folder, fs::Permissions::from_mode(mode))?;
    Ok(())
}

/// The firewall is up to whoever installed the system.
pub fn keeps_visitors_out() -> bool {
    false
}

pub fn let_in() -> anyhow::Result<()> {
    bail!("the hub can't change the firewall of this system")
}

pub fn set_automatic(on: bool) -> anyhow::Result<()> {
    systemctl(&[if on { "enable" } else { "disable" }, "--quiet", UNIT])
}

/// Starts it, unless it runs already.
pub fn start() -> anyhow::Result<()> {
    systemctl(&["start", UNIT])
}

/// Stops it and waits until it has. False if it did not run.
pub fn stop() -> anyhow::Result<bool> {
    let ran = state() == Some(State::Runs);
    if Path::new(FILE).exists() {
        systemctl(&["stop", UNIT])?;
    }
    Ok(ran)
}

/// Removes the programs and everything the system knows about them. The data stays, and so does its owner, because the
/// system might give the number of that user to somebody else.
pub fn take_away() -> anyhow::Result<()> {
    stop()?;
    if Path::new(FILE).exists() {
        set_automatic(false)?;
        fs::remove_file(FILE)?;
        systemctl(&["daemon-reload"])?;
    }
    let _ = fs::remove_file(RULE);
    let programs = programs_folder()?;
    if fs::read_link(COMMAND).is_ok_and(|place| place.starts_with(&programs)) {
        fs::remove_file(COMMAND)?;
    }
    hub_keeper::remove(&programs)?;
    if let Some(folder) = programs.parent() {
        // Only if nothing else is in there.
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

struct Account {
    user: u32,
    group: u32,
    home: String,
}

/// The one of the hub, if there is one.
fn account() -> Option<Account> {
    let known = fs::read_to_string("/etc/passwd").ok()?;
    let mut parts = known.lines().map(|line| line.split(':')).find(|line| line.clone().next() == Some(USER))?.skip(2);
    let (user, group) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    Some(Account { user, group, home: parts.nth(1)?.into() })
}

/// Commands on the data of the installed hub run as the hub, so that everything in there stays its own. An administrator
/// becomes the hub by starting this program again. Nobody else can.
pub fn become_the_hub() -> io::Result<()> {
    let hub = account().ok_or_else(|| io::Error::other("the hub isn't installed completely"))?;
    let this = rustix::process::geteuid();
    if this.as_raw() == hub.user {
        return Ok(());
    }
    if !this.is_root() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Run this with sudo"));
    }
    let mut again = Command::new(std::env::current_exe()?);
    // This also gives up the groups of the administrator.
    again.args(std::env::args_os().skip(1)).env("HOME", hub.home).current_dir("/");
    Err(again.uid(hub.user).gid(hub.group).exec())
}

fn systemctl(what: &[&str]) -> anyhow::Result<()> {
    run(Command::new("systemctl").args(what))
}

fn run(command: &mut Command) -> anyhow::Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let done = command.stdin(Stdio::null()).output().with_context(|| format!("Couldn't run {program}"))?;
    if !done.status.success() {
        bail!("{program} failed: {}", String::from_utf8_lossy(&done.stderr).trim());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemd_gets_every_word_as_it_is() {
        let words = ["--data=/srv/100% \"ours\"".into(), "--address=$a".into()];
        let unit = unit(Path::new("/opt/my hub"), &words).unwrap();
        let line = unit.lines().find(|line| line.starts_with("ExecStart=")).unwrap();
        assert_eq!(line, r#"ExecStart="/opt/my hub/homehub-background" "--data=/srv/100%% \"ours\"" "--address=$$a""#);
    }
}
