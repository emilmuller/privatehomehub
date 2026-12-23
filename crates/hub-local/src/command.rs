//! Running a command.

use std::{path::Path, process::Stdio, sync::Arc, time::Duration};

use hub_client::protocol::ai::computer::Program;
#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
use process_wrap::tokio::{ChildWrapper, CommandWrap};
#[cfg(windows)]
use process_wrap::tokio::{CreationFlags, JobObject};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::Mutex,
};

use crate::Outcome;

const USUAL: u64 = 120;
const LONGEST: u64 = 3600;
/// Of long outputs the beginning and the end are kept, because that is where the reasons are.
const KEPT: usize = 15_000;

/// Both outputs in the order in which they came.
#[derive(Default)]
struct Printed {
    start: Vec<u8>,
    end: Vec<u8>,
    left_out: usize,
}

impl Printed {
    fn add(&mut self, bytes: &[u8]) {
        let room = KEPT.saturating_sub(self.start.len()).min(bytes.len());
        self.start.extend_from_slice(&bytes[..room]);
        self.end.extend_from_slice(&bytes[room..]);
        let over = self.end.len().saturating_sub(KEPT);
        self.end.drain(..over);
        self.left_out += over;
    }

    fn text(&self) -> String {
        let (start, end) = (String::from_utf8_lossy(&self.start), String::from_utf8_lossy(&self.end));
        match self.left_out {
            0 => String::from_utf8_lossy(&[&self.start[..], &self.end[..]].concat()).into_owned(),
            bytes => format!("{start}\n[… {bytes} bytes left out …]\n{end}"),
        }
    }
}

async fn collect(from: Option<impl AsyncRead + Unpin>, printed: Arc<Mutex<Printed>>) {
    let Some(mut from) = from else { return };
    let mut buffer = vec![0; 16 * 1024];
    while let Ok(count @ 1..) = from.read(&mut buffer).await {
        printed.lock().await.add(&buffer[..count]);
    }
}

pub async fn run(folder: &Path, input: Program) -> Outcome {
    #[cfg(windows)]
    let mut command = {
        // On lines of their own, so that messages about mistakes only show what the AI wrote. PowerShell would turn
        // every code of another program into 1.
        let script = format!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n{}\n\
             if (-not $?) {{ if ($LASTEXITCODE) {{ exit $LASTEXITCODE }}; exit 1 }}; exit 0",
            input.command
        );
        let mut command = Command::new("powershell.exe");
        command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        command
    };
    #[cfg(unix)]
    let mut command = {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &input.command]);
        command
    };
    command.current_dir(folder).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut command = CommandWrap::from(command);
    #[cfg(windows)]
    command.wrap(CreationFlags(0x0800_0000)).wrap(JobObject); // No window flashes up.
    #[cfg(unix)]
    command.wrap(ProcessGroup::leader());
    let child = command.spawn().map_err(|error| format!("The command could not be started: {error}"))?;
    let mut family = Family { child, may_stay: false };
    let child = &mut family.child;

    let printed = Arc::<Mutex<Printed>>::default();
    let seconds = input.seconds.unwrap_or(USUAL).clamp(1, LONGEST);
    let reading = futures::future::join(
        collect(child.stdout().take(), printed.clone()),
        collect(child.stderr().take(), printed.clone()),
    );
    // The command itself. The wrapper around it would wait for everything it has started.
    let child = child.inner_mut();
    let done = tokio::time::timeout(Duration::from_secs(seconds), async {
        // Something that keeps running in the background can keep the output open forever.
        let mut reading = std::pin::pin!(reading);
        tokio::select! {
            _ = &mut reading => child.wait().await,
            status = child.wait() => {
                let _ = tokio::time::timeout(Duration::from_millis(500), &mut reading).await;
                status
            }
        }
    })
    .await;
    let text = |printed: &Printed| printed.text();
    match done {
        Err(_) => {
            drop(family);
            let text = text(&*printed.lock().await);
            Err(format!("{text}\n[It took too long and was stopped after {seconds} seconds]"))
        }
        Ok(Err(error)) => Err(error.to_string()),
        Ok(Ok(status)) => {
            // What it left running on purpose, such as a server, may stay.
            family.may_stay = true;
            let text = text(&*printed.lock().await);
            match status.code() {
                Some(0) if text.trim().is_empty() => Ok("Done, without any output".into()),
                Some(0) => Ok(text),
                Some(code) => Err(format!("{text}\n[It ended with code {code}]")),
                None => Err(format!("{text}\n[It was stopped]")),
            }
        }
    }
}

/// A command and all programs it has started, also those whose starter is gone. They end together when somebody stops
/// the AI.
struct Family {
    child: Box<dyn ChildWrapper>,
    may_stay: bool,
}

impl Drop for Family {
    fn drop(&mut self) {
        if !self.may_stay {
            let _ = self.child.start_kill();
        }
    }
}
