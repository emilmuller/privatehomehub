//! Python for what the AI writes. Nobody has to install it: the first time, it is downloaded into a folder of the app,
//! where it is in nobody's way. The packages that a script needs come from PyPI, and only as they are: nothing of them runs
//! while they are installed.
//!
//! [uv](https://docs.astral.sh/uv/) does the work, and is downloaded as well.

mod uv;

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use hub_sandbox::Program;
use regex::Regex;
use tempfile::TempDir;
use tokio::sync::Mutex;

use crate::uv::Uv;

/// The newest one for which nearly every package is ready.
const VERSION: &str = "3.14";
/// For whoever cannot download that one but has another.
const OTHERS: &str = ">=3.10";

/// In words for people.
#[derive(Debug, thiserror::Error)]
pub enum Trouble {
    #[error("Python couldn't be installed: {0}")]
    Python(String),
    #[error("The packages couldn't be installed: {0}")]
    Packages(String),
    #[error("“{0}” isn't the name of a package on PyPI")]
    Name(String),
    #[error(transparent)]
    Disk(#[from] io::Error),
}

pub struct Python {
    place: PathBuf,
    /// What was found the last time. Whoever installs something holds it, because two at once would install it twice.
    found: Mutex<Option<Found>>,
}

/// What a script needs, as soon as it is there.
#[derive(Debug, Clone)]
pub struct Ready {
    found: Found,
    /// Nothing if it needs none.
    packages: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct Found {
    file: PathBuf,
    /// Has all of it in it.
    root: PathBuf,
}

pub struct Script<'a> {
    /// Scripts with the same name can reach what the others were given.
    pub name: &'a str,
    pub code: &'a str,
    pub folder: &'a Path,
}

impl Python {
    /// Everything stays in `place`, which is only for this.
    pub fn new(place: PathBuf) -> Self {
        Self { place, found: Mutex::default() }
    }

    /// Installs what is missing, and says what it does if that takes a while.
    pub async fn prepare(&self, packages: &[String], say: impl Fn(&str)) -> Result<Ready, Trouble> {
        let packages = tidy(packages)?;
        let mut known = self.found.lock().await;
        fs::create_dir_all(&self.place)?;
        // Somebody may have cleaned up in the meantime.
        let found = match known.take().filter(|found| found.file.exists()) {
            Some(found) => found,
            None => self.find(&say).await?,
        };
        *known = Some(found.clone());
        if packages.is_empty() {
            return Ok(Ready { found, packages: None });
        }
        let place =
            self.place.join("packages").join(uv::fingerprint(&format!("{VERSION} {packages:?}"))[..20].to_owned());
        if !place.is_dir() {
            say(&format!("Installing {}…", packages.join(", ")));
            self.install(&found, &packages, &place).await?;
            say("Running the script…");
        }
        Ok(Ready { found, packages: Some(place) })
    }

    async fn find(&self, say: &impl Fn(&str)) -> Result<Found, Trouble> {
        let own = ["python", "find", VERSION, "--managed-python", "--no-python-downloads"];
        let installing = format!("Installing Python {VERSION}. This only happens once…");
        let (uv, has_said) = match Uv::installed(&self.place) {
            Some(uv) => (uv, false),
            None => {
                say(&installing);
                (Uv::install(&self.place).await.map_err(Trouble::Python)?, true)
            }
        };
        if let Ok(file) = uv.run(own).await {
            return look(&uv, &file).await;
        }
        if !has_said {
            say(&installing);
        }
        let install = ["python", "install", VERSION, "--no-bin", "--no-registry", "--compile-bytecode"];
        let file = match uv.run(install).await {
            Ok(_) => uv.run(own).await,
            // Some networks do not let that through.
            Err(why) => {
                tracing::warn!("Python cannot be downloaded: {why}");
                uv.run(["python", "find", OTHERS, "--no-managed-python", "--no-python-downloads"])
                    .await
                    .map_err(|_| why)
            }
        };
        look(&uv, &file.map_err(Trouble::Python)?).await
    }

    /// Everything together or nothing, so that a half finished set of packages is never used.
    async fn install(&self, found: &Found, packages: &[String], place: &Path) -> Result<(), Trouble> {
        let all = place.parent().unwrap_or(&self.place);
        fs::create_dir_all(all)?;
        let new = tempfile::Builder::new().prefix("new-").tempdir_in(all)?;
        let (lib, home) = (new.path().join("lib"), new.path().join("home"));
        fs::create_dir(&home)?;
        let uv = Uv::installed(&self.place).ok_or_else(|| Trouble::Packages("uv is gone".into()))?;
        let mut args: Vec<OsString> =
            ["pip", "install", "--only-binary", ":all:", "--compile-bytecode"].map(Into::into).into();
        args.extend(["--python".into(), found.file.clone().into(), "--target".into(), lib.clone().into(), "--".into()]);
        args.extend(packages.iter().map(Into::into));
        uv.run(args).await.map_err(Trouble::Packages)?;
        if lib.join("matplotlib").is_dir() {
            // It looks for all fonts the first time, which takes long. Whatever goes wrong here goes wrong again later.
            let code = "import matplotlib.font_manager";
            let ready = Ready { found: found.clone(), packages: Some(new.path().to_owned()) };
            let script = Script { name: "PrivateHomeHub.Packages", code, folder: &home };
            let mut program = ready.program(&script, &home)?;
            program.writes = vec![home.clone()];
            if let Ok(mut running) = program.start() {
                let _ = running.end().await;
            }
        }
        fs::rename(new.path(), place)?;
        Ok(())
    }
}

/// Where a Python that was found is.
async fn look(uv: &Uv<'_>, file: &str) -> Result<Found, Trouble> {
    let file = PathBuf::from(file.trim());
    let root = uv::output(&file, ["-I", "-c", "import sys; print(sys.base_prefix)"], uv.place()).await;
    Ok(Found { root: root.map_err(Trouble::Python)?.trim().into(), file })
}

impl Ready {
    /// The program that runs a script, and the folder that has to be there until it is over.
    pub fn script(&self, script: &Script<'_>) -> io::Result<(Program, TempDir)> {
        let home = tempfile::Builder::new().prefix("python-").tempdir()?;
        // What the packages have already found out, such as which fonts there are.
        if let Some(packages) = &self.packages {
            copy(&packages.join("home"), home.path())?;
        }
        Ok((self.program(script, home.path())?, home))
    }

    fn program(&self, script: &Script<'_>, home: &Path) -> io::Result<Program> {
        let file = home.join("script.py");
        fs::write(&file, script.code)?;
        let lib = self.packages.as_ref().map(|packages| packages.join("lib"));
        // Its own modules can lie in the folder.
        let modules =
            std::env::join_paths(lib.into_iter().chain([script.folder.to_owned()])).map_err(io::Error::other)?;
        let homes = ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "TMPDIR", "XDG_CACHE_HOME"];
        let mut envs: Vec<(OsString, OsString)> = homes.into_iter().map(|name| (name.into(), home.into())).collect();
        let more: [(&str, OsString); 7] = [
            ("PYTHONPATH", modules),
            ("PYTHONNOUSERSITE", "1".into()),
            ("PYTHONDONTWRITEBYTECODE", "1".into()),
            ("PYTHONUNBUFFERED", "1".into()),
            ("PYTHONUTF8", "1".into()),
            ("MPLBACKEND", "Agg".into()),
            ("MPLCONFIGDIR", home.join("matplotlib").into()),
        ];
        envs.extend(more.map(|(name, value)| (name.into(), value)));
        let reads = [Some(self.found.root.clone()), self.packages.clone()].into_iter().flatten().collect();
        Ok(Program {
            name: script.name.into(),
            file: self.found.file.clone(),
            args: vec![file.into()],
            envs,
            folder: script.folder.into(),
            reads,
            writes: vec![script.folder.into(), home.into()],
            ..Program::default()
        })
    }
}

/// The names of packages as uv wants them, and in the same order each time. Whoever writes a script often knows only what
/// it is imported as.
fn tidy(packages: &[String]) -> Result<Vec<String>, Trouble> {
    const IMPORTED_AS: [(&str, &str); 12] = [
        ("pil", "pillow"),
        ("cv2", "opencv-python-headless"),
        // It needs parts of a desktop that are not everywhere.
        ("opencv-python", "opencv-python-headless"),
        ("sklearn", "scikit-learn"),
        ("skimage", "scikit-image"),
        ("bs4", "beautifulsoup4"),
        ("yaml", "pyyaml"),
        ("docx", "python-docx"),
        ("pptx", "python-pptx"),
        ("fitz", "pymupdf"),
        ("dateutil", "python-dateutil"),
        ("serial", "pyserial"),
    ];
    // An address or a file could be anything.
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]*(\[[A-Za-z0-9,._ -]+\])?( *[<>=!~]=?=? *[A-Za-z0-9.*+!_-]+,?)*$")
            .expect("a valid pattern")
    });
    let known = |name: &str| IMPORTED_AS.iter().find(|(imported, _)| name.eq_ignore_ascii_case(imported));
    let names = packages.iter().map(|name| name.trim()).filter(|name| !name.is_empty()).map(|name| {
        let name = known(name).map_or(name, |(_, package)| package);
        NAME.is_match(name).then(|| name.to_lowercase()).ok_or_else(|| Trouble::Name(name.into()))
    });
    let mut names = names.collect::<Result<Vec<_>, _>>()?;
    names.sort();
    names.dedup();
    Ok(names)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            fs::create_dir_all(&to)?;
            copy(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_are_known_by_any_of_their_names() {
        let tidy = |names: &[&str]| tidy(&names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>());
        assert_eq!(tidy(&["numpy", "PIL", " Pillow ", ""]).unwrap(), ["numpy", "pillow"]);
        assert_eq!(
            tidy(&["pandas[excel]>=2.0,<4", "cv2"]).unwrap(),
            ["opencv-python-headless", "pandas[excel]>=2.0,<4"]
        );
        for wrong in ["--index-url=x", "https://example.com/x.whl", "../x", "x @ file:///y", "a b", "/x"] {
            assert!(matches!(tidy(&[wrong]), Err(Trouble::Name(_))), "{wrong}");
        }
    }
}
