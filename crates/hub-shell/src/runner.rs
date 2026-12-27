//! Starts commands, in a sandbox or without one.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};

use hub_sandbox::Program;

use crate::{
    git::{Repository, kept_in},
    home::{self, Home},
    person::Person,
    places::readable,
    process::Process,
    proxy::Proxy,
    shell::{Line, Shell},
};

/// Says a line to whoever watches a command, and to the AI.
pub type Tell = Arc<dyn Fn(&str) + Send + Sync>;

/// Whether commands can run in a sandbox on this computer.
pub fn has_sandbox() -> bool {
    hub_sandbox::is_possible_for_commands()
}

/// A command to start.
#[derive(Debug, Clone, Default)]
pub struct Order {
    pub folder: PathBuf,
    pub text: String,
    /// Whether it only reaches its folder, see the [crate](crate).
    pub in_sandbox: bool,
    /// What it reaches from there besides packages, code and the servers on this computer.
    pub hosts: Vec<String>,
    /// Other folders that it reads from there.
    pub reads: Vec<PathBuf>,
    /// Other folders that it changes from there.
    pub writes: Vec<PathBuf>,
    /// Whether somebody writes something to it.
    pub has_stdin: bool,
    /// Whether it ends together with this app. One in a sandbox always does.
    pub goes_with_app: bool,
}

pub struct Runner {
    /// For what commands keep in a sandbox.
    own: PathBuf,
    /// Where everything of somebody is who only borrows this computer. Nothing for the person whose computer it is.
    space: Option<PathBuf>,
    #[cfg(windows)]
    bash: Arc<crate::bash::Bash>,
}

impl Runner {
    /// Everybody who uses this computer can share what is in `tools`. What is in `own` is only for one of them.
    #[cfg_attr(unix, allow(unused_variables))]
    pub fn new(tools: PathBuf, own: PathBuf) -> Self {
        let place = own.clone();
        std::thread::spawn(move || home::tidy(&place));
        Self {
            own,
            space: None,
            #[cfg(windows)]
            bash: Arc::new(crate::bash::Bash::new(tools.join("git-bash"))),
        }
    }

    /// Runs commands for somebody who only borrows this computer. They always run in a sandbox and use the programs that
    /// are installed, but know nothing of the person here. All folders are in `space`, and what they keep is in `own`.
    pub fn for_somebody_else(&self, own: PathBuf, space: PathBuf) -> Self {
        let place = own.clone();
        std::thread::spawn(move || home::tidy(&place));
        Self {
            own,
            space: Some(space),
            #[cfg(windows)]
            bash: self.bash.clone(),
        }
    }

    /// The error is for the AI and for people.
    pub async fn start(&self, order: Order, tell: Tell) -> Result<Process, String> {
        if let Some(space) = &self.space {
            if !order.in_sandbox {
                return Err("This computer belongs to someone else, so commands only run in the sandbox".into());
            }
            if order.reads.iter().chain(&order.writes).any(|other| !other.starts_with(space)) {
                return Err("This computer belongs to someone else, so commands only reach your own folders".into());
            }
        }
        let shell = self.shell(order.in_sandbox, &tell).await?;
        let cannot = |error: io::Error| format!("The command couldn't be started: {error}");
        if !order.in_sandbox {
            let mut command = shell.command(&order.text);
            command.current_dir(&order.folder);
            command.stdin(if order.has_stdin { Stdio::piped() } else { Stdio::null() });
            return Process::start(command, order.goes_with_app, None).map_err(cannot);
        }
        let proxy = Proxy::open(&order.hosts, tell).await.map_err(cannot)?;
        let (own, space, port) = (self.own.clone(), self.space.clone(), proxy.port);
        // It looks at many folders, and asks git for something.
        let prepare = move || prepared(&order, shell.line(&order.text), &own, space.as_deref(), port);
        let program = tokio::task::spawn_blocking(prepare).await.map_err(|error| error.to_string())?.map_err(cannot)?;
        Process::start_in_sandbox(&program, Some(Box::new(proxy))).map_err(cannot)
    }

    #[cfg(unix)]
    async fn shell(&self, _in_sandbox: bool, _tell: &Tell) -> Result<Shell, String> {
        Ok(Shell::here())
    }

    #[cfg(windows)]
    async fn shell(&self, in_sandbox: bool, tell: &Tell) -> Result<Shell, String> {
        if in_sandbox {
            return self.bash.for_sandbox(tell).await.map(Shell::Bash);
        }
        match Shell::here() {
            Shell::Bash(bash) => Ok(Shell::Bash(bash)),
            // The AI writes for the one that there is in the sandbox.
            _ if has_sandbox() => self.bash.own(tell).await.map(Shell::Bash),
            shell => Ok(shell),
        }
    }
}

fn prepared(order: &Order, line: Line, own: &Path, space: Option<&Path>, port: u16) -> io::Result<Program> {
    let folder = &order.folder;
    let person = if space.is_some() { Person::here().unnamed() } else { Person::here() };
    let mut repository = Repository::around(folder, &person);
    let home = Home::of(folder, own)?;
    let name = match space {
        None => {
            home.set_up_git(folder, &person)?;
            "PrivateHomeHub.Commands".into()
        }
        Some(space) => {
            // A repository around the space is that of the person here.
            let is_theirs = |place: &PathBuf| place.starts_with(space);
            for places in [&mut repository.reads, &mut repository.writes, &mut repository.keeps] {
                places.retain(is_theirs);
            }
            // Windows lets all programs with one name into the folders of each of them.
            let name = blake3::hash(space.as_os_str().as_encoded_bytes()).to_hex();
            format!("PrivateHomeHub.Lent.{}", &name[..16])
        }
    };
    let mut reads = readable(&person);
    reads.extend(repository.reads);
    // The shell itself, with all that belongs to it.
    if cfg!(windows) {
        reads.extend(line.file.ancestors().nth(2).map(ToOwned::to_owned));
    }
    let mut writes = vec![folder.clone(), home.place.clone(), home.downloads.clone()];
    if !home.temp().starts_with(&home.place) {
        writes.push(home.temp());
    }
    writes.extend(repository.writes);
    let mut keeps = repository.keeps;
    // Somebody has allowed those, but what is in there next to it may be the keys to everything they have.
    reads.extend(order.reads.iter().filter(|other| !person.is_personal(other)).cloned());
    for other in &order.writes {
        if person.is_personal(other) {
            return Err(io::Error::other(format!(
                "{} holds more of the person than a command in the sandbox gets. Name a folder in it",
                other.display()
            )));
        }
        writes.push(other.clone());
        keeps.extend(kept_in(other));
    }
    keeps.extend(home.settings_among_downloads());
    let mut envs: Vec<(OsString, OsString)> = home.variables(&person, port);
    envs.extend(line.variables);
    Ok(Program {
        name,
        file: line.file,
        args: line.args,
        envs,
        folder: folder.clone(),
        reads,
        writes,
        keeps,
        has_localhost: true,
        has_stdin: order.has_stdin,
        makes_no_links: space.is_some(),
        most_memory: None,
    })
}
