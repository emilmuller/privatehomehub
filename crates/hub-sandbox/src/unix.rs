//! What Linux and macOS have in common.

use std::{io, process::Stdio};

use tokio::process::Command;

use crate::{Program, Running};

pub struct Child(tokio::process::Child);

/// Everything but where it may go.
pub fn prepared(mut command: Command, program: &Program) -> Command {
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("LANG", if cfg!(target_os = "macos") { "en_US.UTF-8" } else { "C.UTF-8" })
        .envs(program.envs.iter().map(|(name, value)| (name, value)))
        .current_dir(&program.folder)
        .stdin(if program.has_stdin { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    command
}

pub fn started(mut command: Command) -> io::Result<Running> {
    let mut child = command.spawn()?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    Ok(Running {
        stdin: stdin.map(|stdin| Box::new(stdin) as _),
        stdout: stdout.map(|out| Box::new(out) as _),
        stderr: stderr.map(|out| Box::new(out) as _),
        child: Child(child),
    })
}

impl Child {
    pub async fn end(&mut self) -> Option<i32> {
        self.0.wait().await.ok()?.code()
    }

    pub fn stop(&mut self) {
        // The group has the number of its first process, which nobody else gets before that one was waited for.
        if let Some(group) = self.0.id() {
            // SAFETY: It only sends a signal.
            #[allow(unsafe_code)]
            unsafe {
                libc::kill(-(group as libc::pid_t), libc::SIGKILL)
            };
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.stop();
    }
}
