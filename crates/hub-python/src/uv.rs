//! uv itself: where it comes from and how it is used.

use std::{
    ffi::OsStr,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use aws_lc_rs::digest;
use data_encoding::HEXLOWER;
use tokio::process::Command;

const VERSION: &str = "0.14.0";
const NAME: &str = if cfg!(windows) { "uv.exe" } else { "uv" };
/// Large packages over a slow line.
const LONGEST: Duration = Duration::from_secs(20 * 60);

/// The package for this computer on PyPI, with its fingerprint. That is fixed here on purpose: whatever happens to PyPI,
/// nothing else is ever run.
fn package() -> Option<(&'static str, &'static str)> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => (
            "bf/58/06a44d31faa6c149eb8ff52b5f8788a1a7ab49a99600d648c49c96d0f53d/uv-0.14.0-py3-none-win_amd64.whl",
            "bf2aa77b0798ddc74520593c4a89f37deca603761eec08a792587a934f42ecb3",
        ),
        ("windows", "aarch64") => (
            "e6/65/a1ecdbc0a69e69aaa5774e78c91db1574936e6a0c28de130b3e23f28ca23/uv-0.14.0-py3-none-win_arm64.whl",
            "f16a8c333b11056609b5827f2ea7fe863fd73b6110cc8626bcb4ff1e848f34c5",
        ),
        ("macos", "aarch64") => (
            "4f/b6/53273f03693939d28b735d44d37dadd578187efefab8f91e1b3fdfb5dbfe/uv-0.14.0-py3-none-macosx_11_0_arm64.whl",
            "facb765f1064d5831935155ff350e181a691aeb57671edac3df03e4fc19c43ee",
        ),
        ("macos", "x86_64") => (
            "cc/44/25800c67dc2bfc113b878c51d46efb9de2db785315106197530caa393fdf/\
             uv-0.14.0-py3-none-macosx_10_12_x86_64.whl",
            "278b26679b8213678e50c675d44fe374086ae4451c10503021fba1745af1317f",
        ),
        ("linux", "x86_64") => (
            "82/2e/71128f4d8235d7d82560f0c9ab305f26880a2122e4402f464dff7aae14f1/\
             uv-0.14.0-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl",
            "db600d1278ae358b79cad74f956e1e147a9d234303dbf67c2749bb9f0446bb66",
        ),
        ("linux", "aarch64") => (
            "c3/9c/539451da25a0501c0512317f41678d73a97601e29693ea0737a4b3967c24/\
             uv-0.14.0-py3-none-manylinux2014_aarch64.manylinux_2_17_aarch64.musllinux_1_1_aarch64.whl",
            "8e0f49f43a6b8dffa1101e53543e751f8ef2b89e2554b820dfd556bc4a4ae3c3",
        ),
        _ => return None,
    })
}

pub fn fingerprint(of: impl AsRef<[u8]>) -> String {
    HEXLOWER.encode(digest::digest(&digest::SHA256, of.as_ref()).as_ref())
}

/// What goes wrong is said in words for people.
pub struct Uv<'a> {
    file: PathBuf,
    place: &'a Path,
}

impl<'a> Uv<'a> {
    pub fn installed(place: &'a Path) -> Option<Self> {
        let file = place.join(format!("uv-{VERSION}")).join(NAME);
        file.is_file().then_some(Self { file, place })
    }

    pub async fn install(place: &'a Path) -> Result<Self, String> {
        let (path, expected) = package().ok_or("it isn't available for this kind of computer")?;
        let address = format!("https://files.pythonhosted.org/packages/{path}");
        let get = async || {
            let client = reqwest::Client::builder().user_agent("PrivateHomeHub").build()?;
            client.get(address).send().await?.error_for_status()?.bytes().await
        };
        let archive = get().await.map_err(|error| format!("the download failed ({})", error.without_url()))?;
        if fingerprint(&archive) != expected {
            return Err("the download doesn't have the expected fingerprint, so it was refused".into());
        }
        let folder = place.join(format!("uv-{VERSION}"));
        tokio::task::spawn_blocking(move || unpack(&archive, &folder))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        Self::installed(place).ok_or_else(|| "it is gone again".into())
    }

    pub fn place(&self) -> &Path {
        self.place
    }

    /// Returns what it prints.
    pub async fn run(&self, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<String, String> {
        output(&self.file, args, self.place).await
    }
}

fn unpack(archive: &[u8], folder: &Path) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive))?;
    let mut program = Vec::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index)?;
        if file.name()?.ends_with(&format!("scripts/{NAME}")) {
            file.read_to_end(&mut program)?;
        }
    }
    if program.is_empty() {
        return Err("the download is empty".into());
    }
    // Written under another name and then renamed, so that an interrupted start never leaves half of it.
    fs::create_dir_all(folder)?;
    let new = folder.join(format!("new-{NAME}"));
    fs::write(&new, program)?;
    #[cfg(unix)]
    fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    fs::rename(new, folder.join(NAME))?;
    Ok(())
}

/// What a program prints, or why it did not work. Everything that uv keeps goes into `place`.
pub async fn output(
    file: &Path,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    place: &Path,
) -> Result<String, String> {
    /// The end of a message says what is wrong.
    const MOST_LINES: usize = 12;
    let mut command = Command::new(file);
    command
        .args(args)
        .env("UV_CACHE_DIR", place.join("cache"))
        .env("UV_PYTHON_INSTALL_DIR", place.join("versions"))
        // How somebody has set up uv for their own work means nothing here.
        .env("UV_NO_CONFIG", "1")
        .env("UV_NO_PROGRESS", "1")
        .env("NO_COLOR", "1")
        .env_remove("VIRTUAL_ENV")
        .current_dir(place)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // No window flashes up.
    let ended = tokio::time::timeout(LONGEST, command.output()).await.map_err(|_| "it took too long".to_owned())?;
    let ended = ended.map_err(|error| error.to_string())?;
    if ended.status.success() {
        return Ok(String::from_utf8_lossy(&ended.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&ended.stderr).into_owned();
    let lines: Vec<_> = said.trim().lines().map(str::trim_end).collect();
    Err(lines[lines.len().saturating_sub(MOST_LINES)..].join("\n"))
}
