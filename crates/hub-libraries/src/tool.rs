//! Gets esbuild, a small program that puts JavaScript together. It is from npm as well, and always the same one.

use std::path::{Path, PathBuf};

use crate::{
    LibraryError, Result,
    npm::{Dist, download, one_file},
};

const VERSION: &str = "0.28.2";

/// The name of the package for this computer, and what must be in it.
fn package() -> Option<(&'static str, &'static str)> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => {
            ("win32-x64", "5ebpxr3nWMzrL/rnUI755Jkuee0bHL/Gq0WTF9lvcpv73wAp5eu8MfBUgWK9bhWvZjj7yX8etf/8tI8Ney695g==")
        }
        ("windows", "aarch64") => {
            ("win32-arm64", "PIhhEkE9uPBleRBrQEJpUn7MBnibZzbGzYWPmY3x+YoVg/95zbjB4CxPPOQ8l5tYYM4mMaCthF8/1DIfBQQyWQ==")
        }
        ("linux", "x86_64") => {
            ("linux-x64", "4xTZr1FUmSoQW4XIWmit3tzQrUTZM+N3P0XV8xROKYF50XfI7xeO90+1bZvNwxIufQ9hDQVRJH5YhgPVF8A/HQ==")
        }
        ("linux", "aarch64") => {
            ("linux-arm64", "pW4AC0P3it8c7do9MVM4p51FzHzdM/TZrerurgRcHJ2WTa1VQ1CIq18xncfpBJw4ojkiZZrKW2yIBWBP92j6Ug==")
        }
        ("macos", "x86_64") => {
            ("darwin-x64", "uq6suIWYP37qzGddBKPw5QEQPi6HiLGsO7UmkpfyaYNQ3D+rN6w6WfwH+nuqcGXWvawGwxOEroO4YGnFh95azw==")
        }
        ("macos", "aarch64") => {
            ("darwin-arm64", "n4KqkOQrraxHJcgjM1RvwbigfQKIKJVpM7xp+KsxiyUSrRdIXnt73VhrPAx0fV44hgfmIVKjxMN9J1t5jySVkw==")
        }
        _ => return None,
    })
}

/// Where it is. It is downloaded the first time, which is about 5 MB.
pub async fn esbuild(web: &reqwest::Client, folder: &Path) -> Result<PathBuf> {
    let (name, sum) = package().ok_or(LibraryError::Nowhere)?;
    let place = folder.join(format!("esbuild-{VERSION}{}", std::env::consts::EXE_SUFFIX));
    if tokio::fs::try_exists(&place).await? {
        return Ok(place);
    }
    tokio::fs::create_dir_all(folder).await?;
    tracing::info!("Downloading esbuild {VERSION} for libraries of programs");
    let dist = Dist {
        tarball: format!("https://registry.npmjs.org/@esbuild/{name}/-/{name}-{VERSION}.tgz"),
        integrity: format!("sha512-{sum}"),
    };
    let packed = download(web, "esbuild", &dist).await?;
    let inside = if cfg!(windows) { "package/esbuild.exe" } else { "package/bin/esbuild" };
    let program = one_file(&packed, inside)?.ok_or_else(|| LibraryError::Damaged("esbuild".into()))?;
    // It only gets its name once all of it is there.
    let partial = place.with_extension("part");
    tokio::fs::write(&partial, program).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755)).await?;
    }
    tokio::fs::rename(&partial, &place).await?;
    Ok(place)
}
