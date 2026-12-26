//! What this computer is, for whoever chooses one and for the AI.

use std::{
    path::Path,
    process::{Command, Stdio},
    sync::LazyLock,
    time::Duration,
};

use hub_client::protocol::ai::Computer;
use hub_shell::{is_installed, output_within};
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
use uuid::Uuid;

use crate::folders::Chosen;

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

/// Tells this computer from all others, also when it gets another name. The number of the system itself stays here, because
/// other programs know a computer by it.
pub fn machine() -> String {
    static MACHINE: LazyLock<String> = LazyLock::new(|| told_apart(&number_of_the_system().unwrap_or_default()));
    MACHINE.clone()
}

fn told_apart(number: &str) -> String {
    match number.trim() {
        "" => String::new(),
        number => blake3::Hasher::new_derive_key("Private Home Hub: which computer this is")
            .update(number.as_bytes())
            .finalize()
            .to_hex()[..32]
            .to_owned(),
    }
}

#[cfg(windows)]
fn number_of_the_system() -> Option<String> {
    let key = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Cryptography").ok()?;
    key.get_string("MachineGuid").ok()
}

#[cfg(target_os = "macos")]
fn number_of_the_system() -> Option<String> {
    let mut asked = Command::new("/usr/sbin/ioreg");
    asked.args(["-rd1", "-c", "IOPlatformExpertDevice"]);
    asked.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let said = String::from_utf8(output_within(&mut asked, Duration::from_secs(5))?).ok()?;
    // "IOPlatformUUID" = "…"
    let line = said.lines().find(|line| line.contains("\"IOPlatformUUID\""))?;
    line.split('"').nth(3).map(ToOwned::to_owned)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn number_of_the_system() -> Option<String> {
    std::fs::read_to_string("/etc/machine-id").ok()
}

/// Such as `Windows 11 Pro` or `macOS 26.2 Tahoe`.
pub fn system() -> &'static str {
    static SYSTEM: LazyLock<String> = LazyLock::new(|| {
        let name = System::long_os_version().or_else(|_| System::name());
        name.unwrap_or_else(|_| std::env::consts::OS.into())
    });
    &SYSTEM
}

/// How strong this computer is.
#[derive(Debug, Clone, Default)]
pub struct Strength {
    pub processor: String,
    pub cores: usize,
    pub memory: u64,
    pub graphics: Vec<String>,
}

pub fn strength() -> &'static Strength {
    static STRENGTH: LazyLock<Strength> = LazyLock::new(|| {
        let what = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing())
            .with_memory(MemoryRefreshKind::nothing().with_ram());
        let Ok(system) = System::new_with_specifics(what) else { return Strength::default() };
        let processor = system.cpus().first().map(|cpu| plain(cpu.brand())).unwrap_or_default();
        let cores = System::physical_core_count().unwrap_or(system.cpus().len());
        Strength { processor, cores, memory: system.total_memory(), graphics: graphics() }
    });
    &STRENGTH
}

/// Without what only fills the name up, as in `Intel(R) Core(TM) i7-14700K CPU @ 3.40GHz`.
fn plain(name: &str) -> String {
    let name = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let name = name.split(" @ ").next().unwrap_or_default();
    let is_word = |word: &&str| !matches!(*word, "CPU" | "Processor") && !word.ends_with("-Core");
    name.split_whitespace().filter(is_word).collect::<Vec<_>>().join(" ")
}

/// The graphics cards. What is a part of the processor goes by the name of that.
fn graphics() -> Vec<String> {
    let mut all = cards();
    all.retain(|name| {
        let name = name.to_lowercase();
        ["nvidia", "geforce", "quadro", "radeon rx", "radeon pro", "arc a", "arc b"]
            .iter()
            .any(|kind| name.contains(kind))
    });
    all.sort();
    all.dedup();
    all
}

#[cfg(windows)]
fn cards() -> Vec<String> {
    /// What Windows knows about everything that draws on a screen.
    const CARDS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let Ok(cards) = windows_registry::LOCAL_MACHINE.open(CARDS) else { return Vec::new() };
    let numbers: Vec<_> = cards.keys().into_iter().flatten().filter(|name| name.starts_with("00")).collect();
    let name = |number: &String| cards.open(number).and_then(|card| card.get_string("DriverDesc")).ok();
    numbers.iter().filter_map(name).map(|name| plain(&name)).collect()
}

#[cfg(target_os = "linux")]
fn cards() -> Vec<String> {
    let mut asked = Command::new("lspci");
    asked.arg("-mm").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let said = output_within(&mut asked, Duration::from_secs(5)).unwrap_or_default();
    let said = String::from_utf8_lossy(&said);
    let is_card = |line: &&str| line.contains("\"VGA compatible controller\"") || line.contains("\"3D controller\"");
    // 01:00.0 "VGA compatible controller" "NVIDIA Corporation" "GA102 [GeForce RTX 3090]" …
    said.lines().filter(is_card).filter_map(|line| line.split('"').nth(5)).map(in_brackets).collect()
}

/// The name that people know stands in brackets after the one of the chip.
#[cfg(target_os = "linux")]
fn in_brackets(name: &str) -> String {
    let inside = name.split_once('[').and_then(|(_, rest)| rest.split_once(']'));
    inside.map_or(name, |(inside, _)| inside).to_owned()
}

/// Those of Apple are a part of the processor.
#[cfg(not(any(windows, target_os = "linux")))]
fn cards() -> Vec<String> {
    Vec::new()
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

#[cfg(test)]
mod tests {
    use super::{plain, strength, told_apart};

    #[test]
    fn a_processor_goes_by_its_name() {
        assert_eq!(plain("Intel(R) Core(TM) i7-14700K CPU @ 3.40GHz"), "Intel Core i7-14700K");
        assert_eq!(plain("AMD Ryzen 9 9950X 16-Core Processor            "), "AMD Ryzen 9 9950X");
        assert_eq!(plain("Apple M4 Max"), "Apple M4 Max");
    }

    #[test]
    fn computers_are_told_apart_without_their_number() {
        let number = "4c4c4544-0034-5910-8052-b4c04f4a4d32";
        let machine = told_apart(number);
        assert_eq!((machine.len(), &machine), (32, &told_apart(&format!("{number}\n"))));
        assert!(machine != told_apart("another") && !machine.contains(&number[..8]));
        assert_eq!(told_apart(" \n"), "");
    }

    #[test]
    fn it_knows_how_strong_it_is() {
        let strength = strength();
        assert!(strength.cores > 0 && strength.memory > 1 << 29, "{strength:?}");
    }
}
