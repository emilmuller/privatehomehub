//! Hubs that run as a program of their own, the way people run them.

use std::{
    env,
    ffi::OsString,
    net::SocketAddr,
    path::Path,
    process::{ExitStatus, Stdio},
};

use hub_client::protocol::HubLink;
use hub_server::{Config, Hub};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};

use super::{Folder, TestHub};

/// A hub that can go off at any moment.
pub struct Program {
    path: OsString,
    data: TempDir,
    listen: SocketAddr,
    running: Child,
}

impl Program {
    fn command(path: &OsString, data: &Path) -> Command {
        let mut command = Command::new(path);
        command.arg("--data").arg(data).env("HOMEHUB_LOG", "info,sqlx=warn");
        // Not as an argument, because an earlier version doesn't know it.
        command.env("HOMEHUB_NO_TRANSCRIPTION", "true");
        command
    }

    /// Answers when the hub is ready.
    async fn run(path: &OsString, data: &Path, listen: SocketAddr) -> Child {
        let mut command = Self::command(path, data);
        command.args([
            "--homes-only-here",
            "--guests-only-here",
            "--unlisted",
            "--no-photo-search",
            "--no-photo-reading",
            "--no-search-model",
            "--allow-local-web",
        ]);
        command.args(["--apps-listen", "127.0.0.1:0", "--web-listen", "127.0.0.1:0"]);
        command.args(["--listen", &listen.to_string()]);
        command.args(["--map", "http://127.0.0.1:9/no.pmtiles"]);
        command.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut running = command.spawn().unwrap();
        let mut log = BufReader::new(running.stderr.take().unwrap()).lines();
        let mut last = String::new();
        while !last.contains("The hub is running") {
            last = log.next_line().await.unwrap().unwrap_or_else(|| panic!("the hub did not start: {last}"));
        }
        // It has to be able to say more.
        tokio::spawn(async move {
            while let Ok(Some(line)) = log.next_line().await {
                if env::var_os("HOMEHUB_LOG").is_some() {
                    println!("other hub: {line}");
                }
            }
        });
        running
    }

    /// The version that is tested.
    pub async fn start() -> (Self, HubLink) {
        let path = option_env!("CARGO_BIN_EXE_homehub-server").expect("only the tests of hub-server have it");
        Self::start_version(path.into()).await
    }

    pub async fn start_version(path: OsString) -> (Self, HubLink) {
        let data = tempfile::tempdir().unwrap();
        let mut running = Self::run(&path, data.path(), "127.0.0.1:0".parse().unwrap()).await;
        let mut says = BufReader::new(running.stdout.take().unwrap()).lines();
        let link: HubLink = loop {
            if let Ok(link) = says.next_line().await.unwrap().unwrap().parse() {
                break link;
            }
        };
        let listen = link.addresses[0].parse().unwrap();
        (Self { path, data, listen, running }, link)
    }

    /// Nobody hears a goodbye.
    pub async fn goes_off(&mut self) {
        self.running.kill().await.unwrap();
    }

    /// The same for its database, as when the power is cut.
    pub async fn power_goes_off(&mut self) {
        self.goes_off().await;
        self.database_goes_off();
    }

    /// Only the database, as on a small device that has run out of memory.
    pub fn database_goes_off(&self) {
        let database = self.database().unwrap();
        let mut kill = match cfg!(windows) {
            true => std::process::Command::new("taskkill"),
            false => std::process::Command::new("kill"),
        };
        kill.args(if cfg!(windows) { ["/F", "/PID"] } else { ["-s", "KILL"] }).arg(database);
        assert!(kill.status().unwrap().success());
    }

    /// The number of the program that is the database, which is another one after each start.
    pub fn database(&self) -> Option<String> {
        let written = std::fs::read_to_string(self.data.path().join("postgres/data-19/postmaster.pid")).ok()?;
        written.lines().next().map(str::to_owned)
    }

    pub fn data(&self) -> &Path {
        self.data.path()
    }

    pub async fn is_back(&mut self) {
        self.running = Self::run(&self.path, self.data.path(), self.listen).await;
    }

    async fn end(&mut self) -> ExitStatus {
        assert!(Self::command(&self.path, self.data.path()).arg("stop").status().await.unwrap().success());
        self.running.wait().await.unwrap()
    }

    pub async fn stop(mut self) {
        self.end().await;
    }
}

/// The hub of the other home. It is the same version as this one, unless `HOMEHUB_OTHER_VERSION` is the path of another
/// `homehub-server`: an older one, or one that somebody has changed. So every test between two homes can also be one between
/// two versions.
pub enum OtherHub {
    /// Without a hub while it is switched off.
    Same {
        config: Box<Config>,
        running: Option<Hub>,
        folder: Folder,
    },
    Other(Program, HubLink),
}

impl OtherHub {
    pub async fn start() -> Self {
        match env::var_os("HOMEHUB_OTHER_VERSION") {
            Some(path) => {
                let (program, link) = Program::start_version(path).await;
                Self::Other(program, link)
            }
            None => {
                let TestHub { config, running, folder } = TestHub::start().await;
                Self::Same { config: config.into(), running: Some(running), folder }
            }
        }
    }

    pub fn setup_link(&self) -> HubLink {
        match self {
            Self::Same { running, .. } => running.as_ref().and_then(|running| running.setup_link.clone()).unwrap(),
            Self::Other(_, link) => link.clone(),
        }
    }

    pub fn address(&self) -> SocketAddr {
        match self {
            Self::Same { config, running, .. } => running.as_ref().map_or(config.listen, |running| running.address),
            Self::Other(program, _) => program.listen,
        }
    }

    /// The hub itself, if it is not a program of its own, to have it ask for something that no app would.
    pub fn hub(&self) -> Option<&Hub> {
        match self {
            Self::Same { running, .. } => running.as_ref(),
            Self::Other(..) => None,
        }
    }

    /// Where it keeps everything.
    pub fn folder(&self) -> &Path {
        match self {
            Self::Same { folder, .. } => folder.path(),
            Self::Other(program, _) => program.data.path(),
        }
    }

    pub async fn switch_off(&mut self) {
        match self {
            Self::Same { config, running, .. } => {
                let running = running.take().unwrap();
                config.listen = running.address;
                running.stop().await.unwrap();
            }
            Self::Other(program, _) => drop(program.end().await),
        }
    }

    pub async fn switch_on(&mut self) {
        match self {
            Self::Same { config, running, .. } => *running = Some(Hub::start(config).await.unwrap()),
            Self::Other(program, _) => program.is_back().await,
        }
    }

    pub async fn stop(mut self) {
        self.switch_off().await;
    }
}
