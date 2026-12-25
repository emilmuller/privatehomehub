//! Finds a browser on this computer and starts it.

#[cfg(all(unix, not(target_os = "macos")))]
use std::collections::HashSet;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use tokio::process::{Child, Command};
use uuid::Uuid;

use crate::{
    BrowserError, Result,
    cdp::Connection,
    gate::{Gate, Internet, Reach},
};

/// The one that has started before, so that nobody waits for the others again.
static WORKS: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Every browser that is built on Chromium will do, best first. One that people use themselves is kept up to date by its
/// maker.
pub fn find() -> impl Iterator<Item = PathBuf> {
    let given = std::env::var_os("HOMEHUB_BROWSER").map(PathBuf::from);
    let found = if given.is_some() { Vec::new() } else { usual_places() };
    let mut found: Vec<PathBuf> =
        given.into_iter().chain(found.into_iter().filter(|program| program.is_file())).collect();
    let works = WORKS.lock().unwrap_or_else(PoisonError::into_inner);
    found.sort_by_key(|program| Some(program) != works.as_ref());
    found.into_iter()
}

fn usual_places() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let folders = ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"];
        let programs = [
            r"Google\Chrome\Application\chrome.exe",
            r"Microsoft\Edge\Application\msedge.exe",
            r"BraveSoftware\Brave-Browser\Application\brave.exe",
            r"Chromium\Application\chrome.exe",
        ];
        let folders: Vec<PathBuf> = folders.iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
        programs.iter().flat_map(|program| folders.iter().map(move |folder| folder.join(program))).collect()
    }
    #[cfg(target_os = "macos")]
    {
        ["Google Chrome", "Microsoft Edge", "Brave Browser", "Chromium"]
            .map(|name| PathBuf::from(format!("/Applications/{name}.app/Contents/MacOS/{name}")))
            .into()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let names = [
            "chromium",
            "chromium-browser",
            "google-chrome-stable",
            "google-chrome",
            "microsoft-edge",
            "brave-browser",
        ];
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut folders: Vec<PathBuf> = std::env::split_paths(&path).chain([PathBuf::from("/snap/bin")]).collect();
        // `/bin` is often another name of `/usr/bin`.
        let mut seen = HashSet::new();
        folders.retain(|folder| folder.canonicalize().is_ok_and(|folder| seen.insert(folder)));
        names.iter().flat_map(|name| folders.iter().map(move |folder| folder.join(name))).collect()
    }
}

/// A running browser. It ends when this is dropped.
pub struct Program {
    pub connection: Connection,
    child: Child,
    folder: PathBuf,
    _gate: Gate,
}

impl Program {
    /// `folder` is where it may leave its things until it ends.
    pub async fn start(folder: &Path, scale: f32) -> Result<Self> {
        Self::start_first(find(), folder, scale).await
    }

    /// Starts the first one that works. Ubuntu, for example, only lets some browsers lock their pages in, and the others
    /// stop at once.
    async fn start_first(programs: impl Iterator<Item = PathBuf>, folder: &Path, scale: f32) -> Result<Self> {
        let mut result = Err(BrowserError::Missing);
        for program in programs {
            result = Self::start_this(&program, folder, scale).await;
            match &result {
                Err(error) => tracing::warn!("{}: {error}", program.display()),
                Ok(_) => {
                    *WORKS.lock().unwrap_or_else(PoisonError::into_inner) = Some(program);
                    break;
                }
            }
        }
        result
    }

    async fn start_this(program: &Path, folder: &Path, scale: f32) -> Result<Self> {
        let folder = folder.join(Uuid::now_v7().simple().to_string());
        let wrong = |error: std::io::Error| BrowserError::Start(error.to_string());
        tokio::fs::create_dir_all(&folder).await.map_err(wrong)?;
        // Every conversation has a way out of its own. What the browser itself wants from the internet goes nowhere.
        let nowhere = Reach { this_computer: false, internet: Internet::Only(Vec::new()) };
        let gate = Gate::open(nowhere).await.map_err(wrong)?;
        let mut command = Command::new(program);
        command
            .arg("--headless=new")
            .arg(format!("--force-device-scale-factor={scale}"))
            .arg("--remote-debugging-port=0")
            .arg(format!("--user-data-dir={}", folder.display()))
            .arg(format!("--proxy-server=http://{}", gate.address))
            // Addresses on this computer would go around the proxy otherwise.
            .arg("--proxy-bypass-list=<-loopback>")
            // Frames from other websites are pages of their own then, also where memory is short, see `Tab::frames`.
            .arg("--site-per-process")
            // Browsers ask people before a page may talk to a computer nearby. Here, the gate decides about that.
            .arg("--disable-features=LocalNetworkAccessChecks,LocalNetworkAccessChecksWebSockets")
            // Calls between browsers would look for ways around it too.
            .arg("--force-webrtc-ip-handling-policy=disable_non_proxied_udp")
            .args(["--disable-quic", "--no-first-run", "--no-default-browser-check", "--disable-extensions"])
            .args(["--disable-background-networking", "--disable-component-update", "--disable-sync", "--mute-audio"])
            .args(["--password-store=basic", "--use-mock-keychain", "--hide-scrollbars", "--window-size=1280,900"])
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // No window flashes up.
        let mut child = command.spawn().map_err(wrong)?;

        // It writes down where it listens as soon as it does.
        let place = folder.join("DevToolsActivePort");
        let mut address = None;
        for _ in 0..300 {
            if let Ok(text) = tokio::fs::read_to_string(&place).await
                && let Some((port, path)) = text.trim().split_once('\n')
            {
                address = Some(format!("ws://127.0.0.1:{}{}", port.trim(), path.trim()));
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(BrowserError::Start(format!("It stopped immediately with {status}")));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let address = address.ok_or_else(|| BrowserError::Start("It took too long to start".into()))?;
        Ok(Self { connection: Connection::open(&address).await?, child, folder, _gate: gate })
    }

    pub async fn stop(mut self) {
        // Asked to close, it takes its helpers along.
        let _ = self.connection.call(None, "Browser.close", serde_json::json!({})).await;
        if tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
        let _ = tokio::fs::remove_dir_all(&self.folder).await;
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_browser_that_stops_at_once_is_not_the_last_one() {
        if find().next().is_none() {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let programs = [PathBuf::from("/bin/false")].into_iter().chain(find());
        Program::start_first(programs, folder.path(), 1.)
            .await
            .map_err(|error| error.to_string())
            .unwrap()
            .stop()
            .await;
        let none = Program::start_first([PathBuf::from("/bin/false")].into_iter(), folder.path(), 1.).await;
        assert!(matches!(none, Err(BrowserError::Start(_))));
    }
}
