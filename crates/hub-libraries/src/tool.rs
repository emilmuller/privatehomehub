//! Gets small programs that work with code: esbuild, which puts JavaScript together, and the compiler of TypeScript. They are
//! from npm as well, and always the same ones.

use std::path::{Path, PathBuf};

use crate::{
    LibraryError, Result,
    npm::{Dist, download, files, one_file},
};

struct Tool {
    name: &'static str,
    /// The package for a computer has this name, and then the kind of computer.
    package: &'static str,
    version: &'static str,
    /// What must be in the package for each kind of computer.
    sums: [(&'static str, &'static str); 6],
}

const ESBUILD: Tool = Tool {
    name: "esbuild",
    package: "@esbuild/",
    version: "0.28.2",
    sums: [
        ("win32-x64", "5ebpxr3nWMzrL/rnUI755Jkuee0bHL/Gq0WTF9lvcpv73wAp5eu8MfBUgWK9bhWvZjj7yX8etf/8tI8Ney695g=="),
        ("win32-arm64", "PIhhEkE9uPBleRBrQEJpUn7MBnibZzbGzYWPmY3x+YoVg/95zbjB4CxPPOQ8l5tYYM4mMaCthF8/1DIfBQQyWQ=="),
        ("linux-x64", "4xTZr1FUmSoQW4XIWmit3tzQrUTZM+N3P0XV8xROKYF50XfI7xeO90+1bZvNwxIufQ9hDQVRJH5YhgPVF8A/HQ=="),
        ("linux-arm64", "pW4AC0P3it8c7do9MVM4p51FzHzdM/TZrerurgRcHJ2WTa1VQ1CIq18xncfpBJw4ojkiZZrKW2yIBWBP92j6Ug=="),
        ("darwin-x64", "uq6suIWYP37qzGddBKPw5QEQPi6HiLGsO7UmkpfyaYNQ3D+rN6w6WfwH+nuqcGXWvawGwxOEroO4YGnFh95azw=="),
        ("darwin-arm64", "n4KqkOQrraxHJcgjM1RvwbigfQKIKJVpM7xp+KsxiyUSrRdIXnt73VhrPAx0fV44hgfmIVKjxMN9J1t5jySVkw=="),
    ],
};

const TYPESCRIPT: Tool = Tool {
    name: "TypeScript",
    package: "@typescript/typescript-",
    version: "7.1.2",
    sums: [
        ("win32-x64", "SNVdGaIOq1Ju3DwgbFp6ZgO3mLjR2Glav8VZkTVcfl3yrVVnU5XXKHLHzSNuuQzh/eB72A/+ekqeJ3vr8ofvgQ=="),
        ("win32-arm64", "rX04yghyJ/j+MHeTZ4tF+UEGxJd5ou3vN8/MhEP1HyiGwxDx+di6AWv7jfQppBW5L31d9eIraIgkI64SDwYiFA=="),
        ("linux-x64", "LSv/JtN5OWFCbptROBUlqgGaYF1f7oF8jDCvrZiGIUQJZZEfCWI6QPVzV3L/o8at0PavPSzrjVhfUPdpJvg0cg=="),
        ("linux-arm64", "zq0kYEeJC23DfgGqh8muxOJEAhNxbWpsHpjz1iSex7sO7mX5tGZsLPmIGQO7IkJPQYNLxSQRX4FHpvH094uT1w=="),
        ("darwin-x64", "M6lYqP/RRk/R7qhC1/1w529Ta9j+xPmPC07VVqJffPRDcSeV6gapFu3z6kpjv8pt5D3ukjjonG7OZ+6laa4A9Q=="),
        ("darwin-arm64", "ROVgh8dtipoZEPF/9iT0KXjmSYYqEvJkE0lZ04hCOXuJM7aaZk/cqorkjTTxTg5flNNmgTkinIMKLso7xsqQAA=="),
    ],
};

/// What npm calls this kind of computer.
fn computer() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "win32-x64",
        ("windows", "aarch64") => "win32-arm64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("macos", "aarch64") => "darwin-arm64",
        _ => return None,
    })
}

impl Tool {
    async fn packed(&self, web: &reqwest::Client) -> Result<Vec<u8>> {
        let Self { name, package, version, sums } = self;
        let computer = computer().ok_or(LibraryError::Nowhere)?;
        let (_, sum) = sums.iter().find(|(known, _)| *known == computer).ok_or(LibraryError::Nowhere)?;
        tracing::info!("Downloading {name} {version}");
        let package = format!("{package}{computer}");
        let file = package.rsplit('/').next().unwrap_or_default();
        let dist = Dist {
            tarball: format!("https://registry.npmjs.org/{package}/-/{file}-{version}.tgz"),
            integrity: format!("sha512-{sum}"),
        };
        download(web, name, &dist).await
    }

    fn damaged(&self) -> LibraryError {
        LibraryError::Damaged(self.name.into())
    }
}

/// Where esbuild is. It is downloaded the first time, which is about 5 MB.
pub async fn esbuild(web: &reqwest::Client, folder: &Path) -> Result<PathBuf> {
    let place = folder.join(format!("esbuild-{}{}", ESBUILD.version, std::env::consts::EXE_SUFFIX));
    if tokio::fs::try_exists(&place).await? {
        return Ok(place);
    }
    tokio::fs::create_dir_all(folder).await?;
    let packed = ESBUILD.packed(web).await?;
    let inside = if cfg!(windows) { "package/esbuild.exe" } else { "package/bin/esbuild" };
    let program = one_file(&packed, inside)?.ok_or_else(|| ESBUILD.damaged())?;
    // It only gets its name once all of it is there.
    let partial = place.with_extension("part");
    tokio::fs::write(&partial, program).await?;
    may_run(&partial).await?;
    tokio::fs::rename(&partial, &place).await?;
    Ok(place)
}

/// Where the compiler of TypeScript is. It is downloaded the first time, which is about 10 MB.
pub async fn typescript(web: &reqwest::Client, folder: &Path) -> Result<PathBuf> {
    let place = folder.join(format!("typescript-{}", TYPESCRIPT.version));
    let program = format!("tsc{}", std::env::consts::EXE_SUFFIX);
    if tokio::fs::try_exists(place.join(&program)).await? {
        return Ok(place.join(program));
    }
    tokio::fs::create_dir_all(folder).await?;
    let packed = TYPESCRIPT.packed(web).await?;
    // The types of the language itself lie next to it. Those of browsers are of no use here, and most of all there is.
    // `lib.d.ts` is how the compiler sees that it lies where it should.
    let is_needed = |name: &str| {
        name == program || name == "lib.d.ts" || name.starts_with("lib.es") || name.starts_with("lib.decorators")
    };
    let partial = tempfile::tempdir_in(folder)?;
    for (path, content) in files(&packed, |path| path.strip_prefix("package/lib/").is_some_and(is_needed))? {
        let name = path.rsplit('/').next().unwrap_or_default();
        tokio::fs::write(partial.path().join(name), content).await?;
    }
    if !partial.path().join(&program).is_file() {
        return Err(TYPESCRIPT.damaged());
    }
    may_run(&partial.path().join(&program)).await?;
    let partial = partial.keep();
    if let Err(error) = tokio::fs::rename(&partial, &place).await {
        let _ = tokio::fs::remove_dir_all(&partial).await;
        // Somebody else may have been faster.
        if !place.join(&program).is_file() {
            return Err(error.into());
        }
    }
    Ok(place.join(program))
}

async fn may_run(program: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).await?;
    }
    let _ = program;
    Ok(())
}
