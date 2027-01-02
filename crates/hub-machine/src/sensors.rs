use std::{path::Path, sync::LazyLock};

use hub_protocol::machine::{Machine, Moment};
use jiff::Timestamp;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, Product, RefreshKind, System};

use crate::{Database, uses::Uses};

/// What tells how the computer is doing.
pub struct Sensors {
    system: System,
    what: RefreshKind,
    uses: Uses,
}

impl Sensors {
    /// Nothing on a system that doesn't say anything.
    pub fn new(database: Database) -> Option<Self> {
        let what = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_usage())
            .with_memory(MemoryRefreshKind::nothing().with_ram());
        Some(Self { system: System::new_with_specifics(what).ok()?, what, uses: Uses::new(database)? })
    }

    /// How busy the processor was since the last look, and how the rest is now.
    pub fn look(&mut self) -> Moment {
        self.system.refresh_specifics(self.what);
        let busy = (self.system.global_cpu_usage() / 100.).clamp(0., 1.);
        self.uses.look(busy, self.system.cpus().len());
        Moment { at: Timestamp::now(), busy, memory: self.system.used_memory(), celsius: celsius() }
    }
}

impl Sensors {
    pub fn uses(&self) -> &Uses {
        &self.uses
    }
}

/// What stays the same.
pub fn about() -> &'static Machine {
    static ABOUT: LazyLock<Machine> = LazyLock::new(|| {
        let what = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing())
            .with_memory(MemoryRefreshKind::nothing().with_ram());
        let Ok(system) = System::new_with_specifics(what) else { return Machine::default() };
        let cpu = system.cpus().first().map(|cpu| cpu.brand().trim().to_owned());
        Machine {
            model: model().unwrap_or_default(),
            system: System::long_os_version().unwrap_or_default(),
            processor: cpu.unwrap_or_default(),
            cores: system.cpus().len(),
            memory: system.total_memory(),
            on_since: System::boot_time().ok().and_then(|second| Timestamp::from_second(second as i64).ok()),
            ..Default::default()
        }
    });
    &ABOUT
}

fn model() -> Option<String> {
    // Small computers describe themselves here, and others in the way of PCs.
    let small = std::fs::read_to_string("/proc/device-tree/model").ok();
    let name = small.or_else(|| Product::name().ok())?;
    let name = name.trim_matches(|it: char| it == '\0' || it.is_whitespace());
    // What nobody has filled in.
    let is_empty = ["system product name", "to be filled", "default string", "not specified", "o.e.m"]
        .iter()
        .any(|nothing| name.to_lowercase().contains(nothing));
    (!name.is_empty() && !is_empty).then(|| name.to_owned())
}

/// The warmest place at the processor. Windows only tells administrators.
fn celsius() -> Option<f32> {
    let read = |file: &Path| std::fs::read_to_string(file).ok();
    let inside = |folder: &str| std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    let zones = inside("/sys/class/thermal").filter_map(|zone| {
        let kind = read(&zone.join("type"))?.to_lowercase();
        ["cpu", "soc", "pkg", "package", "tctl"]
            .iter()
            .any(|one| kind.contains(one))
            .then(|| read(&zone.join("temp")))?
    });
    // PCs with a processor of AMD only have it here.
    let chips = inside("/sys/class/hwmon").filter_map(|chip| {
        let name = read(&chip.join("name"))?;
        matches!(name.trim(), "k10temp" | "coretemp" | "zenpower").then(|| read(&chip.join("temp1_input")))?
    });
    let degrees =
        zones.chain(chips).filter_map(|text| text.trim().parse::<f32>().ok()).map(|thousands| thousands / 1000.);
    degrees.filter(|degrees| (1. ..150.).contains(degrees)).reduce(f32::max)
}
