//! What this computer is, for whoever chooses one and for the AI.

use std::{
    path::Path,
    process::{Command, Stdio},
    sync::LazyLock,
    time::{Duration, Instant},
};

use hub_client::protocol::ai::Computer;
use sysinfo::System;
use uuid::Uuid;

use crate::{folders::Chosen, shell::is_installed};

/// Programs for making things.
const PROGRAMS: [&str; 45] = [
    "git", "gh", "node", "npm", "pnpm", "yarn", "bun", "deno", "python", "python3", "uv", "pip", "cargo", "go", "java",
    "mvn", "gradle", "dotnet", "gcc", "clang", "cmake", "make", "swift", "pod", "xcodegen", "tuist", "fastlane",
    "flutter", "adb", "ruby", "php", "perl", "docker", "sqlite3", "psql", "ffmpeg", "magick", "pandoc", "typst",
    "latexmk", "godot", "blender", "openscad", "brew", "winget",
];

/// This computer with a folder, the way the hub knows it.
pub fn this_computer(device_id: Uuid, Chosen { folder, freedom }: &Chosen) -> Computer {
    let name = gethostname::gethostname().into_string().unwrap_or_default();
    Computer {
        device_id,
        name: if name.is_empty() { "this computer".into() } else { name },
        folder: folder.to_string_lossy().into_owned(),
        platform: std::env::consts::OS.into(),
        freedom: *freedom,
        is_own: false,
    }
}

/// Such as `Windows 11 Pro` or `macOS 26.2 Tahoe`.
pub fn system() -> &'static str {
    static SYSTEM: LazyLock<String> = LazyLock::new(|| {
        let name = System::long_os_version().or_else(|_| System::name());
        name.unwrap_or_else(|_| std::env::consts::OS.into())
    });
    &SYSTEM
}

/// Those that are installed. Looking for them the first time takes a moment.
pub fn programs() -> Vec<String> {
    let found = PROGRAMS.into_iter().filter(|program| is_installed(program)).map(Into::into);
    xcode().into_iter().chain(found).collect()
}

/// Such as `Xcode 26.2`. Apps for Apple's devices cannot be made without it, and what they can do depends on its version.
fn xcode() -> Option<String> {
    static XCODE: LazyLock<Option<String>> = LazyLock::new(|| {
        if !cfg!(target_os = "macos") || !Path::new("/usr/bin/xcodebuild").exists() {
            return None;
        }
        // It only says that it is missing when just the tools for the command line are there.
        let mut asked = Command::new("/usr/bin/xcodebuild");
        asked.arg("-version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let said = output_within(&mut asked, Duration::from_secs(20))?;
        String::from_utf8(said).ok()?.lines().next().filter(|line| line.starts_with("Xcode ")).map(ToOwned::to_owned)
    });
    XCODE.clone()
}

/// What a program prints, if it ends well and soon enough.
pub fn output_within(command: &mut Command, longest: Duration) -> Option<Vec<u8>> {
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let read = std::thread::spawn(move || {
        let mut said = Vec::new();
        std::io::Read::read_to_end(&mut stdout, &mut said).map(|_| said)
    });
    let begun = Instant::now();
    let ended = loop {
        match child.try_wait().ok()? {
            Some(ended) => break ended,
            None if begun.elapsed() > longest => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    ended.success().then_some(())?;
    read.join().ok()?.ok()
}
