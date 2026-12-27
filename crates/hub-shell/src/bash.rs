//! Git Bash for the sandbox. The programs in it could not start there until December 2026, so most people have one that
//! cannot. Then this computer gets another one, which only the assistant uses.

use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    time::Duration,
};

use aws_lc_rs::digest;
use data_encoding::HEXLOWER;
use hub_sandbox::Program;
use sevenz_rust2::{ArchiveReader, Password};
use tokio::{sync::Mutex, time::timeout};

use crate::{runner::Tell, shell::git_bash};

/// The first ones that can do it are builds between two versions.
const RELEASE: &str = "prerelease-2.98.0-rc2.windows.1-8-gbc7d710cfd-20261217105111";
/// What nobody needs there: other editors, windows, help for people, and what asks for passwords.
const LEFT_OUT: [&str; 14] = [
    "/share/vim/",
    "/share/doc/",
    "/share/gtk-doc/",
    "/share/man/",
    "/share/info/",
    "/bin/vim",
    "/bin/rvi",
    "/bin/view.exe",
    "/bin/ex.exe",
    "/tcl8",
    "/tk8",
    "git-credential-manager",
    "libSkiaSharp.dll",
    "av_libglesv2.dll",
];

/// The kind of computer, and the fingerprint of the file for it. That is fixed here on purpose: whatever happens to that
/// place, nothing else is ever run.
const FILE: Option<(&str, &str)> = match cfg!(target_arch = "aarch64") {
    true => Some(("arm64", "a054d08e5aa3c6e56d02678244ac68ad7e4e9208c4ac818ce74c10d01ca80adf")),
    false if cfg!(target_arch = "x86_64") => {
        Some(("64-bit", "e7b3c6b135ba535fb69afe99451f0b7be8d219f08446d2fbdebc3f3691c9e6cb"))
    }
    false => None,
};

pub struct Bash {
    place: PathBuf,
    /// The one that runs in a sandbox. Whoever looks for it holds this, because two at once would install it twice.
    found: Mutex<Option<PathBuf>>,
}

impl Bash {
    /// Everything stays in `place`, which is only for this.
    pub fn new(place: PathBuf) -> Self {
        Self { place, found: Mutex::default() }
    }

    /// One that runs in a sandbox. Of the person, if theirs is new enough.
    pub async fn for_sandbox(&self, tell: &Tell) -> Result<PathBuf, String> {
        let mut found = self.found.lock().await;
        if let Some(bash) = found.as_ref().filter(|bash| bash.exists()) {
            return Ok(bash.clone());
        }
        let bash = match git_bash() {
            Some(bash) if runs_in_sandbox(&bash).await => bash,
            _ => self.installed(tell).await?,
        };
        Ok(found.insert(bash).clone())
    }

    /// The one that only the assistant uses.
    pub async fn own(&self, tell: &Tell) -> Result<PathBuf, String> {
        let _alone = self.found.lock().await;
        self.installed(tell).await
    }

    async fn installed(&self, tell: &Tell) -> Result<PathBuf, String> {
        let place = self.place.join(RELEASE);
        let bash = place.join("bin").join("bash.exe");
        if bash.exists() {
            return Ok(bash);
        }
        tell("Installing Git Bash for the sandbox. This only happens once…");
        let cannot = |why: String| format!("Git Bash couldn't be installed for the sandbox: {why}");
        let (kind, fingerprint) = FILE.ok_or_else(|| cannot("it isn't available for this kind of computer".into()))?;
        let address = format!(
            "https://github.com/git-for-windows/git-snapshots/releases/download/{RELEASE}/PortableGit-{RELEASE}-{kind}.7z.exe"
        );
        let get = async || {
            let client = reqwest::Client::builder().user_agent("PrivateHomeHub").build()?;
            client.get(address).send().await?.error_for_status()?.bytes().await
        };
        let archive = get().await.map_err(|error| cannot(format!("the download failed ({})", error.without_url())))?;
        if HEXLOWER.encode(digest::digest(&digest::SHA256, &archive).as_ref()) != fingerprint {
            return Err(cannot("the download doesn't have the expected fingerprint, so it was refused".into()));
        }
        let all = self.place.clone();
        let unpacking = tokio::task::spawn_blocking(move || {
            // An older one, or half of this one.
            if all.exists() {
                fs::remove_dir_all(&all)?;
            }
            let new = all.join("new");
            unpack(&archive, &new)?;
            fs::rename(new, place)
        });
        unpacking.await.map_err(|error| cannot(error.to_string()))?.map_err(|error| cannot(error.to_string()))?;
        Ok(bash)
    }
}

/// The file is a program that unpacks itself, with a window. What it unpacks lies in it as it is.
fn unpack(file: &[u8], to: &Path) -> std::io::Result<()> {
    const BEGINS: &[u8] = b"7z\xbc\xaf\x27\x1c";
    let at = file.windows(BEGINS.len()).position(|part| part == BEGINS).ok_or(std::io::ErrorKind::InvalidData)?;
    let mut archive = ArchiveReader::new(Cursor::new(&file[at..]), Password::empty()).map_err(std::io::Error::other)?;
    let unpacked = archive.for_each_entries(|entry, from| {
        let name = format!("/{}", entry.name().replace('\\', "/"));
        let is_strange = name.split('/').any(|step| step == ".." || step.contains(':'));
        if is_strange || LEFT_OUT.iter().any(|part| name.contains(part)) {
            // Everything lies behind each other, so it has to be read anyway.
            std::io::copy(from, &mut std::io::sink())?;
            return Ok(true);
        }
        let place = to.join(&name[1..]);
        if entry.is_directory() {
            fs::create_dir_all(place)?;
            return Ok(true);
        }
        if let Some(folder) = place.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut data = Vec::with_capacity(entry.size() as usize);
        from.read_to_end(&mut data)?;
        fs::write(place, data)?;
        Ok(true)
    });
    unpacked.map_err(std::io::Error::other)
}

async fn runs_in_sandbox(bash: &Path) -> bool {
    const PROOF: i32 = 7;
    let Ok(folder) = tempfile::tempdir() else { return false };
    let temp = ["TEMP", "TMP", "LOCALAPPDATA"].map(|name| (name.into(), folder.path().into()));
    let program = Program {
        name: "PrivateHomeHub.Commands".into(),
        file: bash.into(),
        args: vec!["-c".into(), format!("ls / > /dev/null && exit {PROOF}").into()],
        envs: temp.into(),
        folder: folder.path().into(),
        reads: bash.ancestors().nth(2).map(Into::into).into_iter().collect(),
        writes: vec![folder.path().into()],
        ..Program::default()
    };
    let Ok(mut running) = program.start() else { return false };
    timeout(Duration::from_secs(10), running.end()).await.ok().flatten() == Some(PROOF)
}
