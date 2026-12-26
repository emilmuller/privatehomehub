//! What commands in a sandbox can read: the programs that are installed, and what those need. Nothing of the person is in
//! there, and nothing that could be a key.

use std::path::{Path, PathBuf};

use crate::person::Person;

/// Where systems keep what is installed for everyone.
#[cfg(target_os = "macos")]
const FOR_EVERYONE: &[&str] = &[
    "/Applications",
    "/Library/Developer",
    "/Library/Java",
    "/Library/TeX",
    "/nix",
    "/opt",
    "/private/etc",
    "/private/var/db/xcode_select_link",
    "/private/var/select",
    "/usr/local",
];

/// Folders that tools have made for themselves in the home of somebody. Those with settings or keys are missing here, such
/// as all of `.cargo` and `.dotnet`.
pub const OF_TOOLS: &[&str] = &[
    ".asdf",
    ".bun/bin",
    ".bun/install/global",
    ".cargo/bin",
    ".deno/bin",
    ".dotnet/dotnet",
    ".dotnet/host",
    ".dotnet/packs",
    ".dotnet/sdk",
    ".dotnet/sdk-manifests",
    ".dotnet/shared",
    ".dotnet/templates",
    ".dotnet/tools",
    ".fnm",
    ".ghcup",
    ".juliaup",
    ".local/bin",
    ".local/share/fnm",
    ".local/share/mise",
    ".local/share/pnpm",
    ".local/share/uv/python",
    ".local/share/uv/tools",
    ".mise",
    ".nvm",
    ".pub-cache/bin",
    ".pyenv",
    ".rbenv",
    ".rustup",
    ".rvm",
    ".sdkman/candidates",
    ".swiftly",
    ".volta",
    "AppData/Local/Android/Sdk",
    "AppData/Local/Programs",
    "AppData/Local/Python",
    "AppData/Local/Volta",
    "AppData/Local/fnm",
    "AppData/Local/mise",
    "AppData/Local/pnpm",
    "AppData/Roaming/Python",
    "AppData/Roaming/fnm",
    "AppData/Roaming/npm",
    "AppData/Roaming/nvm",
    "AppData/Roaming/uv/python",
    "AppData/Roaming/uv/tools",
    "Library/Android/sdk",
    "Library/Java",
    "Library/pnpm",
    "anaconda3",
    "go/bin",
    "miniconda3",
    "miniforge3",
    "scoop/apps",
    "scoop/shims",
];

/// Variables that say where a tool is.
pub const NAMED: &[&str] = &[
    "ANDROID_HOME",
    "ANDROID_NDK_HOME",
    "ANDROID_NDK_ROOT",
    "ANDROID_SDK_ROOT",
    "ChocolateyInstall",
    "CONDA_PREFIX",
    "CUDA_PATH",
    "DOTNET_ROOT",
    "EMSDK",
    "FLUTTER_ROOT",
    "GOROOT",
    "GRADLE_HOME",
    "HOMEBREW_PREFIX",
    "JAVA_HOME",
    "M2_HOME",
    "MAVEN_HOME",
    "NVM_HOME",
    "NVM_SYMLINK",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "RUSTUP_HOME",
    "SystemRoot",
    "VCPKG_ROOT",
    "VOLTA_HOME",
    "VULKAN_SDK",
];

/// Folders for programs inside of what belongs to them.
const FOR_PROGRAMS: [&str; 6] = ["bin", "cmd", "condabin", "sbin", "scripts", "shims"];

pub fn readable(person: &Person) -> Vec<PathBuf> {
    let path = person.path();
    let around = path.iter().filter_map(|folder| {
        let name = folder.file_name()?.to_str()?.to_lowercase();
        folder.parent().filter(|_| FOR_PROGRAMS.contains(&name.as_str()))
    });
    // Such as `.cargo`, which has more in it than programs.
    let is_of_settings = |folder: &&Path| {
        let is_hidden = folder.file_name().is_some_and(|name| name.as_encoded_bytes().starts_with(b"."));
        is_hidden && folder.parent() == Some(&person.home)
    };
    let around: Vec<_> = around.filter(|folder| !is_of_settings(folder)).map(ToOwned::to_owned).collect();
    let mut all: Vec<_> = path.into_iter().chain(around).collect();
    all.extend(NAMED.iter().filter_map(|name| person.folder(name)));
    all.extend(OF_TOOLS.iter().map(|tool| person.home.join(tool)));
    #[cfg(target_os = "macos")]
    all.extend(FOR_EVERYONE.iter().map(PathBuf::from));
    if let Some(data) = person.folder("ProgramData") {
        // The rest is where programs keep what they know, which can be about anybody here.
        all.extend(["chocolatey", "Microsoft/VisualStudio", "nvm", "scoop"].map(|tool| data.join(tool)));
    }
    all.retain(|folder| !person.is_personal(folder) && folder.exists());
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn programs_can_be_read_and_nothing_of_the_person() {
        let place = tempfile::tempdir().unwrap();
        let home = place.path().join("home/kim");
        for folder in ["bin", ".cargo/bin", ".ssh", ".local/bin", "Documents/tools", "work/venv/Scripts", "scoop/apps"]
        {
            fs::create_dir_all(home.join(folder)).unwrap();
        }
        let tool = place.path().join("tools/go");
        fs::create_dir_all(tool.join("bin")).unwrap();
        let path = [
            home.join("bin"),
            home.join(".cargo/bin"),
            home.join("Documents/tools"),
            home.join("work/venv/Scripts"),
            tool.join("bin"),
            home.clone(),
            "node_modules/.bin".into(),
            home.join("is not there"),
        ];
        let variables = vec![
            ("PATH".into(), std::env::join_paths(path).unwrap()),
            ("JAVA_HOME".into(), tool.join("bin").into()),
            ("GOROOT".into(), home.clone().into()),
        ];
        let found = readable(&Person { home: home.clone(), variables });
        let mut wanted = vec![
            home.join("bin"),
            home.join(".cargo/bin"),
            home.join(".local/bin"),
            home.join("Documents/tools"),
            home.join("work/venv"),
            home.join("work/venv/Scripts"),
            home.join("scoop/apps"),
            tool.clone(),
            tool.join("bin"),
        ];
        wanted.sort();
        let of_the_system = |folder: &PathBuf| !folder.starts_with(place.path());
        assert_eq!(found.into_iter().filter(|folder| !of_the_system(folder)).collect::<Vec<_>>(), wanted);
    }
}
