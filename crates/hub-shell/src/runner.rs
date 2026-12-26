//! Starts commands, in a sandbox or without one.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};

use hub_sandbox::{Network, Program};

use crate::{
    git::Repository,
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
    /// What it reaches from there besides packages and code: hosts on the internet, or `localhost:5432` for a server on
    /// this computer.
    pub hosts: Vec<String>,
    /// Whether somebody writes something to it.
    pub has_stdin: bool,
    /// Whether it ends together with this app. One in a sandbox always does.
    pub goes_with_app: bool,
}

pub struct Runner {
    /// For what commands keep in a sandbox.
    own: PathBuf,
    #[cfg(windows)]
    bash: crate::bash::Bash,
}

impl Runner {
    /// Everybody who uses this computer can share what is in `tools`. What is in `own` is only for one of them.
    #[cfg_attr(unix, allow(unused_variables))]
    pub fn new(tools: PathBuf, own: PathBuf) -> Self {
        let place = own.clone();
        std::thread::spawn(move || home::tidy(&place));
        Self {
            own,
            #[cfg(windows)]
            bash: crate::bash::Bash::new(tools.join("git-bash")),
        }
    }

    /// The error is for the AI and for people.
    pub async fn start(&self, order: Order, tell: Tell) -> Result<Process, String> {
        let shell = self.shell(order.in_sandbox, &tell).await?;
        let cannot = |error: io::Error| format!("The command couldn't be started: {error}");
        if !order.in_sandbox {
            let mut command = shell.command(&order.text);
            command.current_dir(&order.folder);
            command.stdin(if order.has_stdin { Stdio::piped() } else { Stdio::null() });
            return Process::start(command, order.goes_with_app, None).map_err(cannot);
        }
        let (here, internet): (Vec<_>, Vec<_>) = order.hosts.iter().partition(|host| port_here(host).is_some());
        let internet: Vec<_> = internet.into_iter().cloned().collect();
        let proxy = Proxy::open(&internet, tell).await.map_err(cannot)?;
        let ports = here.into_iter().filter_map(|host| port_here(host)).chain([proxy.port]).collect();
        let (own, port) = (self.own.clone(), proxy.port);
        // It looks at many folders, and asks git for something.
        let prepare = move || prepared(&order, shell.line(&order.text), &own, port);
        let mut program =
            tokio::task::spawn_blocking(prepare).await.map_err(|error| error.to_string())?.map_err(cannot)?;
        program.network = Some(Network { ports });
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

/// The port of a server on this computer, for something like `localhost:5432`.
fn port_here(host: &str) -> Option<u16> {
    let host = host.trim();
    let (name, port) = host.strip_prefix("http://").unwrap_or(host).trim_end_matches('/').rsplit_once(':')?;
    ["localhost", "127.0.0.1", "[::1]"].contains(&name).then(|| port.parse().ok())?
}

fn prepared(order: &Order, line: Line, own: &Path, port: u16) -> io::Result<Program> {
    let person = Person::here();
    let folder = &order.folder;
    let repository = Repository::around(folder, &person);
    let home = Home::of(folder, own)?;
    home.set_up_git(folder, &person)?;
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
    keeps.extend(home.settings_among_downloads());
    let mut envs: Vec<(OsString, OsString)> = home.variables(&person, port);
    envs.extend(line.variables);
    Ok(Program {
        name: "PrivateHomeHub.Commands".into(),
        file: line.file,
        args: line.args,
        envs,
        folder: folder.clone(),
        reads,
        writes,
        keeps,
        network: None,
        has_stdin: order.has_stdin,
    })
}

#[cfg(test)]
mod tests {
    use super::port_here;

    #[test]
    fn servers_on_this_computer_are_known_by_their_port() {
        assert_eq!(port_here("localhost:5432"), Some(5432));
        assert_eq!(port_here("http://127.0.0.1:80/"), Some(80));
        assert_eq!(port_here("[::1]:3000"), Some(3000));
        assert_eq!((port_here("localhost"), port_here("example.com:80"), port_here("localhost:x")), (None, None, None));
    }
}
