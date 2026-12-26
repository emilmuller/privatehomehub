//! A program that runs, however it was started: in the shell, or in a sandbox.

use std::{any::Any, io, process::Stdio};

#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
#[cfg(windows)]
use process_wrap::tokio::{CreationFlags, JobObject};
use tokio::process::Command;

pub use hub_sandbox::{Input, Output};

/// For Windows, so that no window flashes up.
#[cfg(windows)]
pub const NO_WINDOW: u32 = 0x0800_0000;

/// Whatever has to be there until a program is over, such as its folder for temporary files.
pub type Needed = Box<dyn Any + Send>;

pub struct Process {
    pub stdin: Option<Input>,
    pub stdout: Option<Output>,
    pub stderr: Option<Output>,
    running: Running,
    _needed: Option<Needed>,
}

enum Running {
    Free(Box<dyn ChildWrapper>),
    InSandbox(hub_sandbox::Running),
}

impl Process {
    /// With `goes_with_app`, it ends together with this app, even when that ends without a goodbye.
    pub fn start(mut command: Command, goes_with_app: bool, needed: Option<Needed>) -> io::Result<Self> {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut command = CommandWrap::from(command);
        #[cfg(windows)]
        command.wrap(CreationFlags(NO_WINDOW));
        if goes_with_app {
            command.wrap(KillOnDrop);
        }
        #[cfg(windows)]
        command.wrap(JobObject);
        #[cfg(unix)]
        command.wrap(ProcessGroup::leader());
        let mut child = command.spawn()?;
        Ok(Self {
            stdin: child.stdin().take().map(|stdin| Box::new(stdin) as _),
            stdout: child.stdout().take().map(|out| Box::new(out) as _),
            stderr: child.stderr().take().map(|out| Box::new(out) as _),
            running: Running::Free(child),
            _needed: needed,
        })
    }

    /// Always ends together with this app.
    pub fn start_in_sandbox(program: &hub_sandbox::Program, needed: Option<Needed>) -> io::Result<Self> {
        let mut running = program.start()?;
        Ok(Self {
            stdin: running.stdin.take(),
            stdout: running.stdout.take(),
            stderr: running.stderr.take(),
            running: Running::InSandbox(running),
            _needed: needed,
        })
    }

    /// Waits for the program itself, not for what it leaves running. Nothing when something has stopped it.
    pub async fn end(&mut self) -> Option<i32> {
        match &mut self.running {
            Running::Free(child) => child.inner_mut().wait().await.ok()?.code(),
            Running::InSandbox(running) => running.end().await,
        }
    }

    /// Ends it, together with everything it has started.
    pub fn stop(&mut self) {
        match &mut self.running {
            Running::Free(child) => drop(child.start_kill()),
            Running::InSandbox(running) => running.stop(),
        }
    }
}
