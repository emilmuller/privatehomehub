use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use jiff::Timestamp;
use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::{sleep, timeout},
};

/// How long the program gets to leave the Tailscale network.
const GOODBYE: Duration = Duration::from_secs(15);
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// The longest name that a device can have on the internet.
const LONGEST_NAME: usize = 63;

/// How far somebody is with Tailscale. The same as `status` in `helper/funnel.go`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum FunnelState {
    #[default]
    Starting,
    /// Somebody has to sign in to Tailscale on this page.
    SignIn {
        url: String,
    },
    /// An administrator of the Tailscale network has to approve new devices.
    Approve {
        url: String,
    },
    /// Somebody has to allow Funnel for the Tailscale network.
    Allow {
        url: String,
    },
    /// Tailscale is asking for the certificate of the address.
    Certificate {
        address: String,
    },
    /// The internet gets to the hub.
    Open {
        address: String,
        /// When somebody has to sign in to Tailscale again.
        #[serde(default)]
        expires: Option<Timestamp>,
    },
    Failed {
        error: String,
    },
}

/// Leads the internet to the hub with Tailscale Funnel, for as long as this exists.
pub struct Funnel {
    state: watch::Receiver<FunnelState>,
    forget: mpsc::Sender<oneshot::Sender<()>>,
    work: JoinHandle<()>,
}

struct Start {
    program: PathBuf,
    folder: PathBuf,
    name: String,
    to: String,
}

impl Funnel {
    /// `program` is what `helper/` is built to, and keeps in `folder` which device of the Tailscale network it is. `name`
    /// becomes the first part of the address. `to` is the address of the hub on this computer.
    pub fn start(program: PathBuf, folder: PathBuf, name: String, to: String) -> Self {
        let (say, state) = watch::channel(FunnelState::default());
        let (forget, wants_to_go) = mpsc::channel(1);
        let work = tokio::spawn(stay(Start { program, folder, name, to }, say, wants_to_go));
        Self { state, forget, work }
    }

    pub fn state(&self) -> watch::Receiver<FunnelState> {
        self.state.clone()
    }

    /// Takes the hub out of the Tailscale network for good.
    pub async fn forget(self) {
        let (done, is_done) = oneshot::channel();
        if self.forget.send(done).await.is_ok() {
            _ = timeout(GOODBYE, is_done).await;
        }
    }
}

impl Drop for Funnel {
    fn drop(&mut self) {
        self.work.abort();
    }
}

/// Keeps the program running.
async fn stay(start: Start, say: watch::Sender<FunnelState>, mut wants_to_go: mpsc::Receiver<oneshot::Sender<()>>) {
    let mut pause = FIRST_PAUSE;
    loop {
        let failed = match start.program() {
            Ok(mut child) => tokio::select! {
                error = listen(&mut child, &say) => error,
                done = wants_to_go.recv() => {
                    let Some(done) = done else { return };
                    goodbye(child).await;
                    _ = std::fs::remove_dir_all(&start.folder);
                    _ = done.send(());
                    return;
                }
            },
            Err(error) => error,
        };
        tracing::warn!(error = %failed, "the program that leads the internet to the hub has ended");
        if matches!(*say.borrow(), FunnelState::Open { .. }) {
            pause = FIRST_PAUSE;
        }
        say.send_replace(FunnelState::Failed { error: failed.to_string() });
        sleep(pause).await;
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

/// Returns why the program has ended.
async fn listen(child: &mut Child, say: &watch::Sender<FunnelState>) -> io::Error {
    let (Some(says), Some(complains)) = (child.stdout.take(), child.stderr.take()) else {
        return io::Error::other("nobody can hear it");
    };
    let mut last_words = String::new();
    let mut complaints = BufReader::new(complains).lines();
    let mut lines = BufReader::new(says).lines();
    loop {
        tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(line)) => match serde_json::from_str::<FunnelState>(&line) {
                    Ok(state) => _ = say.send_replace(state),
                    Err(error) => tracing::warn!(line, %error, "the program for Tailscale says something new"),
                },
                Ok(None) => break,
                Err(error) => return error,
            },
            Ok(Some(line)) = complaints.next_line() => {
                tracing::debug!(line, "Tailscale");
                last_words = line;
            }
        }
    }
    let how = child.wait().await.map_or_else(|error| error.to_string(), |status| status.to_string());
    io::Error::other(if last_words.is_empty() { how } else { last_words })
}

async fn goodbye(mut child: Child) {
    if let Some(mut to) = child.stdin.take() {
        _ = to.write_all(b"forget\n").await;
    }
    if timeout(GOODBYE, child.wait()).await.is_err() {
        _ = child.kill().await;
    }
}

impl Start {
    fn program(&self) -> io::Result<Child> {
        make_folder(&self.folder)?;
        let mut command = Command::new(&self.program);
        command.arg("--dir").arg(&self.folder).args(["--name", &self.name, "--to", &self.to]);
        // It ends when nobody holds the other end of this any more.
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        // Otherwise a black window flashes up.
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command.spawn()
    }
}

/// Whoever can read what is in it can be this device in the Tailscale network.
fn make_folder(folder: &Path) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    #[cfg(unix)]
    std::fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// The nearest name that a device can have: small letters, digits and hyphens. Nothing if nothing is left.
pub fn name_for(wish: &str) -> Option<String> {
    let mut name = String::new();
    for letter in wish.trim().to_lowercase().chars() {
        match letter {
            'a'..='z' | '0'..='9' => name.push(letter),
            'æ' | 'ä' => name.push_str("ae"),
            'ø' | 'ö' => name.push('o'),
            'å' => name.push('a'),
            'ü' => name.push('u'),
            _ if !name.is_empty() && !name.ends_with('-') => name.push('-'),
            _ => {}
        }
    }
    name.truncate(LONGEST_NAME);
    let name = name.trim_end_matches('-');
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_understands_what_the_program_says() {
        let read = |line: &str| serde_json::from_str::<FunnelState>(line).unwrap();
        assert_eq!(read(r#"{"state":"starting"}"#), FunnelState::Starting);
        let url = "https://login.tailscale.com/a/1";
        assert_eq!(read(&format!(r#"{{"state":"sign_in","url":"{url}"}}"#)), FunnelState::SignIn { url: url.into() });
        let open = read(r#"{"state":"open","address":"https://home.example.ts.net","expires":"2027-06-24T10:00:00Z"}"#);
        let expires = Some("2027-06-24T10:00:00Z".parse().unwrap());
        assert_eq!(open, FunnelState::Open { address: "https://home.example.ts.net".into(), expires });
    }

    #[test]
    fn a_name_can_be_an_address() {
        assert_eq!(name_for(" Home ").as_deref(), Some("home"));
        assert_eq!(name_for("Blåbær & tyttebær").as_deref(), Some("blabaer-tyttebaer"));
        assert_eq!(name_for("--"), None);
        assert_eq!(name_for(&"a".repeat(80)).unwrap().len(), 63);
    }

    /// Plays the program with a script.
    #[cfg(unix)]
    #[tokio::test]
    async fn it_goes_on_until_somebody_wants_it_gone() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("program");
        let script = "#!/bin/sh\necho '{\"state\":\"open\",\"address\":\"https://'$4'.example\"}'\n\
                      read word && echo $word > \"$2/../said\"\n";
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let own = folder.path().join("own");
        let funnel = Funnel::start(program, own.clone(), "home".into(), "http://127.0.0.1:1".into());
        let mut state = funnel.state();
        let open = state.wait_for(|state| matches!(state, FunnelState::Open { .. })).await.unwrap().clone();
        assert_eq!(open, FunnelState::Open { address: "https://home.example".into(), expires: None });
        assert!(own.exists());
        funnel.forget().await;
        assert_eq!(std::fs::read_to_string(folder.path().join("said")).unwrap(), "forget\n");
        assert!(!own.exists());
    }
}
