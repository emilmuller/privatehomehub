//! Runs a program that can only reach what it is given: some files to read, some folders to change, and what every program
//! needs of the system. It sees nothing else of the person, has no network, and cannot touch other programs. So code that
//! the AI has written can run without a question.
//!
//! Commands need more than a script: their own folders for what they download, and servers on this computer, such as a
//! proxy that decides what they reach on the internet. Not every system can do that, see [`is_possible_for_commands`].
//!
//! Each system has its own way: a process security environment or an AppContainer on Windows, Seatbelt on macOS, Landlock
//! and seccomp on Linux. None of them needs an administrator.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod system;
#[cfg(windows)]
#[path = "windows/mod.rs"]
mod system;
#[cfg(unix)]
mod unix;

use std::{ffi::OsString, io, path::PathBuf};

use tokio::io::{AsyncRead, AsyncWrite};

#[derive(Debug, Clone, Default)]
pub struct Program {
    /// Programs with the same name can reach what the others were given. Only Windows remembers that.
    pub name: String,
    /// The complete path.
    pub file: PathBuf,
    pub args: Vec<OsString>,
    /// Nothing else comes from the app, because there may be keys among it.
    pub envs: Vec<(OsString, OsString)>,
    /// Where it starts.
    pub folder: PathBuf,
    /// What it can read, besides the system. The program itself has to be in here or belong to the system.
    pub reads: Vec<PathBuf>,
    /// Folders in which it can read and change everything.
    pub writes: Vec<PathBuf>,
    /// What is in those folders and stays as it is, where it is.
    pub keeps: Vec<PathBuf>,
    /// Whether it reaches the servers on this computer, and everybody on this computer reaches its own. It never reaches
    /// another one.
    pub has_localhost: bool,
    /// Whether somebody writes something to it.
    pub has_stdin: bool,
    /// Whether it can make no links to somewhere else. Whoever reads its files later without a sandbox would follow them.
    /// On Windows it never can.
    pub makes_no_links: bool,
    /// How much memory it gets, in bytes, where others need this computer more than it does. Then it also has to wait for
    /// them. macOS only does the second one.
    pub most_memory: Option<u64>,
}

pub type Input = Box<dyn AsyncWrite + Send + Unpin>;
pub type Output = Box<dyn AsyncRead + Send + Unpin>;

/// Ends when it is dropped.
pub struct Running {
    /// Nothing without [`Program::has_stdin`].
    pub stdin: Option<Input>,
    /// What it prints. There only the first time.
    pub stdout: Option<Output>,
    pub stderr: Option<Output>,
    child: system::Child,
}

/// Whether this computer can do that.
pub fn is_possible() -> bool {
    system::is_possible()
}

/// Whether it can also do it for programs that keep something or reach servers on this computer.
pub fn is_possible_for_commands() -> bool {
    system::is_possible_for_commands()
}

impl Program {
    /// Has to be called where Tokio runs.
    pub fn start(&self) -> io::Result<Running> {
        system::start(self)
    }
}

impl Running {
    /// Waits until the program itself is over. Nothing if something has ended it from outside.
    pub async fn end(&mut self) -> Option<i32> {
        self.child.end().await
    }

    /// Ends it, together with everything it has started.
    pub fn stop(&mut self) {
        self.child.stop();
    }
}
