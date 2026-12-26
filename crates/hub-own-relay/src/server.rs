//! The relay as a service of a Linux server.
//!
//! It talks to everybody on the internet, so it can do nothing there but that: systemd gives it a user that exists only
//! while it runs, a folder of its own, and the ports below 1024. It can't even replace itself. When there is a newer
//! version, it ends, and systemd gets that as an administrator before it starts the relay again.

use std::{
    fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use hub_own_relay::{LETS_ENCRYPT, known_address, new_secret};
use tokio::time::sleep;

use crate::Wishes;

const UNIT: &str = "private-home-hub-relay.service";
const FILE: &str = "/etc/systemd/system/private-home-hub-relay.service";
/// Systems with SELinux only start programs as a service from such a folder.
const FOLDER: &str = "/opt/private-home-hub-relay";
const PROGRAM: &str = "/opt/private-home-hub-relay/homehub-relay";
/// So that nobody has to know where the program is.
const COMMAND: &str = "/usr/local/bin/homehub-relay";
/// Only administrators can read it. Systemd hands it to the relay.
const SECRET: &str = "/etc/private-home-hub-relay.secret";
const DATA: &str = "/var/lib/private-home-hub-relay";

/// Getting the first certificate takes a few seconds.
const PATIENCE: Duration = Duration::from_secs(90);

pub async fn install(wishes: &Wishes) -> anyhow::Result<()> {
    ensure_administrator()?;
    ensure!(Path::new("/run/systemd/system").exists(), "This server doesn't use systemd, which the relay needs");
    println!("Installing the relay…");
    fs::create_dir_all(FOLDER)?;
    let this = std::env::current_exe()?;
    if this != Path::new(PROGRAM) {
        // One that runs keeps its file until it ends.
        let new = tempfile::NamedTempFile::new_in(FOLDER)?;
        fs::copy(&this, new.path())?;
        fs::set_permissions(new.path(), fs::Permissions::from_mode(0o755))?;
        new.persist(PROGRAM)?;
    }
    let _ = Command::new("restorecon").args(["-R", "-F", FOLDER]).output();
    match &wishes.secret {
        Some(secret) => keep(secret)?,
        // It stays the same, or no hub finds the relay any more.
        None if !Path::new(SECRET).exists() => keep(&new_secret())?,
        None => {}
    }
    fs::write(FILE, unit(wishes)).with_context(|| format!("Couldn't write {FILE}"))?;
    if fs::symlink_metadata(COMMAND).is_err() {
        // Only a convenience, and some systems don't have this folder.
        let _ = symlink(PROGRAM, COMMAND);
    }
    let since = Instant::now();
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--quiet", UNIT])?;
    systemctl(&["restart", UNIT])?;
    loop {
        if let Some(address) = known_address(Path::new(DATA))? {
            println!("The relay is running, and starts automatically with this server. Its address is:\n{address}");
            return Ok(());
        }
        if since.elapsed() > PATIENCE {
            bail!("The relay is installed, but it isn't ready yet. It keeps trying.{}", last_words());
        }
        sleep(Duration::from_secs(1)).await;
    }
}

pub fn address() -> anyhow::Result<()> {
    ensure!(Path::new(FILE).exists(), "The relay isn't installed on this server");
    ensure_administrator()?;
    let Some(address) = known_address(Path::new(DATA))? else {
        bail!("The relay doesn't have a certificate yet. It keeps trying.{}", last_words());
    };
    println!("{address}");
    Ok(())
}

pub fn uninstall() -> anyhow::Result<()> {
    ensure!(Path::new(FILE).exists(), "The relay isn't installed on this server");
    ensure_administrator()?;
    systemctl(&["disable", "--now", "--quiet", UNIT])?;
    fs::remove_file(FILE)?;
    systemctl(&["daemon-reload"])?;
    if fs::read_link(COMMAND).is_ok_and(|place| place == Path::new(PROGRAM)) {
        fs::remove_file(COMMAND)?;
    }
    // For the system, the folder with the certificate is a link to one that only administrators can open.
    if let Ok(data) = fs::canonicalize(DATA) {
        fs::remove_dir_all(data)?;
        let _ = fs::remove_file(DATA);
    }
    let _ = fs::remove_file(SECRET);
    fs::remove_dir_all(FOLDER)?;
    println!("The relay was uninstalled.");
    Ok(())
}

/// What systemd has handed to the running relay.
pub fn secret() -> anyhow::Result<String> {
    let folder = std::env::var_os("CREDENTIALS_DIRECTORY").context("only the system can start the relay like this")?;
    Ok(fs::read_to_string(Path::new(&folder).join("secret"))?.trim().into())
}

fn keep(secret: &str) -> anyhow::Result<()> {
    let _ = fs::remove_file(SECRET);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(SECRET)?;
    Ok(file.write_all(secret.as_bytes())?)
}

fn unit(wishes: &Wishes) -> String {
    let elsewhere = (wishes.certificates_from != LETS_ENCRYPT).then_some(&wishes.certificates_from);
    let given = [("--host", wishes.host.as_ref()), ("--certificates-from", elsewhere)];
    let given = given.into_iter().filter_map(|(name, word)| Some(format!(" {name} {}", quoted(word?))));
    let given: String = given.collect();
    format!(
        "[Unit]\n\
         Description=Private Home Hub relay\n\
         Documentation=https://github.com/emilmuller/privatehomehub\n\
         Wants=network-online.target\n\
         After=network-online.target\n\n\
         [Service]\n\
         # Gets the newest version. The relay itself can't change its program.\n\
         ExecStartPre=-+{PROGRAM} update\n\
         ExecStart={PROGRAM} run --service --data {DATA}{given}\n\
         LoadCredential=secret:{SECRET}\n\
         DynamicUser=yes\n\
         StateDirectory=private-home-hub-relay\n\
         StateDirectoryMode=0700\n\
         AmbientCapabilities=CAP_NET_BIND_SERVICE\n\
         CapabilityBoundingSet=CAP_NET_BIND_SERVICE\n\
         LockPersonality=yes\n\
         MemoryDenyWriteExecute=yes\n\
         PrivateDevices=yes\n\
         ProcSubset=pid\n\
         ProtectClock=yes\n\
         ProtectControlGroups=yes\n\
         ProtectHome=yes\n\
         ProtectHostname=yes\n\
         ProtectKernelLogs=yes\n\
         ProtectKernelModules=yes\n\
         ProtectKernelTunables=yes\n\
         ProtectProc=invisible\n\
         RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK\n\
         RestrictNamespaces=yes\n\
         RestrictRealtime=yes\n\
         SystemCallArchitectures=native\n\
         SystemCallFilter=@system-service\n\
         UMask=0077\n\
         LimitNOFILE=65536\n\
         TimeoutStartSec=15min\n\
         Restart=always\n\
         RestartSec=10\n\n\
         [Install]\n\
         WantedBy=multi-user.target\n"
    )
}

/// Quotes a word so that systemd takes it as it is.
fn quoted(word: &str) -> String {
    let word = word.replace('\\', r"\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$");
    format!("\"{word}\"")
}

/// What the relay has said last, such as why it got no certificate.
fn last_words() -> String {
    let said = Command::new("journalctl").args(["--unit", UNIT, "--lines", "1", "--output", "cat", "--quiet"]).output();
    let said = said.map(|said| String::from_utf8_lossy(&said.stdout).trim().to_owned()).unwrap_or_default();
    if said.is_empty() { said } else { format!(" The last message was:\n{said}") }
}

fn ensure_administrator() -> anyhow::Result<()> {
    ensure!(rustix::process::geteuid().is_root(), "Run this with sudo");
    Ok(())
}

fn systemctl(what: &[&str]) -> anyhow::Result<()> {
    let done = Command::new("systemctl").args(what).stdin(Stdio::null()).output().context("Couldn't run systemctl")?;
    ensure!(done.status.success(), "systemctl failed: {}", String::from_utf8_lossy(&done.stderr).trim());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_by_the_name_that_somebody_gave_it() {
        let line = |host: Option<&str>| {
            let certificates_from = LETS_ENCRYPT.into();
            let unit = unit(&Wishes { host: host.map(Into::into), secret: Some("hidden".into()), certificates_from });
            assert!(!unit.contains("hidden"), "everybody on the server can read this");
            unit.lines().find(|line| line.starts_with("ExecStart=")).unwrap().to_owned()
        };
        assert!(line(None).ends_with("--data /var/lib/private-home-hub-relay"));
        assert!(line(Some("relay.example.com")).ends_with(r#" --host "relay.example.com""#));
    }
}
