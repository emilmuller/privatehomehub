//! Finds a browser on this computer and starts it.

#[cfg(all(unix, not(target_os = "macos")))]
use std::collections::HashSet;
use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use serde_json::json;
use tokio::process::{Child, Command};
use uuid::Uuid;

use crate::{
    BrowserError, Result,
    cdp::Connection,
    gate::{Gate, Internet, Reach},
    kept::{self, Profile},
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

/// The longest that a browser may take to start.
const LONGEST_START: Duration = Duration::from_secs(30);

/// How a browser starts.
#[derive(Clone, Copy)]
pub struct Start<'a> {
    /// Where it may leave its things until it ends.
    pub folder: &'a Path,
    /// How many pixels of the screen show one of a page.
    pub scale: f32,
    /// Decides how pages write days and times, such as `en-GB`. Without it, that of the system does.
    pub language: Option<&'a str>,
    /// What it remembers from before, and how far its pages may reach. Without it, it remembers nothing, and every
    /// conversation in it has a way out of its own.
    pub profile: Option<(&'a Profile, &'a Reach)>,
    /// Set if it is only for programs of the AI, see [`crate::Sealed`].
    pub seals: Option<Seals>,
}

#[derive(Clone, Copy)]
pub struct Seals {
    /// Whether people hear them.
    pub sounds: bool,
}

/// A running browser. It ends when this is dropped.
pub struct Program {
    pub connection: Connection,
    /// The way out of all pages that have none of their own.
    pub gate: Arc<Gate>,
    child: Child,
    folder: PathBuf,
    profile: Option<Profile>,
}

impl Program {
    pub async fn start(how: Start<'_>) -> Result<Self> {
        let mut programs: Vec<PathBuf> = find().collect();
        if let Some((profile, _)) = how.profile {
            let used = kept::open(profile, &kept::folder(how.folder, profile.id)).await;
            // Only the browser that made it surely understands all of it.
            let used = used.map_err(|error| BrowserError::Start(error.to_string()))?;
            programs.sort_by_key(|program| Some(program) != used.as_ref());
        }
        Self::start_first(programs.into_iter(), how).await
    }

    /// Starts the first one that works. Ubuntu, for example, only lets some browsers lock their pages in, and the others
    /// stop at once.
    async fn start_first(programs: impl Iterator<Item = PathBuf>, how: Start<'_>) -> Result<Self> {
        let mut result = Err(BrowserError::Missing);
        for program in programs {
            result = Self::start_this(&program, how).await;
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

    async fn start_this(program: &Path, how: Start<'_>) -> Result<Self> {
        let wrong = |error: io::Error| BrowserError::Start(error.to_string());
        let (folder, reach) = match how.profile {
            Some((profile, reach)) => (kept::folder(how.folder, profile.id), reach.clone()),
            // Every conversation has a way out of its own. What the browser itself wants from the internet goes nowhere.
            None => {
                let nowhere = Reach { this_computer: false, internet: Internet::Only(Vec::new()) };
                (how.folder.join(Uuid::now_v7().simple().to_string()), nowhere)
            }
        };
        tokio::fs::create_dir_all(&folder).await.map_err(wrong)?;
        let gate = Gate::open(reach).await.map_err(wrong)?;
        let arguments = [
            "--headless=new".to_owned(),
            format!("--force-device-scale-factor={}", how.scale),
            format!("--user-data-dir={}", folder.display()),
            format!("--proxy-server=http://{}", gate.address),
        ];
        let always = [
            // Addresses on this computer would go around the proxy otherwise.
            "--proxy-bypass-list=<-loopback>",
            // Frames from other websites are pages of their own then, also where memory is short, see `Tab::frames`.
            "--site-per-process",
            // Browsers ask people before a page may talk to a computer nearby. Here, the gate decides about that.
            // Without a window, nobody would see the list of accounts that the browser itself shows for “Sign in with …”.
            // Websites open a window of their own instead.
            "--disable-features=LocalNetworkAccessChecks,LocalNetworkAccessChecksWebSockets,FedCm",
            // Calls between browsers would look for ways around it too.
            // The first name is the one that newer versions know.
            "--webrtc-ip-handling-policy=disable_non_proxied_udp",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            "--disable-quic",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--password-store=basic",
            "--use-mock-keychain",
            "--hide-scrollbars",
            "--window-size=1280,900",
            "about:blank",
        ];
        let sometimes: &[&str] = match how.seals {
            // 3D has to work on a computer without a graphics card as well. That is less safe for pages of strangers.
            Some(Seals { sounds }) => &["--enable-unsafe-swiftshader", "--mute-audio"][..if sounds { 1 } else { 2 }],
            None => &["--mute-audio"],
        };
        let language = how.language.map(|language| format!("--lang={language}"));
        let always = sometimes.iter().copied().chain(always).map(str::to_owned);
        let arguments = arguments.into_iter().chain(language).chain(always).collect();
        let (child, connection) = spawn(program, arguments, how.language).map_err(wrong)?;
        let profile = how.profile.map(|(profile, _)| profile.clone());
        let mut this = Self { connection, gate: Arc::new(gate), child, folder, profile };
        let ready = this.connection.call(None, "Browser.getVersion", json!({}));
        tokio::select! {
            ready = tokio::time::timeout(LONGEST_START, ready) => match ready {
                Ok(Ok(_)) => {}
                Ok(Err(_)) => return Err(BrowserError::Start("It stopped immediately".into())),
                Err(_) => return Err(BrowserError::Start("It took too long to start".into())),
            },
            status = this.child.wait() => {
                let status = status.map_or_else(|error| error.to_string(), |status| status.to_string());
                return Err(BrowserError::Start(format!("It stopped immediately with {status}")));
            }
        }
        if this.profile.is_some() {
            kept::note_program(&this.folder, program).await;
            kept::bring_cookies(&this.connection, &this.folder).await;
        }
        Ok(this)
    }

    /// Writes down what a browser would forget when it ends.
    pub async fn note_cookies(&self) {
        if self.profile.is_some() {
            kept::note_cookies(&self.connection, &self.folder).await;
        }
    }

    pub async fn stop(mut self) {
        self.note_cookies().await;
        self.end().await;
        let Some(profile) = self.profile.take() else {
            let _ = tokio::fs::remove_dir_all(&self.folder).await;
            return;
        };
        // If it cannot be encrypted, it stays as it is, and the next start of the hub tries again.
        if let Err(error) = kept::close(&profile, &self.folder).await {
            tracing::error!("What a browser remembers couldn't be encrypted: {error}");
        }
    }

    /// Ends the browser and removes everything it remembers.
    pub async fn forget(mut self) {
        self.end().await;
        let _ = tokio::fs::remove_dir_all(&self.folder).await;
    }

    async fn end(&mut self) {
        // Asked to close, it writes everything down and takes its helpers along.
        let _ = self.connection.call(None, "Browser.close", json!({})).await;
        if tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// Starts a browser that listens to this program and to nobody else. It ends when the pipe does, so none is left behind
/// by a hub that stops at a bad moment.
#[cfg(unix)]
fn spawn(program: &Path, arguments: Vec<String>, language: Option<&str>) -> io::Result<(Child, Connection)> {
    // Browsers look for the pipe at 3 and 4. The shell puts it there and becomes the browser.
    let mut child = Command::new("/bin/sh")
        .args(["-c", r#"exec "$0" "$@" 3<&0 4>&1 </dev/null >/dev/null"#])
        .arg(program)
        .arg("--remote-debugging-pipe")
        .args(arguments)
        // Only Windows and macOS listen to `--lang`.
        .envs(language.map(|language| ("LANGUAGE", language.replace('-', "_"))))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let none = || io::Error::other("there is no pipe to it");
    let (to, from) = (child.stdin.take().ok_or_else(none)?, child.stdout.take().ok_or_else(none)?);
    Ok((child, Connection::open(to, from)))
}

#[cfg(windows)]
fn spawn(program: &Path, arguments: Vec<String>, _: Option<&str>) -> io::Result<(Child, Connection)> {
    use std::os::windows::io::{AsRawHandle, OwnedHandle};

    use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation};

    let (its_input, to) = io::pipe()?;
    let (from, its_output) = io::pipe()?;
    let its_ends = [its_input.as_raw_handle(), its_output.as_raw_handle()];
    for end in its_ends {
        // SAFETY: only changes a flag of a handle that is open until the end of this function.
        #[allow(unsafe_code)]
        unsafe {
            SetHandleInformation(HANDLE(end), HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)?;
        }
    }
    let child = Command::new(program)
        .arg("--remote-debugging-pipe")
        // Windows only uses the lower half of a handle.
        .arg(format!("--remote-debugging-io-pipes={},{}", its_ends[0] as usize as u32, its_ends[1] as usize as u32))
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000) // No window flashes up.
        .kill_on_drop(true)
        .spawn()?;
    // From here on, only the browser has its ends.
    drop((its_input, its_output));
    let file = |end: OwnedHandle| tokio::fs::File::from_std(end.into());
    Ok((child, Connection::open(file(to.into()), file(from.into()))))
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
        let how = Start { folder: folder.path(), scale: 1., language: None, profile: None, seals: None };
        let programs = [PathBuf::from("/bin/false")].into_iter().chain(find());
        Program::start_first(programs, how).await.map_err(|error| error.to_string()).unwrap().stop().await;
        let none = Program::start_first([PathBuf::from("/bin/false")].into_iter(), how).await;
        assert!(matches!(none, Err(BrowserError::Start(_))));
    }
}
