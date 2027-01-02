use std::{
    fs,
    io::{self, Write},
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use sqlx::postgres::{PgConnectOptions, PgSslMode};
use tokio::{io::AsyncReadExt, net::TcpStream, process::Command};

use crate::install;

const ADMIN: &str = "hub_admin";
/// How PostgreSQL makes long values smaller. Left alone, it takes lz4 where it was built with that, and a hub from
/// Windows could not be restored on a computer with Linux. This one is part of every PostgreSQL.
const COMPRESSION: &str = "pglz";

/// How long the hub keeps the connection on which it hears that PostgreSQL has ended. PostgreSQL itself closes one that says
/// nothing after a minute, and writes a complaint into its log.
const LISTENS: Duration = Duration::from_secs(50);
/// Before it looks again whether PostgreSQL is there.
const PAUSE: Duration = Duration::from_millis(200);
/// Before it tries again to start one that couldn't.
const LATER: Duration = Duration::from_secs(5);

/// How long the processes of a PostgreSQL may take to end after the first of them was ended by force.
const OTHERS_END: Duration = Duration::from_secs(60);

/// The number of the process of the PostgreSQL that uses this folder. All others that it has are its children.
pub fn process_in(folder: &Path) -> Option<u32> {
    let mut files = fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path().join("postmaster.pid"));
    files.find_map(|file| fs::read_to_string(file).ok()?.lines().next()?.trim().parse().ok())
}

/// A running PostgreSQL that belongs to this hub.
#[derive(Clone)]
pub struct Engine {
    home: PathBuf,
    data: PathBuf,
    admin: PgConnectOptions,
    stops: bool,
}

impl Engine {
    /// Installs and prepares PostgreSQL if needed and starts it. When another process of this hub already runs it, that
    /// one is used.
    ///
    /// `password` protects the database from other people on this computer and must stay the same between starts.
    /// `programs` is a folder with the programs of a PostgreSQL 19 to use instead of downloading it.
    pub async fn start(folder: &Path, programs: Option<&Path>, password: &str) -> anyhow::Result<Self> {
        let mut engine = Self::at(folder, Self::install(folder, programs).await?);
        if !engine.has_data() {
            engine.initialize(password).await?;
        }
        let port = match engine.running_port().await? {
            Some(port) => port,
            None => engine.launch("").await?,
        };
        engine.admin = Self::administrator(port, password);
        Ok(engine)
    }

    /// One that nobody has started yet. Its programs are in `home`.
    pub(crate) fn at(folder: &Path, home: PathBuf) -> Self {
        let major = install::VERSION.split('.').next().unwrap_or_default();
        let data = folder.join(format!("data-{major}"));
        Self { home, data, admin: PgConnectOptions::new_without_pgpass(), stops: false }
    }

    pub(crate) fn has_data(&self) -> bool {
        self.data.join("PG_VERSION").exists()
    }

    pub(crate) fn administrator(port: u16, password: &str) -> PgConnectOptions {
        PgConnectOptions::new_without_pgpass()
            .host("127.0.0.1")
            .port(port)
            .username(ADMIN)
            .password(password)
            .ssl_mode(PgSslMode::Disable) // The connection never leaves this computer.
            .database("postgres")
    }

    /// Where the programs are that [`start`](Self::start) uses. Downloads them if they aren't there yet.
    pub async fn install(folder: &Path, programs: Option<&Path>) -> anyhow::Result<PathBuf> {
        fs::create_dir_all(folder)?;
        match programs {
            Some(programs) => Ok(programs.to_owned()),
            None => install::ensure_installed(&folder.join("programs")).await,
        }
    }

    /// Connection settings of the administrator, for creating databases only.
    pub fn admin(&self) -> &PgConnectOptions {
        &self.admin
    }

    pub fn snapshots(&self) -> crate::Snapshots {
        crate::Snapshots { admin: self.admin.clone(), data: self.data.clone(), programs: self.home.clone() }
    }

    /// Makes [`stop`](Self::stop) work even if another process started PostgreSQL. For the hub itself, which is the last
    /// one to need it.
    pub fn take_charge(&mut self) {
        self.stops = true;
    }

    /// Starts PostgreSQL again whenever it has ended by itself, for as long as this runs. A small device that has run out
    /// of memory ends whatever takes the most of it, and without this, nothing would work until somebody restarts the hub.
    pub async fn keep_running(self) {
        loop {
            if let Ok(mut line) = TcpStream::connect((Ipv4Addr::LOCALHOST, self.admin.get_port())).await {
                // Nothing ever comes on it, except its end. The system closes it together with PostgreSQL, so everybody who
                // waits for the database gets it back soon, and nobody has to ask every few seconds.
                let _ = tokio::time::timeout(LISTENS, line.read(&mut [0])).await;
                drop(line);
                tokio::time::sleep(PAUSE).await;
                continue;
            }
            let begins_again = async {
                if self.running_port().await?.is_none() {
                    tracing::error!("PostgreSQL has ended by itself. It begins again");
                    // Everybody who uses it knows its port, so its settings stay as they are.
                    self.begin().await?;
                }
                anyhow::Ok(())
            };
            if let Err(error) = begins_again.await {
                tracing::error!("PostgreSQL is gone: {error:#}");
                tokio::time::sleep(LATER).await;
            }
        }
    }

    /// Ends PostgreSQL without waiting for it, for somebody who throws away its files.
    pub(crate) fn abandon(&self) {
        let mut command = self.command("pg_ctl");
        command.args(["stop", "--mode=immediate", "--no-wait", "--pgdata"]).arg(&self.data);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Err(error) = command.as_std_mut().spawn() {
            tracing::warn!("PostgreSQL still runs in {}: {error}", self.data.display());
        }
    }

    /// Stops PostgreSQL if this process started it, or took charge of it.
    pub async fn stop(self) -> anyhow::Result<()> {
        if self.stops {
            let stopped = self.pg_ctl(&["stop", "--mode=fast", "--wait", "--timeout=60"]).await;
            // A system that stops everything at once asks PostgreSQL itself as well, and then it can be gone first.
            if stopped.is_err() && self.pg_ctl(&["status"]).await.is_ok() {
                return stopped;
            }
        }
        Ok(())
    }

    /// Ends whatever PostgreSQL still runs in this folder, also one of another version. Afterwards its files can be moved.
    /// Nothing is lost, but the next start takes longer.
    pub async fn halt(folder: &Path, programs: Option<&Path>) -> anyhow::Result<()> {
        let Ok(entries) = fs::read_dir(folder) else { return Ok(()) };
        for data in entries.flatten().map(|entry| entry.path()).filter(|path| path.join("postmaster.pid").exists()) {
            let version = fs::read_to_string(data.join("PG_VERSION"))?;
            let home = match programs {
                Some(programs) => programs.to_owned(),
                None => install::installed(&folder.join("programs"), version.trim())
                    .with_context(|| format!("PostgreSQL {} is not here any more", version.trim()))?,
            };
            let engine = Self { home, data, admin: PgConnectOptions::new_without_pgpass(), stops: false };
            if engine.running_port().await?.is_some() {
                engine.pg_ctl(&["stop", "--mode=immediate", "--wait", "--timeout=60"]).await?;
            }
        }
        Ok(())
    }

    async fn initialize(&self, password: &str) -> anyhow::Result<()> {
        tracing::info!("Creating the database");
        // Left over from an attempt that was interrupted. There is no PG_VERSION, so it never held any data.
        if self.data.exists() {
            fs::remove_dir_all(&self.data)?;
        }
        let parent = self.data.parent().context("the data folder has a parent")?;
        let mut password_file = tempfile::NamedTempFile::new_in(parent)?;
        password_file.write_all(password.as_bytes())?;
        password_file.flush()?;

        let staging = self.data.with_extension("new");
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        let output = self
            .command("initdb")
            .arg("--pgdata")
            .arg(&staging)
            .args(["--username", ADMIN, "--auth=scram-sha-256", "--data-checksums", "--no-instructions"])
            // Sorting rules that are part of PostgreSQL. The ones from the operating system change with updates, which
            // damages indexes, and some Windows languages have names that PostgreSQL cannot handle.
            .args(["--encoding=UTF8", "--locale=C", "--locale-provider=builtin", "--builtin-locale=C.UTF-8"])
            .args(["--set", &format!("default_toast_compression={COMPRESSION}")])
            .arg("--pwfile")
            .arg(password_file.path())
            .output()
            .await
            .context("initdb could not be started")?;
        if !output.status.success() {
            bail!("the database could not be created: {}", String::from_utf8_lossy(&output.stderr).trim());
        }
        fs::rename(&staging, &self.data)?;
        Ok(())
    }

    /// What `more` says counts more than the usual settings.
    pub(crate) async fn launch(&mut self, more: &str) -> anyhow::Result<u16> {
        let mut attempts = 1;
        loop {
            let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port();
            self.configure(port, more)?;
            match self.begin().await {
                Ok(()) => {
                    self.stops = true;
                    return Ok(port);
                }
                // Between the two, somebody else on this computer can get the port.
                Err(error) if attempts < 5 && TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err() => {
                    tracing::warn!("Another program took the port of PostgreSQL, so it gets a new one: {error:#}");
                    attempts += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn configure(&self, port: u16, more: &str) -> io::Result<()> {
        // track_activities would show statements to everyone with the same role. The AIs of all people share the one of
        // the home database, and a statement can contain something private.
        // This replaces what initdb has written for the computer it ran on. After a restore, that may have been another
        // one with another system, and PostgreSQL would not start here.
        let config = format!(
            "# Written by Private Home Hub at every start\n\
             listen_addresses = '127.0.0.1'\n\
             port = {port}\n\
             unix_socket_directories = ''\n\
             max_connections = 400\n\
             track_activities = off\n\
             shared_buffers = '256MB'\n\
             lc_messages = 'C'\n\
             default_text_search_config = 'pg_catalog.english'\n\
             default_toast_compression = '{COMPRESSION}'\n\
             password_encryption = 'scram-sha-256'\n\
             {more}"
        );
        fs::write(self.data.join("postgresql.conf"), config)
    }

    async fn begin(&self) -> anyhow::Result<()> {
        let log = self.data.with_extension("log");
        // Checked before starting: pg_ctl appends, and the log would otherwise grow for years.
        if fs::metadata(&log).is_ok_and(|file| file.len() > 10_000_000) {
            fs::rename(&log, self.data.with_extension("old.log"))?;
        }
        let log_path = log.to_str().context("the data folder has an unusual name")?;
        let asked = Instant::now();
        loop {
            let before = fs::metadata(&log).map_or(0, |file| file.len());
            // It begins with whatever is only in its log. After a power cut or a restore, that takes a small computer minutes.
            // If it can't start, it ends at once, so nobody waits in vain.
            let begun = self.pg_ctl(&["start", "--wait", "--timeout=1800", "--log", log_path]).await;
            let Err(error) = begun else { return Ok(()) };
            let said = end_of(&log, before);
            // When only the first of its processes was ended, such as by a system without memory, the others finish what
            // they are doing. Until then, the next one doesn't touch the data.
            if said.contains("shared memory block") && said.contains("still in use") && asked.elapsed() < OTHERS_END {
                tracing::info!("The last PostgreSQL is still ending");
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
            return Err(error).with_context(|| format!("PostgreSQL did not start. The end of its log:\n{said}"));
        }
    }

    /// The port of a PostgreSQL that is already running on our data.
    async fn running_port(&self) -> anyhow::Result<Option<u16>> {
        // Of a process that no system has.
        const NOBODY: &str = "2147483647";
        if self.pg_ctl(&["status"]).await.is_err() {
            return Ok(None);
        }
        // Written by PostgreSQL itself. The first line is the number of its process and the fourth is the port.
        let path = self.data.join("postmaster.pid");
        let Ok(pid_file) = fs::read_to_string(&path) else { return Ok(None) };
        let port = pid_file.lines().nth(3).and_then(|line| line.trim().parse().ok());
        let port: u16 = port.context("PostgreSQL is running, but its port is unknown")?;
        // It listens from its first moment on.
        for _ in 0..10 {
            if TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.is_ok() {
                return Ok(Some(port));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        // After a power cut, the file is still there, and by now something else can have that number. Neither pg_ctl nor
        // PostgreSQL would notice, and the hub would never start again. The rest of the file has to stay, because with
        // it PostgreSQL makes sure that nothing else uses the data.
        tracing::warn!("PostgreSQL was not stopped properly the last time");
        let rest = pid_file.split_once('\n').map_or("", |(_, rest)| rest);
        fs::write(&path, format!("{NOBODY}\n{rest}"))?;
        Ok(None)
    }

    async fn pg_ctl(&self, arguments: &[&str]) -> anyhow::Result<()> {
        // The output must not be captured: PostgreSQL would inherit the pipe and keep us waiting until it stops.
        let status = self
            .command("pg_ctl")
            .args(arguments)
            .arg("--pgdata")
            .arg(&self.data)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(false)
            .status();
        let status = tokio::time::timeout(Duration::from_secs(1860), status)
            .await
            .context("pg_ctl did not answer")?
            .context("pg_ctl could not be started")?;
        if status.success() { Ok(()) } else { bail!("pg_ctl {} failed", arguments.first().unwrap_or(&"")) }
    }

    fn command(&self, program: &str) -> Command {
        let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        let mut command = Command::new(self.home.join("bin").join(file));
        // Settings of another PostgreSQL on this computer must not leak in.
        for name in ["PGDATA", "PGHOST", "PGPORT", "PGUSER", "PGPASSWORD", "PGDATABASE", "PGOPTIONS"] {
            command.env_remove(name);
        }
        #[cfg(windows)]
        {
            // The libraries that it needs come with the hub, for a Windows without them.
            if let Ok(this) = std::env::current_exe() {
                let others = std::env::var_os("PATH").unwrap_or_default();
                let folders = std::env::split_paths(&others).chain(this.parent().map(Into::into));
                if let Ok(path) = std::env::join_paths(folders) {
                    command.env("PATH", path);
                }
            }
            // Without a console of its own, PostgreSQL would be hit by Ctrl+C at the same moment as the hub.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
    }
}

/// What was added to a log after `before`, at most its last ten lines.
fn end_of(log: &Path, before: u64) -> String {
    let content = fs::read(log).unwrap_or_default();
    // Not always UTF-8: a system may have its own words for an error, in an encoding of its own.
    let added = String::from_utf8_lossy(content.get(before as usize..).unwrap_or(&content));
    let lines: Vec<&str> = added.lines().collect();
    lines[lines.len().saturating_sub(10)..].join("\n")
}
