//! A program that runs, however it was started: in the shell, or in a sandbox.

use std::{io, process::Stdio};

#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
#[cfg(windows)]
use process_wrap::tokio::{CreationFlags, JobObject};
use tempfile::TempDir;
use tokio::{
    io::AsyncRead,
    process::{ChildStdin, Command},
};

/// For Windows, so that no window flashes up.
#[cfg(windows)]
pub const NO_WINDOW: u32 = 0x0800_0000;

pub type Output = Box<dyn AsyncRead + Send + Unpin>;

pub struct Process {
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<Output>,
    pub stderr: Option<Output>,
    running: Running,
    /// Has to be there until it is over.
    _home: Option<TempDir>,
}

enum Running {
    Free(Box<dyn ChildWrapper>),
    InSandbox(hub_sandbox::Running),
}

impl Process {
    /// With `goes_with_app`, it ends together with this app, even when that ends without a goodbye.
    pub fn start(mut command: Command, goes_with_app: bool, home: Option<TempDir>) -> io::Result<Self> {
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
            stdin: child.stdin().take(),
            stdout: child.stdout().take().map(|out| Box::new(out) as _),
            stderr: child.stderr().take().map(|out| Box::new(out) as _),
            running: Running::Free(child),
            _home: home,
        })
    }

    pub fn start_in_sandbox(program: &hub_sandbox::Program, home: TempDir) -> io::Result<Self> {
        let mut running = program.start()?;
        let (stdout, stderr) = (running.stdout.take(), running.stderr.take());
        #[cfg(windows)]
        let stderr = stderr.map(without_warning);
        Ok(Self { stdin: None, stdout, stderr, running: Running::InSandbox(running), _home: Some(home) })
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

/// Python says on Windows that it cannot see where it really is. That is how it should be in a sandbox.
#[cfg(windows)]
fn without_warning(from: Output) -> Output {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    const WARNING: &[u8] = b"Failed to find real location of ";
    let (mut to, rest) = tokio::io::duplex(16 * 1024);
    tokio::spawn(async move {
        let (mut from, mut line) = (BufReader::new(from), Vec::new());
        from.read_until(b'\n', &mut line).await?;
        if !line.starts_with(WARNING) {
            to.write_all(&line).await?;
        }
        tokio::io::copy(&mut from, &mut to).await
    });
    Box::new(rest)
}
